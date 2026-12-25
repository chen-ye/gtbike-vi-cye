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
//! - `DumpMove` (1-shot 2 s capture of `[ctrl + 0x290] + 0xF0` schema + `fwMoveNetworkPlayer` floats)
//! - `HookCoast` (edge-triggers `0x009F03F0(..., 1)` + intercepts `0x0127BFE3` to test coasting)
//! - `HookLiveCadence` (maps live trainer `cadence_rpm` to stance + pedal rate)
//!
//! **Hot-reload safety:** Call `restore_on_unload()` from `__gtbikevi_unload` before unloading.

#[cfg(all(windows, not(test)))]
use core::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
#[cfg(all(windows, not(test)))]
use std::sync::Mutex;
use std::time::{Duration, Instant};

use vicehook::Entity;

use crate::mem::{check_sig, mem_read_bytes, mem_read_f32, mem_read_slice_with, mem_read_u32};
#[cfg(all(windows, not(test)))]
use crate::mem::{mem_read_slice, mem_read_usize};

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

// --- Verified 1.0.2.1 motion reader & MoVE schema / parameter buffer offsets ---
#[cfg(all(windows, not(test)))]
pub const CTRL_OFF_PED: usize = 0x10;
#[cfg(all(windows, not(test)))]
pub const CTRL_OFF_PLAYER: usize = 0x280;
#[cfg(all(windows, not(test)))]
pub const CTRL_OFF_SCHEMA: usize = 0x290;
#[cfg(all(windows, not(test)))]
pub const CTRL_OFF_FLOAT_VALS: usize = 0x3F8;

#[cfg(all(windows, not(test)))]
pub const SCHEMA_OFF_FLOAT_ENTRIES: usize = 0xF0;
#[cfg(all(windows, not(test)))]
pub const SCHEMA_OFF_INT_ENTRIES: usize = 0xF8;
#[cfg(all(windows, not(test)))]
pub const SCHEMA_OFF_FLOAT_COUNT: usize = 0x153;
#[cfg(all(windows, not(test)))]
pub const SCHEMA_OFF_INT_COUNT: usize = 0x154;

#[cfg(all(windows, not(test)))]
pub const FLOAT_BIND_STRIDE: usize = 0x3C;
#[cfg(all(windows, not(test)))]
pub const INT_BIND_STRIDE: usize = 0x10;

#[cfg(all(windows, not(test)))]
pub const PLAYER_PARAM_BUF_OFFS: [usize; 3] = [0x18, 0x48, 0xE0];
#[cfg(all(windows, not(test)))]
pub const MV_BUF_OFF_BASE: usize = 0x08;
#[cfg(all(windows, not(test)))]
pub const MV_BUF_OFF_COUNT: usize = 0x24;
#[cfg(all(windows, not(test)))]
pub const MV_BUF_OFF_USED: usize = 0x26;
#[cfg(all(windows, not(test)))]
pub const MV_BUF_OFF_CAP: usize = 0x28;
pub const MV_PARAM_TYPE_FLOAT: u8 = 4;
pub const MV_PARAM_MIN_HEADER: usize = 0x10;
pub const MV_PARAM_MIN_FLOAT_STRIDE: usize = 0x14;
const MV_PARAM_MAX_STEPS: usize = 512;

pub const MAX_FLOAT_BINDINGS: usize = 128;
pub const MAX_INT_BINDINGS: usize = 64;
pub const MAX_MOVE_SIGNALS: usize = 128;
#[cfg(all(windows, not(test)))]
const MOVE_DUMP_DURATION: Duration = Duration::from_secs(2);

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

pub const RVA_MOTION_READER: usize = 0x0526_8890;
pub const SIG_MOTION_READER: [u8; 28] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x48,
    0xC5, 0xF8, 0x29, 0x74, 0x24, 0x30, 0x80, 0xB9, 0x2C, 0x04, 0x00, 0x00,
];

pub const RVA_MOTION_READER_CALL1_SIG: usize = 0x0526_8710;
pub const MOTION_READER_CALL1_OFF: usize = 0x11;
pub const RVA_MOTION_READER_CALL1: usize =
    RVA_MOTION_READER_CALL1_SIG + MOTION_READER_CALL1_OFF; // 0x0526_8721 (disp_mod8 = 2)
pub const SIG_MOTION_READER_CALL1: [u8; 24] = [
    0x00, 0x00, 0x48, 0x89, 0xC1, 0xE8, 0x26, 0x00, 0x00, 0x00, 0x48, 0x89, 0xF1, 0xC5, 0xF8, 0x28,
    0xCE, 0xE8, 0x6A, 0x01, 0x00, 0x00, 0xE8, 0x85,
];

pub const RVA_MOTION_READER_CALL2_SIG: usize = 0x030A_432B;
pub const MOTION_READER_CALL2_OFF: usize = 0x10;
pub const RVA_MOTION_READER_CALL2: usize =
    RVA_MOTION_READER_CALL2_SIG + MOTION_READER_CALL2_OFF; // 0x030A_433B (disp_mod8 = 4)
pub const SIG_MOTION_READER_CALL2: [u8; 24] = [
    0xF6, 0xC1, 0x08, 0x74, 0x10, 0xC5, 0xFA, 0x10, 0x88, 0x0C, 0x01, 0x00, 0x00, 0x48, 0x89, 0xF1,
    0xE8, 0x50, 0x45, 0x1C, 0x02, 0x48, 0x8B, 0x8E,
];

type EntityRefFn = unsafe extern "C" fn(*const Entity) -> *mut u8;
type VehRefFn = unsafe extern "C" fn(*const Entity) -> *mut u8;
type PedBlackboardFn = unsafe extern "C" fn(u32) -> *mut u8;
type VehControlFn = unsafe extern "C" fn(u32) -> *mut u8;
#[cfg(all(windows, not(test)))]
type SignalSetWrapperFn = unsafe extern "C" fn(u32, u32, f32);
type BbTryGetFloatFn = unsafe extern "C" fn(*mut u8, u64, *mut f32) -> u8;
type BbTryGetIntFn = unsafe extern "C" fn(*mut u8, u64, *mut i32) -> u8;
#[cfg(all(windows, not(test)))]
type SignalFlushFn = unsafe extern "C" fn(*mut u8, *mut u8);
type BikeStateSetFn = unsafe extern "C" fn(*mut u8, u32, i32);
#[cfg(all(windows, not(test)))]
type MotionReaderFn = unsafe extern "C" fn(*mut u8, f32);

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
static MOTION_HIT_COUNT: AtomicU64 = AtomicU64::new(0);

static MOVE_DUMP_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, not(test)))]
static MOVE_DUMP_BUSY: AtomicBool = AtomicBool::new(false);

#[cfg(all(windows, not(test)))]
struct SyncMoveDump(UnsafeCell<MoveDumpBuffer>);

#[cfg(all(windows, not(test)))]
unsafe impl Sync for SyncMoveDump {}

#[cfg(all(windows, not(test)))]
static MOVE_DUMP_BUFFER: SyncMoveDump = SyncMoveDump(UnsafeCell::new(MoveDumpBuffer::new()));

#[cfg(all(windows, not(test)))]
static HOOK_STATE: Mutex<Option<InstalledHooks>> = Mutex::new(None);

#[cfg(all(windows, not(test)))]
#[derive(Clone, Copy, Debug)]
struct PatchedCallsite {
    name: &'static str,
    call_addr: usize,
    qword_addr: usize,
    orig_qword: u64,
    patched_qword: u64,
}

#[cfg(all(windows, not(test)))]
#[derive(Clone, Copy, Debug)]
struct InstalledHooks {
    trampoline: usize,
    sites: [PatchedCallsite; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FloatBinding {
    pub move_hash: u32,
    pub bb_key: u32,
    pub scope: u32,
    pub in_min: f32,
    pub in_max: f32,
    pub slew: f32,
    pub remap: u32,
    pub out_min: f32,
    pub out_max: f32,
    pub flags: u32,
    pub val: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntBinding {
    pub move_hash: u32,
    pub bb_key: u32,
    pub scope: u32,
    pub flags: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MoveBufferHeader {
    pub base: usize,
    pub count: u16,
    pub used: u16,
    pub cap: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoveSignalEntry {
    pub hash: u32,
    pub buf_idx: u8,
    pub active: bool,
    pub hits: u32,
    pub min: f32,
    pub max: f32,
    pub last: f32,
}

#[derive(Clone)]
pub struct MoveDumpBuffer {
    pub schema_captured: bool,
    pub ctrl_addr: usize,
    pub ped_id: u32,
    pub schema_addr: usize,
    pub player_addr: usize,
    pub float_entries_addr: usize,
    pub int_entries_addr: usize,
    pub float_vals_addr: usize,
    pub float_total: u8,
    pub float_captured: usize,
    pub int_total: u8,
    pub int_captured: usize,
    pub float_bindings: [FloatBinding; MAX_FLOAT_BINDINGS],
    pub int_bindings: [IntBinding; MAX_INT_BINDINGS],
    pub buf_headers: [MoveBufferHeader; 3],
    pub signal_count: usize,
    pub signal_overflow: u32,
    pub signals: [MoveSignalEntry; MAX_MOVE_SIGNALS],
    pub capture_hits: u32,
}

impl MoveDumpBuffer {
    pub const fn new() -> Self {
        Self {
            schema_captured: false,
            ctrl_addr: 0,
            ped_id: 0,
            schema_addr: 0,
            player_addr: 0,
            float_entries_addr: 0,
            int_entries_addr: 0,
            float_vals_addr: 0,
            float_total: 0,
            float_captured: 0,
            int_total: 0,
            int_captured: 0,
            float_bindings: [FloatBinding {
                move_hash: 0,
                bb_key: 0,
                scope: 0,
                in_min: 0.0,
                in_max: 0.0,
                slew: 0.0,
                remap: 0,
                out_min: 0.0,
                out_max: 0.0,
                flags: 0,
                val: 0.0,
            }; MAX_FLOAT_BINDINGS],
            int_bindings: [IntBinding {
                move_hash: 0,
                bb_key: 0,
                scope: 0,
                flags: 0,
            }; MAX_INT_BINDINGS],
            buf_headers: [MoveBufferHeader {
                base: 0,
                count: 0,
                used: 0,
                cap: 0,
            }; 3],
            signal_count: 0,
            signal_overflow: 0,
            signals: [MoveSignalEntry {
                hash: 0,
                buf_idx: 0,
                active: false,
                hits: 0,
                min: 0.0,
                max: 0.0,
                last: 0.0,
            }; MAX_MOVE_SIGNALS],
            capture_hits: 0,
        }
    }

    pub fn reset(&mut self) {
        self.schema_captured = false;
        self.ctrl_addr = 0;
        self.ped_id = 0;
        self.schema_addr = 0;
        self.player_addr = 0;
        self.float_entries_addr = 0;
        self.int_entries_addr = 0;
        self.float_vals_addr = 0;
        self.float_total = 0;
        self.float_captured = 0;
        self.int_total = 0;
        self.int_captured = 0;
        self.buf_headers = [MoveBufferHeader::default(); 3];
        self.signal_count = 0;
        self.signal_overflow = 0;
        for slot in &mut self.signals {
            slot.active = false;
        }
        self.capture_hits = 0;
    }

    pub fn record_signal(&mut self, buf_idx: u8, hash: u32, val: f32) {
        for slot in &mut self.signals[..self.signal_count] {
            if slot.active && slot.buf_idx == buf_idx && slot.hash == hash {
                slot.hits = slot.hits.saturating_add(1);
                if val.is_finite() {
                    if !slot.min.is_finite() || val < slot.min {
                        slot.min = val;
                    }
                    if !slot.max.is_finite() || val > slot.max {
                        slot.max = val;
                    }
                }
                slot.last = val;
                return;
            }
        }
        if self.signal_count < MAX_MOVE_SIGNALS {
            self.signals[self.signal_count] = MoveSignalEntry {
                hash,
                buf_idx,
                active: true,
                hits: 1,
                min: val,
                max: val,
                last: val,
            };
            self.signal_count += 1;
        } else {
            self.signal_overflow = self.signal_overflow.saturating_add(1);
        }
    }
}

/// Walk a downward-packed `mvParameterBuffer` (`[base + cap - used .. base + cap]`).
///
/// For each entry: reads `stride = *(u8*)(p + 0x0E)` and `ptype = *(u8*)(p + 0x0F)`.
/// When `ptype == 4` (float) and `stride >= 0x14`, reads `hash = *(u32*)(p + 0x08)`
/// and `val = *(f32*)(p + 0x10)` and invokes `on_float(buf_idx, hash, val)`.
/// Stops safely on out-of-bounds offsets, `stride < 0x10`, failed reads, or `MV_PARAM_MAX_STEPS`.
pub fn walk_mv_param_buffer_with(
    buf_idx: u8,
    hdr: MoveBufferHeader,
    mut read: impl FnMut(usize, &mut [u8]) -> bool,
    mut on_float: impl FnMut(u8, u32, f32),
) -> usize {
    if hdr.base == 0 || hdr.cap == 0 || hdr.used == 0 || hdr.used > hdr.cap {
        return 0;
    }
    let end = hdr.cap as usize;
    let mut off = end - hdr.used as usize;
    let mut walked = 0usize;
    let mut header = [0u8; MV_PARAM_MIN_HEADER];
    let mut val_bytes = [0u8; 4];

    while walked < MV_PARAM_MAX_STEPS
        && off.checked_add(MV_PARAM_MIN_HEADER).is_some_and(|e| e <= end)
    {
        let Some(entry_addr) = hdr.base.checked_add(off) else {
            break;
        };
        if !mem_read_slice_with(entry_addr, &mut header, |a, b| read(a, b)) {
            break;
        }
        let stride = header[0x0E] as usize;
        let ptype = header[0x0F];
        if stride < MV_PARAM_MIN_HEADER {
            break;
        }
        let Some(next_off) = off.checked_add(stride) else {
            break;
        };
        if next_off > end {
            break;
        }
        if ptype == MV_PARAM_TYPE_FLOAT && stride >= MV_PARAM_MIN_FLOAT_STRIDE {
            let hash = u32::from_le_bytes([header[0x08], header[0x09], header[0x0A], header[0x0B]]);
            if let Some(val_addr) = entry_addr.checked_add(0x10) {
                if mem_read_slice_with(val_addr, &mut val_bytes, |a, b| read(a, b)) {
                    let val = f32::from_le_bytes(val_bytes);
                    on_float(buf_idx, hash, val);
                }
            }
        }
        off = next_off;
        walked += 1;
    }
    walked
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CadenceProbeMode {
    Off,
    Observe,
    DumpMove,
    HookCoast,
    HookLiveCadence,
}

impl CadenceProbeMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Observe,
            Self::Observe => Self::DumpMove,
            Self::DumpMove => Self::HookCoast,
            Self::HookCoast => Self::HookLiveCadence,
            Self::HookLiveCadence => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Observe => "OBSERVE",
            Self::DumpMove => "DUMP MOVE",
            Self::HookCoast => "HOOK COAST",
            Self::HookLiveCadence => "HOOK LIVE RPM",
        }
    }

    pub fn needs_hooks(self) -> bool {
        matches!(self, Self::DumpMove | Self::HookCoast | Self::HookLiveCadence)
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
    let checks: [(&'static str, bool); 15] = [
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
        ("motion_reader", check_sig(base, RVA_MOTION_READER, &SIG_MOTION_READER)),
        (
            "motion_reader_call1",
            check_sig(base, RVA_MOTION_READER_CALL1_SIG, &SIG_MOTION_READER_CALL1),
        ),
        (
            "motion_reader_call2",
            check_sig(base, RVA_MOTION_READER_CALL2_SIG, &SIG_MOTION_READER_CALL2),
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
    MOVE_DUMP_ACTIVE.store(false, Ordering::Release);
    ACTIVE_RATE_BITS.store(0, Ordering::Release);
    STATE_OVERRIDE.store(STATE_OVERRIDE_NONE, Ordering::Release);
    PLAYER_PED_ID.store(0, Ordering::Release);
    PLAYER_VEH_ID.store(0, Ordering::Release);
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
    // `rdx` (`ctx`) at `0x051DB23A` is `CPed*`, so match `*(u32*)(ctx + 0x9C) == player_ped_id`.
    let ctx_addr = ctx as usize;
    let ctx_matches = ctx_addr != 0 && mem_read_u32(ctx_addr + ENTITY_OFF_ID) == Some(ped_id);
    FLUSH_HIT_COUNT.fetch_add(1, Ordering::Relaxed);
    LAST_FLUSH_CTX.store(ctx_addr, Ordering::Relaxed);
    LAST_FLUSH_CTX_MATCH.store(ctx_matches, Ordering::Relaxed);
    if !ctx_matches {
        return;
    }

    let rate = f32::from_bits(rate_bits);
    let setter: SignalSetWrapperFn = core::mem::transmute(base + RVA_SIGNAL_SET_WRAPPER);
    setter(ped_id, BB_KEY_BIKE_PEDAL_RATE, rate);
}

#[cfg(all(windows, not(test)))]
unsafe extern "C" fn detour_bike_state_set(ped: *mut u8, veh_id: u32, state: i32) {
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
    orig(ped, veh_id, effective_state);
}

#[cfg(all(windows, not(test)))]
fn snapshot_move_schema(buf: &mut MoveDumpBuffer, ctrl_addr: usize, ped_id: u32) {
    buf.schema_captured = true;
    buf.ctrl_addr = ctrl_addr;
    buf.ped_id = ped_id;
    let Some(schema_addr) = mem_read_usize(ctrl_addr + CTRL_OFF_SCHEMA) else {
        return;
    };
    buf.schema_addr = schema_addr;
    if schema_addr == 0 {
        return;
    }

    let float_count = mem_read_bytes::<1>(schema_addr + SCHEMA_OFF_FLOAT_COUNT)
        .map(|b| b[0])
        .unwrap_or(0);
    let int_count = mem_read_bytes::<1>(schema_addr + SCHEMA_OFF_INT_COUNT)
        .map(|b| b[0])
        .unwrap_or(0);
    let float_entries = mem_read_usize(schema_addr + SCHEMA_OFF_FLOAT_ENTRIES).unwrap_or(0);
    let int_entries = mem_read_usize(schema_addr + SCHEMA_OFF_INT_ENTRIES).unwrap_or(0);
    let float_vals = mem_read_usize(ctrl_addr + CTRL_OFF_FLOAT_VALS).unwrap_or(0);

    buf.float_total = float_count;
    buf.int_total = int_count;
    buf.float_entries_addr = float_entries;
    buf.int_entries_addr = int_entries;
    buf.float_vals_addr = float_vals;

    if float_entries != 0 {
        let n = (float_count as usize).min(MAX_FLOAT_BINDINGS);
        let mut raw = [0u8; FLOAT_BIND_STRIDE];
        let mut captured = 0usize;
        for i in 0..n {
            let Some(addr) = float_entries.checked_add(i * FLOAT_BIND_STRIDE) else {
                break;
            };
            if !mem_read_slice(addr, &mut raw) {
                break;
            }
            let val = if float_vals != 0 {
                float_vals
                    .checked_add(i * 4)
                    .and_then(mem_read_f32)
                    .unwrap_or(f32::NAN)
            } else {
                f32::NAN
            };
            buf.float_bindings[captured] = FloatBinding {
                move_hash: u32::from_le_bytes([raw[0x00], raw[0x01], raw[0x02], raw[0x03]]),
                bb_key: u32::from_le_bytes([raw[0x04], raw[0x05], raw[0x06], raw[0x07]]),
                scope: u32::from_le_bytes([raw[0x0C], raw[0x0D], raw[0x0E], raw[0x0F]]),
                in_min: f32::from_le_bytes([raw[0x14], raw[0x15], raw[0x16], raw[0x17]]),
                in_max: f32::from_le_bytes([raw[0x18], raw[0x19], raw[0x1A], raw[0x1B]]),
                slew: f32::from_le_bytes([raw[0x1C], raw[0x1D], raw[0x1E], raw[0x1F]]),
                remap: u32::from_le_bytes([raw[0x20], raw[0x21], raw[0x22], raw[0x23]]),
                out_min: f32::from_le_bytes([raw[0x24], raw[0x25], raw[0x26], raw[0x27]]),
                out_max: f32::from_le_bytes([raw[0x28], raw[0x29], raw[0x2A], raw[0x2B]]),
                flags: u32::from_le_bytes([raw[0x38], raw[0x39], raw[0x3A], raw[0x3B]]),
                val,
            };
            captured += 1;
        }
        buf.float_captured = captured;
    }

    if int_entries != 0 {
        let n = (int_count as usize).min(MAX_INT_BINDINGS);
        let mut raw = [0u8; INT_BIND_STRIDE];
        let mut captured = 0usize;
        for i in 0..n {
            let Some(addr) = int_entries.checked_add(i * INT_BIND_STRIDE) else {
                break;
            };
            if !mem_read_slice(addr, &mut raw) {
                break;
            }
            buf.int_bindings[captured] = IntBinding {
                move_hash: u32::from_le_bytes([raw[0x00], raw[0x01], raw[0x02], raw[0x03]]),
                bb_key: u32::from_le_bytes([raw[0x04], raw[0x05], raw[0x06], raw[0x07]]),
                scope: u32::from_le_bytes([raw[0x08], raw[0x09], raw[0x0A], raw[0x0B]]),
                flags: u32::from_le_bytes([raw[0x0C], raw[0x0D], raw[0x0E], raw[0x0F]]),
            };
            captured += 1;
        }
        buf.int_captured = captured;
    }
}

#[cfg(all(windows, not(test)))]
unsafe extern "C" fn detour_motion_reader(ctrl: *mut u8, dt: f32) {
    let base = HOOK_GAME_BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    let orig: MotionReaderFn = core::mem::transmute(base + RVA_MOTION_READER);
    orig(ctrl, dt);

    if ctrl.is_null() {
        return;
    }
    let ped_id = PLAYER_PED_ID.load(Ordering::Acquire);
    if ped_id == 0 {
        return;
    }
    let ctrl_addr = ctrl as usize;
    let Some(ped) = mem_read_usize(ctrl_addr + CTRL_OFF_PED) else {
        return;
    };
    if mem_read_u32(ped + ENTITY_OFF_ID) != Some(ped_id) {
        return;
    }
    MOTION_HIT_COUNT.fetch_add(1, Ordering::Relaxed);

    if !MOVE_DUMP_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    // Non-blocking try-lock: never stall or deadlock the game thread.
    if MOVE_DUMP_BUSY
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    if MOVE_DUMP_ACTIVE.load(Ordering::Acquire) {
        let buf = &mut *MOVE_DUMP_BUFFER.0.get();
        if !buf.schema_captured {
            snapshot_move_schema(buf, ctrl_addr, ped_id);
        }
        if let Some(player_addr) = mem_read_usize(ctrl_addr + CTRL_OFF_PLAYER) {
            buf.player_addr = player_addr;
            if player_addr != 0 {
                for (buf_idx, &buf_off) in PLAYER_PARAM_BUF_OFFS.iter().enumerate() {
                    let Some(param_buf_addr) = player_addr.checked_add(buf_off) else {
                        continue;
                    };
                    let mut counts = [0u8; 6];
                    if !mem_read_slice(param_buf_addr + MV_BUF_OFF_COUNT, &mut counts) {
                        continue;
                    }
                    let count_off = 0usize;
                    let used_off = MV_BUF_OFF_USED - MV_BUF_OFF_COUNT;
                    let cap_off = MV_BUF_OFF_CAP - MV_BUF_OFF_COUNT;
                    let hdr = MoveBufferHeader {
                        base: mem_read_usize(param_buf_addr + MV_BUF_OFF_BASE).unwrap_or(0),
                        count: u16::from_le_bytes([counts[count_off], counts[count_off + 1]]),
                        used: u16::from_le_bytes([counts[used_off], counts[used_off + 1]]),
                        cap: u16::from_le_bytes([counts[cap_off], counts[cap_off + 1]]),
                    };
                    buf.buf_headers[buf_idx] = hdr;
                    walk_mv_param_buffer_with(
                        buf_idx as u8,
                        hdr,
                        mem_read_slice,
                        |idx, hash, val| buf.record_signal(idx, hash, val),
                    );
                }
            }
        }
        buf.capture_hits = buf.capture_hits.saturating_add(1);
    }
    MOVE_DUMP_BUSY.store(false, Ordering::Release);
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
        // Verify all 4 call sites can reach their trampoline slots with a signed 32-bit rel32.
        let targets = [
            (RVA_SIGNAL_RUNNER_FLUSH_CALL, addr),
            (RVA_BIKE_STATE_CALL, addr + TRAMPOLINE_SLOT_STRIDE),
            (RVA_MOTION_READER_CALL1, addr + TRAMPOLINE_SLOT_STRIDE * 2),
            (RVA_MOTION_READER_CALL2, addr + TRAMPOLINE_SLOT_STRIDE * 2),
        ];
        let all_ok = targets.iter().all(|&(rva, slot)| {
            let next_rip = base.wrapping_add(rva + 5);
            i32::try_from(slot as i128 - next_rip as i128).is_ok()
        });
        if all_ok {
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
    name: &'static str,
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
        name,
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
        let mr_stub = trampoline + TRAMPOLINE_SLOT_STRIDE * 2;

        let flush_bytes = encode_abs_jmp_stub(detour_signal_flush as *const () as usize);
        let state_bytes = encode_abs_jmp_stub(detour_bike_state_set as *const () as usize);
        let mr_bytes = encode_abs_jmp_stub(detour_motion_reader as *const () as usize);
        unsafe {
            core::ptr::copy_nonoverlapping(
                flush_bytes.as_ptr(),
                flush_stub as *mut u8,
                flush_bytes.len(),
            );
            core::ptr::copy_nonoverlapping(
                state_bytes.as_ptr(),
                state_stub as *mut u8,
                state_bytes.len(),
            );
            core::ptr::copy_nonoverlapping(mr_bytes.as_ptr(), mr_stub as *mut u8, mr_bytes.len());
            let _ = win32::FlushInstructionCache(
                win32::GetCurrentProcess(),
                trampoline as *const core::ffi::c_void,
                TRAMPOLINE_SLOT_STRIDE * 3,
            );
        }

        let free_tramp = || unsafe {
            win32::VirtualFree(trampoline as *mut core::ffi::c_void, 0, win32::MEM_RELEASE);
        };

        let sites = match (
            prepare_callsite(
                "flush",
                base + RVA_SIGNAL_RUNNER_FLUSH_CALL,
                base + RVA_SIGNAL_FLUSH,
                flush_stub,
            ),
            prepare_callsite(
                "state",
                base + RVA_BIKE_STATE_CALL,
                base + RVA_BIKE_STATE_SET,
                state_stub,
            ),
            prepare_callsite(
                "mr1",
                base + RVA_MOTION_READER_CALL1,
                base + RVA_MOTION_READER,
                mr_stub,
            ),
            prepare_callsite(
                "mr2",
                base + RVA_MOTION_READER_CALL2,
                base + RVA_MOTION_READER,
                mr_stub,
            ),
        ) {
            (Ok(s0), Ok(s1), Ok(s2), Ok(s3)) => [s0, s1, s2, s3],
            (Err(e), _, _, _) | (_, Err(e), _, _) | (_, _, Err(e), _) | (_, _, _, Err(e)) => {
                free_tramp();
                return Err(e);
            }
        };

        let mut patched_count = 0usize;
        for site in &sites {
            if let Err(e) = patch_qword_atomic(
                site.qword_addr,
                site.call_addr,
                site.orig_qword,
                site.patched_qword,
            ) {
                let mut all_restored = true;
                for prev in &sites[..patched_count] {
                    if patch_qword_atomic(
                        prev.qword_addr,
                        prev.call_addr,
                        prev.patched_qword,
                        prev.orig_qword,
                    )
                    .is_err()
                    {
                        all_restored = false;
                    }
                }
                if all_restored {
                    if patched_count > 0 {
                        std::thread::sleep(Duration::from_millis(UNLOAD_DRAIN_MS));
                    }
                    free_tramp();
                } else {
                    vicehook::log(&format!(
                        "GTBikeVI [CADENCE]: WARNING partial rollback failed after error on '{}' ({e}); keeping trampoline mapped",
                        site.name
                    ));
                }
                return Err(e);
            }
            patched_count += 1;
        }

        *guard = Some(InstalledHooks { trampoline, sites });
        vicehook::log(&format!(
            "GTBikeVI [CADENCE]: 4 hooks installed (base=0x{base:X}, tramp=0x{trampoline:X}, flush=0x{:X}, state=0x{:X}, mr1=0x{:X}, mr2=0x{:X})",
            sites[0].call_addr, sites[1].call_addr, sites[2].call_addr, sites[3].call_addr
        ));
        Ok(())
    }
    #[cfg(any(not(windows), test))]
    {
        let _ = base;
        Err("cadence hooks require Windows runtime")
    }
}

/// Restore all patched `E8 rel32` call sites and release the trampoline page on plugin unload.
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
        let mut results = [false; 4];
        for (i, site) in hooks.sites.iter().enumerate() {
            results[i] = patch_qword_atomic(
                site.qword_addr,
                site.call_addr,
                site.patched_qword,
                site.orig_qword,
            )
            .is_ok();
        }

        std::thread::sleep(Duration::from_millis(UNLOAD_DRAIN_MS));

        if results.iter().all(|&ok| ok) {
            unsafe {
                win32::VirtualFree(
                    hooks.trampoline as *mut core::ffi::c_void,
                    0,
                    win32::MEM_RELEASE,
                );
            }
            vicehook::log("GTBikeVI [CADENCE]: all 4 hooks restored and trampoline freed on unload");
        } else {
            vicehook::log(&format!(
                "GTBikeVI [CADENCE]: WARNING partial hook restore (flush={}, state={}, mr1={}, mr2={}); keeping trampoline mapped",
                results[0], results[1], results[2], results[3]
            ));
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct CadenceSample {
    ped_id: u32,
    veh_id: u32,
    veh_type: Option<u8>,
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
    motion_hits: u64,
}

#[derive(Clone, Copy, Debug)]
struct EntityRefs {
    ped_ptr: *mut u8,
    ped_id: u32,
    veh_id: u32,
    veh_type: Option<u8>,
}

fn read_entity_refs(base: usize, me: Entity, veh: Entity, on_bike: bool) -> EntityRefs {
    let mut refs = EntityRefs {
        ped_ptr: core::ptr::null_mut(),
        ped_id: 0,
        veh_id: 0,
        veh_type: None,
    };

    if me.valid() {
        let entity_ref: EntityRefFn = unsafe { core::mem::transmute(base + RVA_ENTITY_REF) };
        let ped_ptr = unsafe { entity_ref(&me) };
        if !ped_ptr.is_null() {
            refs.ped_ptr = ped_ptr;
            refs.ped_id = mem_read_u32(ped_ptr as usize + ENTITY_OFF_ID).unwrap_or(0);
        }
    }
    if on_bike && veh.valid() {
        let veh_ref: VehRefFn = unsafe { core::mem::transmute(base + RVA_VEH_REF) };
        let veh_ptr = unsafe { veh_ref(&veh) };
        if !veh_ptr.is_null() {
            let vp = veh_ptr as usize;
            refs.veh_id = mem_read_u32(vp + ENTITY_OFF_ID).unwrap_or(0);
            refs.veh_type = mem_read_bytes::<1>(vp + VEH_OFF_TYPE).map(|b| b[0]);
        }
    }
    refs
}

fn read_ctrl_state(base: usize, veh_id: u32) -> Option<i32> {
    if veh_id == 0 {
        return None;
    }
    let get_ctrl: VehControlFn = unsafe { core::mem::transmute(base + RVA_VEH_CONTROL) };
    let ctrl = unsafe { get_ctrl(veh_id) };
    if ctrl.is_null() {
        return None;
    }
    mem_read_u32(ctrl as usize + VEH_CTRL_OFF_PEDAL_STATE).map(|v| v as i32)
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
        motion_hits: MOTION_HIT_COUNT.load(Ordering::Relaxed),
        ..CadenceSample::default()
    };

    if ped_id != 0 {
        let get_bb: PedBlackboardFn = unsafe { core::mem::transmute(base + RVA_PED_BLACKBOARD) };
        let comp = unsafe { get_bb(ped_id) };
        if !comp.is_null() {
            if let Some(bb_addr) = (comp as usize).checked_add(PED_BB_COMP_OFF_BB) {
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
            "{base} fh={} cm={} sh={} mh={}",
            s.flush_hits, s.flush_ctx_match as u8, s.state_hits, s.motion_hits
        )
    } else {
        base
    }
}

fn format_log_line(mode: CadenceProbeMode, s: &CadenceSample) -> String {
    let is_bike = u8::from(s.veh_type == Some(VEHICLE_TYPE_BICYCLE));
    format!(
        "GTBikeVI [CADENCE] mode={} ped=0x{:X} veh=0x{:X} vt={}(bike={is_bike}) bb_rate={} bb_state={} ctrl_state={} effort={} f0/f1={}/{} rpm={:.1} fh={} ctx=0x{:X} cm={} sh={} st={}->{} mh={}",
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
        s.motion_hits,
    )
}

fn format_move_dump_lines(buf: &MoveDumpBuffer) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!(
        "GTBikeVI [MOVE-DUMP] summary hits={} ped=0x{:X} ctrl=0x{:X} schema=0x{:X} player=0x{:X} f_entries=0x{:X} i_entries=0x{:X} f_vals=0x{:X} float_bindings={}/{} int_bindings={}/{} signals={} overflow={} bufs=[(c={},u={},cap={}),(c={},u={},cap={}),(c={},u={},cap={})]",
        buf.capture_hits,
        buf.ped_id,
        buf.ctrl_addr,
        buf.schema_addr,
        buf.player_addr,
        buf.float_entries_addr,
        buf.int_entries_addr,
        buf.float_vals_addr,
        buf.float_captured,
        buf.float_total,
        buf.int_captured,
        buf.int_total,
        buf.signal_count,
        buf.signal_overflow,
        buf.buf_headers[0].count,
        buf.buf_headers[0].used,
        buf.buf_headers[0].cap,
        buf.buf_headers[1].count,
        buf.buf_headers[1].used,
        buf.buf_headers[1].cap,
        buf.buf_headers[2].count,
        buf.buf_headers[2].used,
        buf.buf_headers[2].cap,
    ));

    for (i, b) in buf.float_bindings[..buf.float_captured].iter().enumerate() {
        lines.push(format!(
            "GTBikeVI [MOVE-DUMP] fbind[{i}] move=0x{:08X} bb=0x{:08X} scope={} in=[{:.3},{:.3}] slew={:.3} remap=0x{:X} out=[{:.3},{:.3}] flags=0x{:X} val={:.4}",
            b.move_hash,
            b.bb_key,
            b.scope,
            b.in_min,
            b.in_max,
            b.slew,
            b.remap,
            b.out_min,
            b.out_max,
            b.flags,
            b.val,
        ));
    }

    for (i, b) in buf.int_bindings[..buf.int_captured].iter().enumerate() {
        lines.push(format!(
            "GTBikeVI [MOVE-DUMP] ibind[{i}] move=0x{:08X} bb=0x{:08X} scope={} flags=0x{:X}",
            b.move_hash, b.bb_key, b.scope, b.flags,
        ));
    }

    let mut sigs: Vec<MoveSignalEntry> = buf.signals[..buf.signal_count]
        .iter()
        .copied()
        .filter(|s| s.active)
        .collect();
    sigs.sort_by_key(|s| (s.buf_idx, s.hash));
    for (i, s) in sigs.iter().enumerate() {
        lines.push(format!(
            "GTBikeVI [MOVE-DUMP] sig[{i}] buf={} hash=0x{:08X} hits={} min={:.4} max={:.4} last={:.4}",
            s.buf_idx, s.hash, s.hits, s.min, s.max, s.last,
        ));
    }
    lines
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DumpState {
    Idle,
    #[cfg(all(windows, not(test)))]
    Capturing { started_at: Instant },
    Done,
}

pub struct CadenceProbe {
    mode: CadenceProbeMode,
    sig_check: Option<Result<usize, &'static str>>,
    last_sample_at: Option<Instant>,
    last_overlay_line: String,
    hook_error: Option<&'static str>,
    dump_state: DumpState,
    last_forced_state: Option<(i32, i32)>,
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
            dump_state: DumpState::Idle,
            last_forced_state: None,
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
                "GTBikeVI [CADENCE]: all 15 GTA VI 1.0.2.1 signatures verified (base=0x{b:X})"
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
        self.dump_state = DumpState::Idle;
        self.last_forced_state = None;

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

    fn tick_dump_move(&mut self, now: Instant, refs: EntityRefs, on_bike: bool) {
        #[cfg(all(windows, not(test)))]
        match self.dump_state {
            DumpState::Idle => {
                if !on_bike || refs.ped_id == 0 {
                    self.last_overlay_line = "CAD [DUMP MOVE] MOUNT BIKE".to_string();
                    return;
                }
                MOVE_DUMP_ACTIVE.store(false, Ordering::Release);
                if MOVE_DUMP_BUSY
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    return;
                }
                unsafe {
                    (*MOVE_DUMP_BUFFER.0.get()).reset();
                }
                MOVE_DUMP_BUSY.store(false, Ordering::Release);
                PLAYER_PED_ID.store(refs.ped_id, Ordering::Release);
                PLAYER_VEH_ID.store(refs.veh_id, Ordering::Release);
                MOVE_DUMP_ACTIVE.store(true, Ordering::Release);
                self.dump_state = DumpState::Capturing { started_at: now };
                vicehook::log(&format!(
                    "GTBikeVI [MOVE-DUMP]: started 2s capture (ped=0x{:X}, veh=0x{:X})",
                    refs.ped_id, refs.veh_id
                ));
                self.last_overlay_line = "CAD [DUMP MOVE] CAPTURING 2.0s".to_string();
            }
            DumpState::Capturing { started_at } => {
                if on_bike && refs.ped_id != 0 {
                    PLAYER_PED_ID.store(refs.ped_id, Ordering::Release);
                    PLAYER_VEH_ID.store(refs.veh_id, Ordering::Release);
                }
                let elapsed = now.duration_since(started_at);
                if elapsed < MOVE_DUMP_DURATION {
                    let rem = MOVE_DUMP_DURATION.saturating_sub(elapsed).as_secs_f32();
                    self.last_overlay_line = format!(
                        "CAD [DUMP MOVE] CAPTURING {rem:.1}s mh={}",
                        MOTION_HIT_COUNT.load(Ordering::Relaxed)
                    );
                    return;
                }
                MOVE_DUMP_ACTIVE.store(false, Ordering::Release);
                if MOVE_DUMP_BUSY
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    return;
                }
                let snapshot = unsafe { (*MOVE_DUMP_BUFFER.0.get()).clone() };
                MOVE_DUMP_BUSY.store(false, Ordering::Release);
                for line in format_move_dump_lines(&snapshot) {
                    vicehook::log(&line);
                }
                vicehook::notify("GTBikeVI: MoVE dump logged to ViceHook.log");
                self.dump_state = DumpState::Done;
                self.last_overlay_line = format!(
                    "CAD [DUMP MOVE] DONE hits={} f={} i={} sig={}",
                    snapshot.capture_hits,
                    snapshot.float_captured,
                    snapshot.int_captured,
                    snapshot.signal_count
                );
            }
            DumpState::Done => {}
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = (now, refs, on_bike);
            self.dump_state = DumpState::Done;
            self.last_overlay_line = "CAD [DUMP MOVE] WIN ONLY".to_string();
        }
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

        let refs = read_entity_refs(base, me, veh, on_bike);

        // Apply active mode override before sampling so Observe/Hook reflect current state.
        match self.mode {
            CadenceProbeMode::Off | CadenceProbeMode::Observe => {
                clear_override_atomics();
            }
            CadenceProbeMode::DumpMove => {
                ACTIVE_RATE_BITS.store(0, Ordering::Release);
                STATE_OVERRIDE.store(STATE_OVERRIDE_NONE, Ordering::Release);
                self.tick_dump_move(now, refs, on_bike);
            }
            CadenceProbeMode::HookCoast | CadenceProbeMode::HookLiveCadence => {
                MOVE_DUMP_ACTIVE.store(false, Ordering::Release);
                if on_bike && refs.ped_id != 0 {
                    PLAYER_PED_ID.store(refs.ped_id, Ordering::Release);
                    PLAYER_VEH_ID.store(refs.veh_id, Ordering::Release);
                    let (rate_opt, desired_state) = match self.mode {
                        CadenceProbeMode::HookCoast => (None, BIKE_STATE_COAST),
                        CadenceProbeMode::HookLiveCadence => {
                            let ovr = compute_live_cadence_override(cadence_rpm);
                            (ovr.rate, ovr.state)
                        }
                        _ => unreachable!(),
                    };
                    ACTIVE_RATE_BITS.store(rate_opt.map_or(0, f32::to_bits), Ordering::Release);
                    STATE_OVERRIDE.store(desired_state, Ordering::Release);

                    // `0x0127BFE3` is edge-triggered on `new_state != ctrl_state`; kick
                    // `0x009F03F0(ped_ptr, veh_id, desired_state)` once whenever they differ.
                    if refs.veh_type == Some(VEHICLE_TYPE_BICYCLE)
                        && refs.veh_id != 0
                        && !refs.ped_ptr.is_null()
                    {
                        if let Some(cs) = read_ctrl_state(base, refs.veh_id) {
                            if cs != desired_state {
                                if self.last_forced_state != Some((cs, desired_state)) {
                                    vicehook::log(&format!(
                                        "GTBikeVI [CADENCE]: edge-trigger state_set(ped=0x{:X}, veh=0x{:X}, {cs}->{desired_state})",
                                        refs.ped_id, refs.veh_id
                                    ));
                                    self.last_forced_state = Some((cs, desired_state));
                                }
                                let set_state: BikeStateSetFn =
                                    unsafe { core::mem::transmute(base + RVA_BIKE_STATE_SET) };
                                unsafe { set_state(refs.ped_ptr, refs.veh_id, desired_state) };
                            } else {
                                self.last_forced_state = None;
                            }
                        }
                    }
                } else {
                    self.last_forced_state = None;
                    clear_override_atomics();
                }
            }
        }

        if self.mode != CadenceProbeMode::DumpMove {
            let due = self
                .last_sample_at
                .is_none_or(|prev| now.duration_since(prev) >= OBSERVE_INTERVAL);
            if due {
                self.last_sample_at = Some(now);
                let sample = sample_blackboard_and_ctrl(
                    base,
                    refs.ped_id,
                    refs.veh_id,
                    refs.veh_type,
                    cadence_rpm,
                );
                vicehook::log(&format_log_line(self.mode, &sample));
                self.last_overlay_line = format_overlay_line(self.mode, &sample);
            }
        }

        (!self.last_overlay_line.is_empty()).then_some(self.last_overlay_line.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_cycles_through_all_five_states() {
        let mut m = CadenceProbeMode::Off;
        let expected = [
            CadenceProbeMode::Observe,
            CadenceProbeMode::DumpMove,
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
        assert!(CadenceProbeMode::DumpMove.needs_hooks());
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
    fn callsite_patch_motion_reader_call1_disp_mod8_2() {
        // Real 1.0.2.1 motion reader call site 1: 0x0526_8721 (disp_mod8 = 2, rel32 = 0x16A -> 0x0526_8890)
        let base: usize = 0x0000_7FF6_0000_0000;
        let call_addr = base + RVA_MOTION_READER_CALL1;
        assert_eq!((call_addr + 1) & 7, 2);
        let qword_addr = (call_addr + 1) & !7;
        assert_eq!(qword_addr, base + 0x0526_8720);

        let orig_bytes: [u8; 8] = SIG_MOTION_READER_CALL1[0x10..0x18].try_into().unwrap();
        assert_eq!(orig_bytes, [0xCE, 0xE8, 0x6A, 0x01, 0x00, 0x00, 0xE8, 0x85]);
        let orig_qword = u64::from_le_bytes(orig_bytes);
        let stub_addr = base + 0x0010_0000;

        let patch = compute_callsite_patch(call_addr, orig_qword, stub_addr).unwrap();
        assert_eq!(patch.qword_addr, qword_addr);
        assert_eq!(patch.disp_mod8, 2);
        assert_eq!(patch.orig_rel32, 0x0000_016A);
        assert!(verify_call_target(
            call_addr,
            patch.orig_rel32,
            base + RVA_MOTION_READER
        ));
        assert!(verify_call_target(call_addr, patch.new_rel32, stub_addr));

        // Surrounding bytes (0..2 and 6..8) must stay untouched!
        let patched_bytes = patch.patched_qword.to_le_bytes();
        assert_eq!(&patched_bytes[0..2], &orig_bytes[0..2]);
        assert_eq!(&patched_bytes[6..8], &orig_bytes[6..8]);
        assert_eq!(
            i32::from_le_bytes([
                patched_bytes[2],
                patched_bytes[3],
                patched_bytes[4],
                patched_bytes[5],
            ]),
            patch.new_rel32
        );
    }

    #[test]
    fn callsite_patch_motion_reader_call2_disp_mod8_4() {
        // Real 1.0.2.1 motion reader call site 2: 0x030A_433B (disp_mod8 = 4, rel32 = 0x021C4550 -> 0x0526_8890)
        let base: usize = 0x0000_7FF6_0000_0000;
        let call_addr = base + RVA_MOTION_READER_CALL2;
        assert_eq!((call_addr + 1) & 7, 4);
        let qword_addr = (call_addr + 1) & !7;
        assert_eq!(qword_addr, base + 0x030A_4338);

        let orig_bytes: [u8; 8] = SIG_MOTION_READER_CALL2[0x0D..0x15].try_into().unwrap();
        assert_eq!(orig_bytes, [0x48, 0x89, 0xF1, 0xE8, 0x50, 0x45, 0x1C, 0x02]);
        let orig_qword = u64::from_le_bytes(orig_bytes);
        let stub_addr = base - 0x0010_0000;

        let patch = compute_callsite_patch(call_addr, orig_qword, stub_addr).unwrap();
        assert_eq!(patch.qword_addr, qword_addr);
        assert_eq!(patch.disp_mod8, 4);
        assert_eq!(patch.orig_rel32, 0x021C_4550);
        assert!(verify_call_target(
            call_addr,
            patch.orig_rel32,
            base + RVA_MOTION_READER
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
    fn mv_param_buffer_downward_walker_and_accumulator() {
        const CAP: usize = 0x80;
        const BASE: usize = 0x4000_0000;
        let mut mem = [0xAAu8; CAP];

        // Pack 4 entries downward at [CAP - 0x5C .. CAP] = [0x24 .. 0x80]:
        //   0x24..0x38 (0x14): float hash=0x11112222 val=1.25
        //   0x38..0x48 (0x10): int   hash=0xDEADBEEF ptype=2 (must be skipped)
        //   0x48..0x58 (0x10): short float hash=0xBAD00001 stride=0x10 < 0x14 (must be skipped)
        //   0x58..0x80 (0x28): float hash=0x33334444 val=-0.50 (padded stride 0x28)
        let write_entry = |buf: &mut [u8], off: usize, hash: u32, stride: u8, ptype: u8, val: f32| {
            buf[off + 0x08..off + 0x0C].copy_from_slice(&hash.to_le_bytes());
            buf[off + 0x0E] = stride;
            buf[off + 0x0F] = ptype;
            if stride >= 0x14 {
                buf[off + 0x10..off + 0x14].copy_from_slice(&val.to_le_bytes());
            }
        };
        write_entry(&mut mem, 0x24, 0x1111_2222, 0x14, MV_PARAM_TYPE_FLOAT, 1.25);
        write_entry(&mut mem, 0x38, 0xDEAD_BEEF, 0x10, 2, 0.0);
        write_entry(&mut mem, 0x48, 0xBAD0_0001, 0x10, MV_PARAM_TYPE_FLOAT, 0.0);
        write_entry(&mut mem, 0x58, 0x3333_4444, 0x28, MV_PARAM_TYPE_FLOAT, -0.50);

        let hdr = MoveBufferHeader {
            base: BASE,
            count: 4,
            used: 0x5C,
            cap: CAP as u16,
        };
        let read_mem = |buf: &[u8], addr: usize, out: &mut [u8]| -> bool {
            let Some(rel) = addr.checked_sub(BASE) else {
                return false;
            };
            if rel + out.len() > buf.len() {
                return false;
            }
            out.copy_from_slice(&buf[rel..rel + out.len()]);
            true
        };

        let mut dump = MoveDumpBuffer::new();
        let walked = walk_mv_param_buffer_with(
            1,
            hdr,
            |a, o| read_mem(&mem, a, o),
            |idx, hash, val| dump.record_signal(idx, hash, val),
        );
        assert_eq!(walked, 4);
        assert_eq!(dump.signal_count, 2);
        assert_eq!(dump.signal_overflow, 0);
        assert_eq!(
            dump.signals[0],
            MoveSignalEntry {
                hash: 0x1111_2222,
                buf_idx: 1,
                active: true,
                hits: 1,
                min: 1.25,
                max: 1.25,
                last: 1.25,
            }
        );
        assert_eq!(
            dump.signals[1],
            MoveSignalEntry {
                hash: 0x3333_4444,
                buf_idx: 1,
                active: true,
                hits: 1,
                min: -0.50,
                max: -0.50,
                last: -0.50,
            }
        );

        // Second pass with updated float values accumulates min/max/last/hits cleanly.
        write_entry(&mut mem, 0x24, 0x1111_2222, 0x14, MV_PARAM_TYPE_FLOAT, 0.25);
        let walked2 = walk_mv_param_buffer_with(
            1,
            hdr,
            |a, o| read_mem(&mem, a, o),
            |idx, hash, val| dump.record_signal(idx, hash, val),
        );
        assert_eq!(walked2, 4);
        assert_eq!(dump.signal_count, 2);
        assert_eq!(dump.signals[0].hits, 2);
        assert_eq!(dump.signals[0].min, 0.25);
        assert_eq!(dump.signals[0].max, 1.25);
        assert_eq!(dump.signals[0].last, 0.25);

        // Same hash in a different buffer gets its own slot.
        walk_mv_param_buffer_with(
            2,
            hdr,
            |a, o| read_mem(&mem, a, o),
            |idx, hash, val| dump.record_signal(idx, hash, val),
        );
        assert_eq!(dump.signal_count, 4);

        // Safety guards: zero base, empty used, used > cap, and invalid stride < 0x10.
        assert_eq!(
            walk_mv_param_buffer_with(
                0,
                MoveBufferHeader { base: 0, count: 1, used: 0x14, cap: 0x40 },
                |a, o| read_mem(&mem, a, o),
                |_, _, _| panic!("should not emit"),
            ),
            0
        );
        assert_eq!(
            walk_mv_param_buffer_with(
                0,
                MoveBufferHeader { base: BASE, count: 0, used: 0, cap: 0x40 },
                |a, o| read_mem(&mem, a, o),
                |_, _, _| panic!("should not emit"),
            ),
            0
        );
        assert_eq!(
            walk_mv_param_buffer_with(
                0,
                MoveBufferHeader { base: BASE, count: 1, used: 0x90, cap: 0x80 },
                |a, o| read_mem(&mem, a, o),
                |_, _, _| panic!("should not emit"),
            ),
            0
        );
        mem[0x24 + 0x0E] = 0x08; // corrupt stride < 0x10 stops immediately
        assert_eq!(
            walk_mv_param_buffer_with(
                0,
                hdr,
                |a, o| read_mem(&mem, a, o),
                |_, _, _| panic!("should not emit"),
            ),
            0
        );

        // Table overflow increments signal_overflow without panicking or overwriting.
        for i in 0..(MAX_MOVE_SIGNALS + 5) {
            dump.record_signal(0, i as u32, i as f32);
        }
        assert_eq!(dump.signal_count, MAX_MOVE_SIGNALS);
        assert_eq!(dump.signal_overflow, 9);

        // Formatting and reset work cleanly without panicking.
        dump.reset();
        assert!(!dump.schema_captured);
        assert_eq!(dump.signal_count, 0);
        assert_eq!(dump.signal_overflow, 0);
        dump.schema_captured = true;
        dump.ctrl_addr = 0x1000;
        dump.ped_id = 0x42;
        dump.schema_addr = 0x2000;
        dump.player_addr = 0x3000;
        dump.float_entries_addr = 0x4000;
        dump.int_entries_addr = 0x5000;
        dump.float_vals_addr = 0x6000;
        dump.float_total = 1;
        dump.float_captured = 1;
        dump.float_bindings[0] = FloatBinding {
            move_hash: 0xAAAA_BBBB,
            bb_key: BB_KEY_BIKE_PEDAL_RATE,
            scope: 1,
            in_min: 0.0,
            in_max: 2.0,
            slew: 10.0,
            remap: 1,
            out_min: 0.0,
            out_max: 1.0,
            flags: 0x0A,
            val: 0.75,
        };
        dump.int_total = 1;
        dump.int_captured = 1;
        dump.int_bindings[0] = IntBinding {
            move_hash: 0xCCCC_DDDD,
            bb_key: BB_KEY_BIKE_PEDAL_STATE,
            scope: 2,
            flags: 0x8000,
        };
        dump.buf_headers[0] = MoveBufferHeader {
            base: BASE,
            count: 1,
            used: 0x14,
            cap: CAP as u16,
        };
        dump.record_signal(0, 0x1111_2222, 0.5);
        dump.capture_hits = 7;
        let lines = format_move_dump_lines(&dump);
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with("GTBikeVI [MOVE-DUMP] summary hits=7"));
        assert!(lines[1].contains("bb=0xFD3C3275"));
        assert!(lines[2].contains("bb=0x42DA9210"));
        assert!(lines[3].contains("hash=0x11112222"));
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
        assert_eq!(SIG_MOTION_READER.len(), 28);
        assert_eq!(SIG_MOTION_READER_CALL1.len(), 24);
        assert_eq!(SIG_MOTION_READER_CALL2.len(), 24);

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
        assert_eq!(SIG_MOTION_READER_CALL1[MOTION_READER_CALL1_OFF], 0xE8);
        assert_eq!(SIG_MOTION_READER_CALL2[MOTION_READER_CALL2_OFF], 0xE8);
    }

    #[test]
    fn restore_on_unload_is_safe_noop_when_no_hooks_installed() {
        restore_on_unload();
    }
}
