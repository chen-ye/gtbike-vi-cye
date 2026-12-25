//! Opt-in, signature-guarded GTA VI (`1.0.2.1`) Bicycle Cadence MoVE Probe.
//!
//! Replaces the ruled-out `SET_PED_MOVE_RATE_OVERRIDE` / `SET_TRANSFORM_RATE_FOR_ANIMATION`
//! no-ops on `,` (`VK_OEM_COMMA`, `0xBC`) with a live diagnostic probe targeting the verified
//! 3-stage ECS Blackboard -> MoVE bicycle pedaling pipeline:
//!
//! 1. Stance writer `0x0127B980` -> `0x009F03F0` (`0x42DA9210` / `veh_control + 0xE8`),
//!    pulsing `ActionDirtyComp(ped_id) + 0x62 = 1` (`0x04E371C0`) to trigger ActionTree transitions
//! 2. Rate runner `0x01221FE0` (vtable `0x065C7310`) -> `0x051DB2E0` -> `0xFD3C3275`
//! 3. Ped/Vehicle 6-phase `fwAnimDirector` -> `fwMoveNetworkPlayer` manager (`0x04D9FA40`,
//!    SEH-safe traversal guarded by `0x05306060` signature) + universal `InsertFloatInner` funnel (`0x04E4DFB2` -> `0x04DA2EE0`)
//!
//! Modes cycled on `,`:
//! - `Off` (default — zero code patching, zero per-frame work)
//! - `Observe` (4 Hz read-only pre-write telemetry on overlay + `ViceHook.log`, zero patching)
//! - `DumpMove` (1-shot 2 s capture of ped+bike 6-phase `fwMoveNetworkPlayer` + child sub-network 5-buffer parameter sets; with `--features cadence-hooks`, also sniffs `0x04E4DFB2` float signals)
//! - `HookCoast` (zero-patch: `vehiclePedal(VH_PEDAL_GAS, 0.0, 60)` + `bb_bool[0x0000_0003_43F8_EDCE] = 1` + `ActionDirtyComp + 0x62 = 1` pulse when `latch != 0` for instant at-speed coasting with zero braking; with `--features cadence-hooks`, also intercepts `0x0127BFE3`)
//! - `HookLiveCadence` (zero-patch: `rpm <= 5.0` coasts via `VH_PEDAL_GAS = 0.0` + `bb_bool = 1` + `ActionDirtyComp + 0x62` pulse; `rpm > 5.0` clears `bb_bool = 0`, mutes the live `BikePedalRateRunner->count = 0` via SEH-safe bucket walk so `0x051DB2E0` stops overwriting `0xFD3C3275`, and writes `rate = clamp(rpm / 75.0, 0.25, 2.2)` via `0x00320C60`; with `--features cadence-hooks`, also installs flush & state hooks)
//!
//! **Feature gate:** RWX trampoline/detour patching (`VirtualAlloc`, `VirtualProtect`,
//! `VirtualFree`, `FlushInstructionCache`, `GetCurrentProcess`) is compiled only with
//! `--features cadence-hooks` (off by default).
//!
//! **Hot-reload safety:** Call `restore_on_unload()` from `__gtbikevi_unload` before unloading.

#[cfg(all(windows, not(test)))]
use core::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
#[cfg(all(windows, not(test)))]
use std::sync::atomic::AtomicU8;
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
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
pub const BB_KEY_BIKE_PEDAL_STATE: u32 = 0x42DA_9210; // i32, flags 0x8000 (zero-extended in 0x0127BEDE)
pub const BB_KEY_PEDAL_STATE_LATCHED: u32 = 0x779D_E490; // i32, zero-extended in 0x0127BEF9 (compared vs 0x42DA9210)
/// 64-bit coast bool key from `0x0127BBAB..0x0127BC16` (`0x0000_0003_2456_C4E8 + 0x1FA2_28E6`).
pub const BB_KEY_COAST_BOOL: u64 = 0x0000_0003_43F8_EDCE;
#[cfg(all(windows, not(test)))]
pub const BB_SET_BOOL_FLAGS_COAST: u16 = 3;
pub const RVA_BIKE_PEDAL_RATE_VTABLE: usize = 0x065C_7310;

pub const VEHICLE_TYPE_BICYCLE: u8 = 8; // at CVehicle + 0xFA
pub const VEH_OFF_TYPE: usize = 0xFA;
pub const ENTITY_OFF_ID: usize = 0x9C; // u32, both CPed and CVehicle
pub const PED_BB_COMP_OFF_BB: usize = 0x40; // CBlackboard* = comp + 0x40
#[cfg(all(windows, not(test)))]
pub const ACTION_DIRTY_OFF_FLAG: usize = 0x62; // u8 dirty flag on ActionDirtyComp
pub const VEH_CTRL_OFF_PEDAL_STATE: usize = 0xE8; // i32
pub const VEH_CTRL_OFF_PEDAL_EFFORT: usize = 0xEC; // f32
pub const VEH_CTRL_OFF_COAST_FLAG: usize = 0xF0; // u8
pub const VEH_CTRL_OFF_PEDAL_ACTIVE: usize = 0xF1; // u8

pub const BIKE_STATE_COAST: i32 = 0; // COAST / FREEWHEEL
#[cfg(test)]
pub const BIKE_STATE_KICKOFF: i32 = 1; // PEDAL KICK-OFF
pub const BIKE_STATE_PEDAL: i32 = 2; // CRUISE / PEDAL
#[cfg(test)]
pub const BIKE_STATE_SPRINT: i32 = 3; // SPRINT
const STATE_OVERRIDE_NONE: i32 = i32::MIN;

// --- Verified 1.0.2.1 fwAnimDirector & fwMoveNetworkPlayer layout ---
/// Global `u8` MoVE component type index (`*(u8*)(base + RVA_MOVE_COMP_TYPE)`, valid `< 22`).
/// Referenced by `SIG_GET_MOVE_SLOT` (`0x05306060 + 7 + 0x058B88A1 = 0x0ABBE908`).
pub const RVA_MOVE_COMP_TYPE: usize = 0x0ABB_E908;
pub const ANIM_DIR_MAX_COMP_TYPES: usize = 22;
/// `22 × 6` `u8` index map at `mgr + 0x18..+0x9C` (`phase = -1..=4`, `k = 0..6`).
pub const ANIM_DIR_OFF_SLOT_MAP: usize = 0x18;
/// `fwAnimDirectorComponent* m_Components[30]` at `mgr + 0xA0..+0x190`.
pub const ANIM_DIR_OFF_COMPONENTS: usize = 0xA0;
/// `u32 m_ComponentCount` (`<= 30`) at `mgr + 0x190`.
pub const ANIM_DIR_OFF_COMP_COUNT: usize = 0x190;
/// Empty-slot sentinel in the index map (`0x05306060` unsafely reads `mgr + 0xA0 + 0x1E * 8` = `mgr + 0x190`).
pub const ANIM_DIR_EMPTY_SLOT: usize = 0x1E;
pub const ANIM_COMP_OFF_TYPE: usize = 0x11; // u8 comp_type (must equal move_type)
pub const ANIM_COMP_OFF_PLAYER: usize = 0x18; // fwMoveNetworkPlayer* m_Player

/// All 5 `mvParameterBuffer` offsets on `fwMoveNetworkPlayer` (stride `0x30`):
/// inputs (`+0x10` idx `0..2`): `+0x18`, `+0x48`; outputs (`+0x78` idx `0..3`): `+0x80`, `+0xB0`, `+0xE0`.
pub const PLAYER_PARAM_BUF_COUNT: usize = 5;
pub const PLAYER_PARAM_BUF_OFFS: [usize; PLAYER_PARAM_BUF_COUNT] = [0x18, 0x48, 0x80, 0xB0, 0xE0];
/// Child sub-network linked list on `fwMoveNetworkPlayer`.
pub const PLAYER_OFF_FIRST_CHILD: usize = 0x218;
pub const PLAYER_OFF_NEXT_SIBLING: usize = 0x210;
pub const MAX_MOVE_CHILDREN_PER_SLOT: usize = 16;
#[cfg(all(windows, not(test)))]
pub const MV_BUF_OFF_BASE: usize = 0x08;
#[cfg(all(windows, not(test)))]
pub const MV_BUF_OFF_TYPE_MASK: usize = 0x18;
#[cfg(all(windows, not(test)))]
pub const MV_BUF_OFF_COUNT: usize = 0x24;
#[cfg(all(windows, not(test)))]
pub const MV_BUF_OFF_USED: usize = 0x26;
#[cfg(all(windows, not(test)))]
pub const MV_BUF_OFF_CAP: usize = 0x28;
pub const MV_PARAM_TYPE_TOMBSTONE: u8 = 0x00;
pub const MV_PARAM_TYPE_BOOL_A: u8 = 0x02;
pub const MV_PARAM_TYPE_BOOL_B: u8 = 0x03;
pub const MV_PARAM_TYPE_FLOAT: u8 = 0x04;
pub const MV_PARAM_TYPE_U32: u8 = 0x05;
pub const MV_PARAM_TYPE_I32: u8 = 0x06;
pub const MV_PARAM_TYPE_EVENT: u8 = 0x0A;
pub const MV_PARAM_TYPE_BOOL_D: u8 = 0x0D;
pub const MV_PARAM_TYPE_CLIP: u8 = 0x1A;
pub const MV_PARAM_MIN_HEADER: usize = 0x10;
#[cfg(any(test, feature = "cadence-hooks"))]
pub const MV_PARAM_MIN_FLOAT_STRIDE: usize = 0x14;
const MV_PARAM_MAX_STEPS: usize = 512;
const MV_BUF_MAX_SANE_CAP: u16 = 0xFFFF;
const MV_BUF_MAX_SANE_COUNT: u16 = 0x1000;
const MIN_USER_PTR: usize = 0x0001_0000;
const MAX_USER_PTR: usize = 0x0000_8000_0000_0000;

pub const OWNER_PED: u8 = 0;
pub const OWNER_VEH: u8 = 1;
pub const MAX_MOVE_SLOTS_PER_OWNER: usize = 6;
/// Root slots + bounded child sub-network `fwMoveNetworkPlayer*`s across ped and vehicle.
pub const MAX_MOVE_SLOTS_TOTAL: usize = 48;
/// Buffer range slots across root and child players (well above 2 * 6 * 5 = 60).
pub const MAX_MOVE_RANGES: usize = 128;
pub const MAX_MOVE_SIGNALS: usize = 256;
#[cfg(all(windows, not(test)))]
const MOVE_DUMP_DURATION: Duration = Duration::from_secs(2);

pub const LIVE_CADENCE_DEADZONE_RPM: f32 = 5.0;
pub const LIVE_CADENCE_REF_RPM: f32 = 75.0;
pub const LIVE_CADENCE_MIN_RATE: f32 = 0.25;
pub const LIVE_CADENCE_MAX_RATE: f32 = 2.2;

// --- Verified 1.0.2.1 signal-runner bucket list layout ---
pub const RVA_RUNNER_MGR_CAT_SIG: usize = 0x0032_05D2;
pub const RVA_RUNNER_CAT_REM_SIG: usize = 0x020C_46AC;
pub const RVA_RUNNER_MGR_PTR: usize = 0x09FE_EFC8;
pub const RVA_RUNNER_CAT_ID: usize = 0x09A9_E970;
pub const RUNNER_MGR_OFF_BUCKETS: usize = 0xB8;
pub const RUNNER_BUCKET_MASK: u32 = 0x1_FFFF;
pub const RUNNER_BUCKET_STRIDE: usize = 16;
pub const RUNNER_CAT_ENTRY_STRIDE: usize = 0x18;
pub const RUNNER_CAT_OFF_ID: usize = 0x10;
pub const RUNNER_CONT_OFF_COUNT: usize = 0x34;
pub const RUNNER_CONT_OFF_ARRAY: usize = 0x38;
pub const RUNNER_OFF_COUNT: usize = 0x0C;
pub const RUNNER_OFF_ENTRIES: usize = 0x10;
pub const RUNNER_MAX_WALK: u32 = 64;

const OBSERVE_INTERVAL: Duration = Duration::from_millis(250); // 4 Hz
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
const UNLOAD_DRAIN_MS: u64 = 20;
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
const TRAMPOLINE_SIZE: usize = 4096;
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
const TRAMPOLINE_SCAN_LIMIT: usize = 0x4000_0000; // ±1 GiB (well within ±2 GiB rel32)
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
const TRAMPOLINE_SCAN_STEP: usize = 0x0001_0000; // 64 KiB allocation granularity
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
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

/// `[UNIQUE]` `BbTryGetBool(bb: *mut u8, key: u64, out: *mut u8) -> u8` (verified at `0x0004D588`, +0xE8).
pub const RVA_BB_TRY_GET_BOOL: usize = 0x0004_D4A0;
pub const RVA_BB_TRY_GET_BOOL_SIG: usize = 0x0004_D588;
pub const SIG_BB_TRY_GET_BOOL: [u8; 24] = [
    0x41, 0x8B, 0x86, 0x50, 0x18, 0x00, 0x00, 0x85, 0xC0, 0x0F, 0x84, 0xFC, 0x00, 0x00, 0x00, 0x48,
    0x89, 0xD9, 0x89, 0xDA, 0x49, 0xB8, 0xB1, 0xBF,
];

/// `[UNIQUE]` `BbSetBool(bb: *mut u8, key: u64, val: *const u8, flags: u16)` (verified at `0x00264AC0`).
pub const RVA_BB_SET_BOOL: usize = 0x0026_4AC0;
pub const SIG_BB_SET_BOOL: [u8; 24] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x68,
    0xC5, 0xF8, 0x29, 0x74, 0x24, 0x50, 0x66, 0x44,
];

pub const RVA_SIGNAL_FLUSH: usize = 0x051D_B2E0;
pub const SIG_SIGNAL_FLUSH: [u8; 28] = [
    0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x41, 0x0C, 0x48, 0x85, 0xC0, 0x74,
    0x42, 0x48, 0x8B, 0x79, 0x10, 0x48, 0x6B, 0xD8, 0x38, 0x48, 0x89, 0xD6,
];

pub const RVA_SIGNAL_RUNNER_FLUSH_SIG: usize = 0x051D_B228;
#[cfg(any(test, feature = "cadence-hooks"))]
pub const SIGNAL_RUNNER_FLUSH_CALL_OFF: usize = 0x12;
#[cfg(feature = "cadence-hooks")]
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
#[cfg(any(test, feature = "cadence-hooks"))]
pub const BIKE_STATE_CALL_OFF: usize = 0x0F;
#[cfg(feature = "cadence-hooks")]
pub const RVA_BIKE_STATE_CALL: usize = RVA_BIKE_STATE_CALLSITE_SIG + BIKE_STATE_CALL_OFF; // 0x0127_BFE3 (disp_mod8 = 4)
pub const SIG_BIKE_STATE_CALLSITE: [u8; 24] = [
    0x45, 0x89, 0xE0, 0x0F, 0x92, 0xC3, 0x8B, 0x91, 0x9C, 0x00, 0x00, 0x00, 0x48, 0x89, 0xE9, 0xE8,
    0x08, 0x44, 0x77, 0xFF, 0x08, 0x5C, 0x24, 0x40,
];

pub const RVA_ACTION_DIRTY_COMP: usize = 0x04E3_71C0;
pub const SIG_ACTION_DIRTY_COMP: [u8; 28] = [
    0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E, 0x00, 0x3D, 0x00, 0x00, 0x06, 0x00, 0x75, 0x34, 0x81, 0xE1,
    0xFF, 0xFF, 0x01, 0x00, 0x0F, 0xAF, 0x0D, 0xF1, 0x7C, 0xD8, 0x05, 0x48,
];

/// `[UNIQUE]` `0x003205D2` (`count = 1`): loads `RVA_RUNNER_MGR_PTR` (`0x09FE_EFC8`) and `RVA_RUNNER_CAT_ID` (`0x09A9_E970`).
pub const SIG_RUNNER_MGR_CAT: [u8; 24] = [
    0x48, 0x8B, 0x05, 0xEF, 0xE9, 0xCC, 0x09, 0x44, 0x8B, 0x0D, 0x90, 0xE3, 0x77, 0x09, 0x49, 0x89,
    0xF0, 0x48, 0x8B, 0x49, 0x10, 0x8B, 0x91, 0x9C,
];

/// `[UNIQUE]` `0x020C46AC` (`count = 1`): runner removal path loading `RVA_RUNNER_MGR_PTR` and `RVA_RUNNER_CAT_ID`.
pub const SIG_RUNNER_CAT_REM: [u8; 24] = [
    0x48, 0x8B, 0x05, 0x15, 0xA9, 0xF2, 0x07, 0x44, 0x8B, 0x0D, 0xB6, 0xA2, 0x9D, 0x07, 0x49, 0x89,
    0xF0, 0x48, 0x8B, 0x49, 0x10, 0x8B, 0x91, 0x9C,
];

pub const RVA_MOVE_MGR: usize = 0x04D9_FA40;
pub const SIG_MOVE_MGR: [u8; 24] = [
    0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x74, 0x09, 0x48, 0x8B,
    0x40, 0x30, 0x48, 0x83, 0xC4, 0x28, 0xC3, 0x31,
];

pub const RVA_GET_MOVE_SLOT: usize = 0x0530_6060;
pub const SIG_GET_MOVE_SLOT: [u8; 28] = [
    0x0F, 0xB6, 0x05, 0xA1, 0x88, 0x8B, 0x05, 0x48, 0x0F, 0xBE, 0xD2, 0x48, 0x8D, 0x04, 0x40, 0x48,
    0x8D, 0x04, 0x42, 0x0F, 0xB6, 0x44, 0x01, 0x19, 0x48, 0x8B, 0x84, 0xC1,
];

#[cfg(feature = "cadence-hooks")]
pub const RVA_INSERT_FLOAT_INNER: usize = 0x04DA_2EE0;
pub const RVA_INSERT_FLOAT_HASH_CALL_SIG: usize = 0x04E4_DFA4;
#[cfg(any(test, feature = "cadence-hooks"))]
pub const INSERT_FLOAT_CALL_OFF: usize = 0x0E;
#[cfg(feature = "cadence-hooks")]
pub const RVA_INSERT_FLOAT_CALL: usize =
    RVA_INSERT_FLOAT_HASH_CALL_SIG + INSERT_FLOAT_CALL_OFF; // 0x04E4_DFB2 (disp_mod8 = 3)
pub const SIG_INSERT_FLOAT_HASH_CALL: [u8; 24] = [
    0xC1, 0x85, 0xD2, 0x75, 0x02, 0x31, 0xC9, 0x84, 0xC9, 0x75, 0x59, 0x48, 0x89, 0xC1, 0xE8, 0x29,
    0x4F, 0xF5, 0xFF, 0x48, 0x85, 0xC0, 0x74, 0x3F,
];

type EntityRefFn = unsafe extern "C" fn(*const Entity) -> *mut u8;
type VehRefFn = unsafe extern "C" fn(*const Entity) -> *mut u8;
type PedBlackboardFn = unsafe extern "C" fn(u32) -> *mut u8;
type VehControlFn = unsafe extern "C" fn(u32) -> *mut u8;
#[cfg(all(windows, not(test)))]
type SignalSetWrapperFn = unsafe extern "C" fn(u32, u32, f32);
type BbTryGetFloatFn = unsafe extern "C" fn(*mut u8, u64, *mut f32) -> u8;
type BbTryGetIntFn = unsafe extern "C" fn(*mut u8, u64, *mut i32) -> u8;
type BbTryGetBoolFn = unsafe extern "C" fn(*mut u8, u64, *mut u8) -> u8;
#[cfg(all(windows, not(test)))]
type BbSetBoolFn = unsafe extern "C" fn(*mut u8, u64, *const u8, u16);
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
type SignalFlushFn = unsafe extern "C" fn(*mut u8, *mut u8);
#[cfg(feature = "cadence-hooks")]
type BikeStateSetFn = unsafe extern "C" fn(*mut u8, u32, i32);
#[cfg(all(windows, not(test)))]
type ActionDirtyCompFn = unsafe extern "C" fn(u32) -> *mut u8;
#[cfg(all(windows, not(test)))]
type MoveMgrFn = unsafe extern "C" fn(u32) -> *mut u8;
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
type InsertFloatInnerFn = unsafe extern "C" fn(*mut u8) -> u64;

#[cfg(all(windows, not(test)))]
mod win32 {
    use core::ffi::c_void;

    #[cfg(feature = "cadence-hooks")]
    pub const MEM_COMMIT: u32 = 0x1000;
    #[cfg(feature = "cadence-hooks")]
    pub const MEM_RESERVE: u32 = 0x2000;
    #[cfg(feature = "cadence-hooks")]
    pub const MEM_RELEASE: u32 = 0x8000;
    #[cfg(feature = "cadence-hooks")]
    pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetModuleHandleA(lp_module_name: *const u8) -> *mut c_void;
        #[cfg(feature = "cadence-hooks")]
        pub fn GetCurrentProcess() -> *mut c_void;
        #[cfg(feature = "cadence-hooks")]
        pub fn VirtualAlloc(
            lp_address: *mut c_void,
            dw_size: usize,
            fl_allocation_type: u32,
            fl_protect: u32,
        ) -> *mut c_void;
        #[cfg(feature = "cadence-hooks")]
        pub fn VirtualFree(lp_address: *mut c_void, dw_size: usize, dw_free_type: u32) -> i32;
        #[cfg(feature = "cadence-hooks")]
        pub fn VirtualProtect(
            lp_address: *mut c_void,
            dw_size: usize,
            fl_new_protect: u32,
            lpfl_old_protect: *mut u32,
        ) -> i32;
        #[cfg(feature = "cadence-hooks")]
        pub fn FlushInstructionCache(
            h_process: *mut c_void,
            lp_base_address: *const c_void,
            dw_size: usize,
        ) -> i32;
    }
}

// --- Lock-free detour shared state ---
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
static HOOK_GAME_BASE: AtomicUsize = AtomicUsize::new(0);
static PLAYER_PED_ID: AtomicU32 = AtomicU32::new(0);
static PLAYER_VEH_ID: AtomicU32 = AtomicU32::new(0);
static COAST_BOOL_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, not(test)))]
static COAST_BOOL_BASE: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, not(test)))]
static COAST_BOOL_PED_ID: AtomicU32 = AtomicU32::new(0);
static RUNNER_MUTED: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, not(test)))]
static RUNNER_MUTED_BASE: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, not(test)))]
static RUNNER_MUTED_PED_ID: AtomicU32 = AtomicU32::new(0);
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
static ACTION_DIRTY_PULSES: AtomicU64 = AtomicU64::new(0);
static INSERT_FLOAT_TOTAL_HITS: AtomicU64 = AtomicU64::new(0);
static INSERT_FLOAT_MATCH_HITS: AtomicU64 = AtomicU64::new(0);

static MOVE_DUMP_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, not(test)))]
static MOVE_DUMP_BUSY: AtomicBool = AtomicBool::new(false);

// Lock-free atomic range table read by `detour_insert_float` during `DumpMove`.
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
const ZERO_ATOMIC_USIZE: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
const ZERO_ATOMIC_U8: AtomicU8 = AtomicU8::new(0);
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
static MOVE_RANGE_COUNT: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
static MOVE_RANGE_BASE: [AtomicUsize; MAX_MOVE_RANGES] = [ZERO_ATOMIC_USIZE; MAX_MOVE_RANGES];
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
static MOVE_RANGE_END: [AtomicUsize; MAX_MOVE_RANGES] = [ZERO_ATOMIC_USIZE; MAX_MOVE_RANGES];
#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
static MOVE_RANGE_META: [AtomicU8; MAX_MOVE_RANGES] = [ZERO_ATOMIC_U8; MAX_MOVE_RANGES];

#[cfg(all(windows, not(test)))]
struct SyncMoveDump(UnsafeCell<MoveDumpBuffer>);

#[cfg(all(windows, not(test)))]
unsafe impl Sync for SyncMoveDump {}

#[cfg(all(windows, not(test)))]
static MOVE_DUMP_BUFFER: SyncMoveDump = SyncMoveDump(UnsafeCell::new(MoveDumpBuffer::new()));

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
static HOOK_STATE: Mutex<Option<InstalledHooks>> = Mutex::new(None);

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
#[derive(Clone, Copy, Debug)]
struct PatchedCallsite {
    name: &'static str,
    call_addr: usize,
    qword_addr: usize,
    orig_qword: u64,
    patched_qword: u64,
}

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
#[derive(Clone, Copy, Debug)]
struct InstalledHooks {
    trampoline: usize,
    sites: [PatchedCallsite; 3],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MoveBufferHeader {
    pub base: usize,
    pub type_mask: u64,
    pub count: u16,
    pub used: u16,
    pub cap: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MoveSlotInfo {
    pub owner: u8,
    pub slot: u8,
    pub phase: i8,
    pub is_child: bool,
    pub raw_ptr: usize,
    pub player: usize,
    pub buf_headers: [MoveBufferHeader; PLAYER_PARAM_BUF_COUNT],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MoveRange {
    pub base: usize,
    pub end: usize,
    pub owner: u8,
    pub buf_idx: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalSource {
    Buffer,
    #[cfg(any(test, feature = "cadence-hooks"))]
    Hook,
}

/// Decoded payload from any `mvParameterBuffer` entry `ptype`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamValue {
    Float(f32),
    I32(i32),
    U32(u32),
    Bool(bool),
    Event,
    Vec4([f32; 4]),
    Clip(u64),
    Ptr(u64),
    Raw([u8; 8]),
}

impl Default for ParamValue {
    fn default() -> Self {
        Self::Float(0.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoveSignalEntry {
    pub hash: u32,
    pub owner: u8,
    pub buf_idx: u8,
    pub ptype: u8,
    pub active: bool,
    pub hits: u32,
    pub buf_hits: u32,
    pub hook_hits: u32,
    pub min: f32,
    pub max: f32,
    pub last: f32,
    pub last_val: ParamValue,
}

#[derive(Clone)]
pub struct MoveDumpBuffer {
    pub ped_id: u32,
    pub veh_id: u32,
    pub ped_mgr_addr: usize,
    pub veh_mgr_addr: usize,
    pub slot_count: usize,
    pub slots: [MoveSlotInfo; MAX_MOVE_SLOTS_TOTAL],
    pub range_count: usize,
    #[cfg(all(windows, not(test)))]
    pub ranges: [MoveRange; MAX_MOVE_RANGES],
    pub signal_count: usize,
    pub signal_overflow: u32,
    pub signals: [MoveSignalEntry; MAX_MOVE_SIGNALS],
    pub capture_hits: u32,
    pub hook_total_hits: u64,
    pub hook_match_hits: u64,
}

impl MoveDumpBuffer {
    pub const fn new() -> Self {
        Self {
            ped_id: 0,
            veh_id: 0,
            ped_mgr_addr: 0,
            veh_mgr_addr: 0,
            slot_count: 0,
            slots: [MoveSlotInfo {
                owner: 0,
                slot: 0,
                phase: 0,
                is_child: false,
                raw_ptr: 0,
                player: 0,
                buf_headers: [MoveBufferHeader {
                    base: 0,
                    type_mask: 0,
                    count: 0,
                    used: 0,
                    cap: 0,
                }; PLAYER_PARAM_BUF_COUNT],
            }; MAX_MOVE_SLOTS_TOTAL],
            range_count: 0,
            #[cfg(all(windows, not(test)))]
            ranges: [MoveRange {
                base: 0,
                end: 0,
                owner: 0,
                buf_idx: 0,
            }; MAX_MOVE_RANGES],
            signal_count: 0,
            signal_overflow: 0,
            signals: [MoveSignalEntry {
                hash: 0,
                owner: 0,
                buf_idx: 0,
                ptype: 0,
                active: false,
                hits: 0,
                buf_hits: 0,
                hook_hits: 0,
                min: 0.0,
                max: 0.0,
                last: 0.0,
                last_val: ParamValue::Float(0.0),
            }; MAX_MOVE_SIGNALS],
            capture_hits: 0,
            hook_total_hits: 0,
            hook_match_hits: 0,
        }
    }

    pub fn reset(&mut self) {
        self.ped_id = 0;
        self.veh_id = 0;
        self.ped_mgr_addr = 0;
        self.veh_mgr_addr = 0;
        self.slot_count = 0;
        self.range_count = 0;
        self.signal_count = 0;
        self.signal_overflow = 0;
        for slot in &mut self.signals {
            slot.active = false;
        }
        self.capture_hits = 0;
        self.hook_total_hits = 0;
        self.hook_match_hits = 0;
    }

    pub fn record_param(
        &mut self,
        owner: u8,
        buf_idx: u8,
        ptype: u8,
        hash: u32,
        value: ParamValue,
        source: SignalSource,
    ) {
        for slot in &mut self.signals[..self.signal_count] {
            if slot.active && slot.owner == owner && slot.ptype == ptype && slot.hash == hash {
                slot.hits = slot.hits.saturating_add(1);
                match source {
                    SignalSource::Buffer => slot.buf_hits = slot.buf_hits.saturating_add(1),
                    #[cfg(any(test, feature = "cadence-hooks"))]
                    SignalSource::Hook => slot.hook_hits = slot.hook_hits.saturating_add(1),
                }
                slot.buf_idx = buf_idx;
                if let ParamValue::Float(val) = value {
                    if val.is_finite() {
                        if !slot.min.is_finite() || val < slot.min {
                            slot.min = val;
                        }
                        if !slot.max.is_finite() || val > slot.max {
                            slot.max = val;
                        }
                    }
                    slot.last = val;
                }
                slot.last_val = value;
                return;
            }
        }
        if self.signal_count < MAX_MOVE_SIGNALS {
            let (buf_hits, hook_hits) = match source {
                SignalSource::Buffer => (1, 0),
                #[cfg(any(test, feature = "cadence-hooks"))]
                SignalSource::Hook => (0, 1),
            };
            let fval = match value {
                ParamValue::Float(v) => v,
                _ => 0.0,
            };
            self.signals[self.signal_count] = MoveSignalEntry {
                hash,
                owner,
                buf_idx,
                ptype,
                active: true,
                hits: 1,
                buf_hits,
                hook_hits,
                min: fval,
                max: fval,
                last: fval,
                last_val: value,
            };
            self.signal_count += 1;
        } else {
            self.signal_overflow = self.signal_overflow.saturating_add(1);
        }
    }

    #[cfg(any(test, feature = "cadence-hooks"))]
    pub fn record_signal(
        &mut self,
        owner: u8,
        buf_idx: u8,
        hash: u32,
        val: f32,
        source: SignalSource,
    ) {
        self.record_param(
            owner,
            buf_idx,
            MV_PARAM_TYPE_FLOAT,
            hash,
            ParamValue::Float(val),
            source,
        );
    }
}

pub fn owner_label(owner: u8) -> &'static str {
    if owner == OWNER_VEH {
        "veh"
    } else {
        "ped"
    }
}

pub fn is_sane_user_ptr(addr: usize) -> bool {
    addr >= MIN_USER_PTR && addr < MAX_USER_PTR
}

pub fn is_sane_buf_header(hdr: MoveBufferHeader) -> bool {
    is_sane_user_ptr(hdr.base)
        && hdr.cap > 0
        && hdr.cap <= MV_BUF_MAX_SANE_CAP
        && hdr.used <= hdr.cap
        && hdr.count <= MV_BUF_MAX_SANE_COUNT
        && hdr.base.checked_add(hdr.cap as usize).is_some()
}

/// Match an `InsertFloatInner` entry pointer against discovered ped/bike buffer ranges.
/// Returns `(owner, buf_idx)` when `addr` falls within `[range.base, range.end)` with room
/// for at least the 0x14-byte float entry payload.
#[cfg(test)]
pub fn match_move_range(addr: usize, ranges: &[MoveRange]) -> Option<(u8, u8)> {
    if addr == 0 {
        return None;
    }
    let end_needed = addr.checked_add(MV_PARAM_MIN_FLOAT_STRIDE)?;
    for r in ranges {
        if r.base != 0 && addr >= r.base && end_needed <= r.end {
            return Some((r.owner, r.buf_idx));
        }
    }
    None
}

/// Walk a downward-packed `mvParameterBuffer` (`[base + cap - used .. base + cap]`).
///
/// Bounds iteration by `(hdr.count as usize).min(MV_PARAM_MAX_STEPS)` and `off + 0x10 <= end`.
/// Skips tombstones (`ptype == 0`) while still advancing `off += stride` (`stride >= 0x10`),
/// and decodes all parameter types (`f32`, `i32`, `u32`, `bool`, `event`, `vec4`, `clip`, `ptr`,
/// plus raw hex fallback for unknown `ptype`).
pub fn walk_mv_param_buffer_with(
    owner: u8,
    buf_idx: u8,
    hdr: MoveBufferHeader,
    mut read: impl FnMut(usize, &mut [u8]) -> bool,
    mut on_param: impl FnMut(u8, u8, u8, u32, ParamValue),
) -> usize {
    if hdr.base == 0 || hdr.cap == 0 || hdr.used == 0 || hdr.used > hdr.cap || hdr.count == 0 {
        return 0;
    }
    let end = hdr.cap as usize;
    let mut off = end - hdr.used as usize;
    let max_steps = (hdr.count as usize).min(MV_PARAM_MAX_STEPS);
    let mut walked = 0usize;
    let mut header = [0u8; MV_PARAM_MIN_HEADER];
    let mut payload = [0u8; 32];

    while walked < max_steps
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

        if ptype != MV_PARAM_TYPE_TOMBSTONE {
            let hash = u32::from_le_bytes([header[0x08], header[0x09], header[0x0A], header[0x0B]]);
            let meta = u16::from_le_bytes([header[0x0C], header[0x0D]]);
            let avail = stride - MV_PARAM_MIN_HEADER;
            let read_len = avail.min(payload.len());
            let mut has_payload = read_len == 0;
            if read_len > 0 {
                payload[..read_len].fill(0);
                if let Some(val_addr) = entry_addr.checked_add(0x10) {
                    has_payload =
                        mem_read_slice_with(val_addr, &mut payload[..read_len], |a, b| read(a, b));
                }
            }

            let value_opt = match ptype {
                MV_PARAM_TYPE_FLOAT if has_payload && avail >= 4 => Some(ParamValue::Float(
                    f32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
                )),
                MV_PARAM_TYPE_I32 if has_payload && avail >= 4 => Some(ParamValue::I32(
                    i32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
                )),
                0x01 | MV_PARAM_TYPE_U32 | 0x08 | 0x0E | 0x10 if has_payload && avail >= 4 => {
                    Some(ParamValue::U32(u32::from_le_bytes([
                        payload[0], payload[1], payload[2], payload[3],
                    ])))
                }
                MV_PARAM_TYPE_BOOL_A | MV_PARAM_TYPE_BOOL_B | MV_PARAM_TYPE_BOOL_D => {
                    Some(ParamValue::Bool(((meta >> 13) & 1) != 0))
                }
                MV_PARAM_TYPE_EVENT => Some(ParamValue::Event),
                0x09 | 0x0B | 0x0C if has_payload && avail >= 16 => Some(ParamValue::Vec4([
                    f32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
                    f32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]),
                    f32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]),
                    f32::from_le_bytes([payload[12], payload[13], payload[14], payload[15]]),
                ])),
                0x09 | 0x0B | 0x0C if has_payload && avail >= 4 => Some(ParamValue::Float(
                    f32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
                )),
                MV_PARAM_TYPE_CLIP if has_payload && avail >= 0x20 => {
                    Some(ParamValue::Clip(u64::from_le_bytes([
                        payload[0x18],
                        payload[0x19],
                        payload[0x1A],
                        payload[0x1B],
                        payload[0x1C],
                        payload[0x1D],
                        payload[0x1E],
                        payload[0x1F],
                    ])))
                }
                0x0F | 0x11 | 0x13..=0x18 | 0x1B..=0x24 if has_payload && avail >= 8 => {
                    Some(ParamValue::Ptr(u64::from_le_bytes([
                        payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                        payload[6], payload[7],
                    ])))
                }
                _ => {
                    let mut raw = [0u8; 8];
                    if has_payload {
                        let copy_n = read_len.min(8);
                        raw[..copy_n].copy_from_slice(&payload[..copy_n]);
                    }
                    Some(ParamValue::Raw(raw))
                }
            };

            if let Some(value) = value_opt {
                on_param(owner, buf_idx, ptype, hash, value);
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
#[cfg(feature = "cadence-hooks")]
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
#[cfg(feature = "cadence-hooks")]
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
#[cfg(feature = "cadence-hooks")]
pub fn encode_abs_jmp_stub(target_fn: usize) -> [u8; 14] {
    let mut stub = [0u8; 14];
    stub[0..6].copy_from_slice(&[0xFF, 0x25, 0x00, 0x00, 0x00, 0x00]);
    stub[6..14].copy_from_slice(&(target_fn as u64).to_le_bytes());
    stub
}

/// Verify that `orig_rel32` at `call_addr` jumps to `expected_target`.
#[cfg(feature = "cadence-hooks")]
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
    let checks: [(&'static str, bool); 20] = [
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
        (
            "bb_try_get_bool",
            check_sig(base, RVA_BB_TRY_GET_BOOL_SIG, &SIG_BB_TRY_GET_BOOL),
        ),
        (
            "bb_set_bool",
            check_sig(base, RVA_BB_SET_BOOL, &SIG_BB_SET_BOOL),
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
        (
            "action_dirty_comp",
            check_sig(base, RVA_ACTION_DIRTY_COMP, &SIG_ACTION_DIRTY_COMP),
        ),
        (
            "runner_mgr_cat",
            check_sig(base, RVA_RUNNER_MGR_CAT_SIG, &SIG_RUNNER_MGR_CAT),
        ),
        (
            "runner_cat_rem",
            check_sig(base, RVA_RUNNER_CAT_REM_SIG, &SIG_RUNNER_CAT_REM),
        ),
        ("move_mgr", check_sig(base, RVA_MOVE_MGR, &SIG_MOVE_MGR)),
        ("get_move_slot", check_sig(base, RVA_GET_MOVE_SLOT, &SIG_GET_MOVE_SLOT)),
        (
            "insert_float_hash_call",
            check_sig(base, RVA_INSERT_FLOAT_HASH_CALL_SIG, &SIG_INSERT_FLOAT_HASH_CALL),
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
    #[cfg(all(windows, not(test), feature = "cadence-hooks"))]
    MOVE_RANGE_COUNT.store(0, Ordering::Release);
    ACTIVE_RATE_BITS.store(0, Ordering::Release);
    STATE_OVERRIDE.store(STATE_OVERRIDE_NONE, Ordering::Release);
    PLAYER_PED_ID.store(0, Ordering::Release);
    PLAYER_VEH_ID.store(0, Ordering::Release);
}

fn get_ped_bb(base: usize, ped_id: u32) -> Option<*mut u8> {
    if base == 0 || ped_id == 0 {
        return None;
    }
    let get_bb: PedBlackboardFn = unsafe { core::mem::transmute(base + RVA_PED_BLACKBOARD) };
    let comp = unsafe { get_bb(ped_id) };
    if comp.is_null() {
        return None;
    }
    let bb_addr = (comp as usize).checked_add(PED_BB_COMP_OFF_BB)?;
    if !is_sane_user_ptr(bb_addr) {
        return None;
    }
    Some(bb_addr as *mut u8)
}

#[cfg(all(windows, not(test)))]
fn write_coast_bool(base: usize, ped_id: u32, active: bool) -> bool {
    let Some(bb) = get_ped_bb(base, ped_id) else {
        return false;
    };
    let val = u8::from(active);
    let set_bool: BbSetBoolFn = unsafe { core::mem::transmute(base + RVA_BB_SET_BOOL) };
    unsafe { set_bool(bb, BB_KEY_COAST_BOOL, &val, BB_SET_BOOL_FLAGS_COAST) };
    true
}

#[cfg(any(not(windows), test))]
fn write_coast_bool(_base: usize, _ped_id: u32, _active: bool) -> bool {
    false
}

fn clear_global_coast_bool() -> bool {
    if !COAST_BOOL_ACTIVE.swap(false, Ordering::AcqRel) {
        return false;
    }
    #[cfg(all(windows, not(test)))]
    {
        let base = COAST_BOOL_BASE.swap(0, Ordering::AcqRel);
        let ped_id = COAST_BOOL_PED_ID.swap(0, Ordering::AcqRel);
        if base != 0 && ped_id != 0 {
            return write_coast_bool(base, ped_id, false);
        }
    }
    false
}

/// Atomically set `*(u8*)(ActionDirtyComp(ped_id) + 0x62) = 1` (matching `xchg byte ptr [rax+0x62], 1`)
/// so ActionTree immediately re-evaluates the coast/pedal transition.
#[cfg(all(windows, not(test)))]
fn pulse_action_dirty(base: usize, ped_id: u32) -> bool {
    if base == 0 || ped_id == 0 {
        return false;
    }
    let get_comp: ActionDirtyCompFn = unsafe { core::mem::transmute(base + RVA_ACTION_DIRTY_COMP) };
    let comp = unsafe { get_comp(ped_id) };
    if comp.is_null() {
        return false;
    }
    let flag_addr = (comp as usize).wrapping_add(ACTION_DIRTY_OFF_FLAG);
    if !is_sane_user_ptr(flag_addr) {
        return false;
    }
    unsafe {
        let flag = &*(flag_addr as *const AtomicU8);
        flag.swap(1, Ordering::AcqRel);
    }
    ACTION_DIRTY_PULSES.fetch_add(1, Ordering::Relaxed);
    true
}

#[cfg(any(not(windows), test))]
fn pulse_action_dirty(_base: usize, _ped_id: u32) -> bool {
    false
}

/// Pure SEH-safe walk locating the player's live `BikePedalRateRunner*` (`vtable == 0x065C_7310`,
/// `entries[0] == 0xFD3C_3275`). Never caches pointers across ticks; validates every intermediate
/// address with `is_sane_user_ptr` and `checked_add` so it cannot fault.
pub fn find_bike_pedal_rate_runner_with(
    base: usize,
    ped_id: u32,
    mut read: impl FnMut(usize, &mut [u8]) -> bool,
) -> Option<usize> {
    if base == 0 || ped_id == 0 {
        return None;
    }
    let mgr_ptr_addr = base.checked_add(RVA_RUNNER_MGR_PTR)?;
    let mgr = read_usize_with(mgr_ptr_addr, &mut read)?;
    if !is_sane_user_ptr(mgr) {
        return None;
    }
    let buckets_addr = mgr.checked_add(RUNNER_MGR_OFF_BUCKETS)?;
    let buckets = read_usize_with(buckets_addr, &mut read)?;
    if !is_sane_user_ptr(buckets) {
        return None;
    }
    let cat_id_addr = base.checked_add(RVA_RUNNER_CAT_ID)?;
    let cat_id = read_u32_with(cat_id_addr, &mut read)?;

    let bucket_idx = (ped_id & RUNNER_BUCKET_MASK) as usize;
    let bucket = buckets.checked_add(bucket_idx.checked_mul(RUNNER_BUCKET_STRIDE)?)?;
    if !is_sane_user_ptr(bucket) {
        return None;
    }
    let cat_count = read_u32_with(bucket.checked_add(0x04)?, &mut read)?.min(RUNNER_MAX_WALK);
    if cat_count == 0 {
        return None;
    }
    let cat_entries = read_usize_with(bucket.checked_add(0x08)?, &mut read)?;
    if !is_sane_user_ptr(cat_entries) {
        return None;
    }
    let expected_vtable = base.checked_add(RVA_BIKE_PEDAL_RATE_VTABLE)?;

    for i in 0..cat_count as usize {
        let Some(entry) = cat_entries.checked_add(i.checked_mul(RUNNER_CAT_ENTRY_STRIDE)?) else {
            break;
        };
        if !is_sane_user_ptr(entry) {
            continue;
        }
        let Some(entry_cat) = entry
            .checked_add(RUNNER_CAT_OFF_ID)
            .and_then(|a| read_u32_with(a, &mut read))
        else {
            continue;
        };
        if entry_cat != cat_id {
            continue;
        }
        let Some(cont_count) = entry
            .checked_add(0x04)
            .and_then(|a| read_u32_with(a, &mut read))
        else {
            continue;
        };
        let cont_count = cont_count.min(RUNNER_MAX_WALK) as usize;
        if cont_count == 0 {
            continue;
        }
        let Some(containers) = entry
            .checked_add(0x08)
            .and_then(|a| read_usize_with(a, &mut read))
        else {
            continue;
        };
        if !is_sane_user_ptr(containers) {
            continue;
        }

        for j in 0..cont_count {
            let Some(cont_slot) = containers.checked_add(j.checked_mul(8)?) else {
                break;
            };
            let Some(container) = read_usize_with(cont_slot, &mut read) else {
                continue;
            };
            if !is_sane_user_ptr(container) {
                continue;
            }
            let Some(run_count) = container
                .checked_add(RUNNER_CONT_OFF_COUNT)
                .and_then(|a| read_u32_with(a, &mut read))
            else {
                continue;
            };
            let run_count = run_count.min(RUNNER_MAX_WALK) as usize;
            if run_count == 0 {
                continue;
            }
            let Some(runners) = container
                .checked_add(RUNNER_CONT_OFF_ARRAY)
                .and_then(|a| read_usize_with(a, &mut read))
            else {
                continue;
            };
            if !is_sane_user_ptr(runners) {
                continue;
            }

            for k in 0..run_count {
                let Some(run_slot) = runners.checked_add(k.checked_mul(8)?) else {
                    break;
                };
                let Some(runner) = read_usize_with(run_slot, &mut read) else {
                    continue;
                };
                if !is_sane_user_ptr(runner) {
                    continue;
                }
                if read_usize_with(runner, &mut read) != Some(expected_vtable) {
                    continue;
                }
                let Some(entries) = runner
                    .checked_add(RUNNER_OFF_ENTRIES)
                    .and_then(|a| read_usize_with(a, &mut read))
                else {
                    continue;
                };
                if !is_sane_user_ptr(entries) {
                    continue;
                }
                if read_u32_with(entries, &mut read) == Some(BB_KEY_BIKE_PEDAL_RATE) {
                    return Some(runner);
                }
            }
        }
    }
    None
}

#[cfg(all(windows, not(test)))]
fn find_bike_pedal_rate_runner(base: usize, ped_id: u32) -> Option<usize> {
    find_bike_pedal_rate_runner_with(base, ped_id, mem_read_slice)
}

#[cfg(all(windows, not(test)))]
fn set_runner_count_live(base: usize, ped_id: u32, expected: Option<u32>, value: u32) -> bool {
    let Some(runner) = find_bike_pedal_rate_runner(base, ped_id) else {
        return false;
    };
    let Some(count_addr) = runner.checked_add(RUNNER_OFF_COUNT) else {
        return false;
    };
    if !is_sane_user_ptr(count_addr) || (count_addr & 3) != 0 {
        return false;
    }
    let Some(cur) = mem_read_u32(count_addr) else {
        return false;
    };
    if let Some(want) = expected {
        if cur != want {
            return false;
        }
    }
    if cur != value {
        unsafe {
            let count = &*(count_addr as *const AtomicU32);
            count.store(value, Ordering::Release);
        }
    }
    true
}

#[cfg(any(not(windows), test))]
fn set_runner_count_live(_base: usize, _ped_id: u32, _expected: Option<u32>, _value: u32) -> bool {
    false
}

#[cfg(all(windows, not(test)))]
fn read_runner_count(base: usize, ped_id: u32) -> Option<u32> {
    let runner = find_bike_pedal_rate_runner(base, ped_id)?;
    let count_addr = runner.checked_add(RUNNER_OFF_COUNT)?;
    if !is_sane_user_ptr(count_addr) {
        return None;
    }
    mem_read_u32(count_addr)
}

#[cfg(any(not(windows), test))]
fn read_runner_count(_base: usize, _ped_id: u32) -> Option<u32> {
    None
}

fn read_ped_bb_latched(base: usize, ped_id: u32) -> Option<i32> {
    let bb = get_ped_bb(base, ped_id)?;
    let try_i: BbTryGetIntFn = unsafe { core::mem::transmute(base + RVA_BB_TRY_GET_INT) };
    let mut latched_val = 0i32;
    (unsafe { try_i(bb, BB_KEY_PEDAL_STATE_LATCHED as u64, &mut latched_val) } != 0)
        .then_some(latched_val)
}

fn restore_global_runner_count() -> bool {
    if !RUNNER_MUTED.swap(false, Ordering::AcqRel) {
        return false;
    }
    #[cfg(all(windows, not(test)))]
    {
        let base = RUNNER_MUTED_BASE.swap(0, Ordering::AcqRel);
        let ped_id = RUNNER_MUTED_PED_ID.swap(0, Ordering::AcqRel);
        if base != 0 && ped_id != 0 {
            return set_runner_count_live(base, ped_id, Some(0), 1);
        }
    }
    false
}

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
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

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
unsafe extern "C" fn detour_bike_state_set(ped: *mut u8, veh_id: u32, state: i32) {
    let base = HOOK_GAME_BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    let player_veh_id = PLAYER_VEH_ID.load(Ordering::Acquire);
    let override_state = STATE_OVERRIDE.load(Ordering::Acquire);
    let intercepted =
        player_veh_id != 0 && veh_id == player_veh_id && override_state != STATE_OVERRIDE_NONE;
    let effective_state = if intercepted {
        STATE_HIT_COUNT.fetch_add(1, Ordering::Relaxed);
        LAST_ORIG_STATE.store(state, Ordering::Relaxed);
        LAST_APPLIED_STATE.store(override_state, Ordering::Relaxed);
        override_state
    } else {
        state
    };
    let orig: BikeStateSetFn = core::mem::transmute(base + RVA_BIKE_STATE_SET);
    orig(ped, veh_id, effective_state);
    if intercepted {
        let ped_id = PLAYER_PED_ID.load(Ordering::Acquire);
        pulse_action_dirty(base, ped_id);
    }
}

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
fn match_atomic_move_range(addr: usize) -> Option<(u8, u8)> {
    if addr == 0 {
        return None;
    }
    let end_needed = addr.checked_add(MV_PARAM_MIN_FLOAT_STRIDE)?;
    let count = MOVE_RANGE_COUNT.load(Ordering::Acquire).min(MAX_MOVE_RANGES);
    for i in 0..count {
        let base = MOVE_RANGE_BASE[i].load(Ordering::Relaxed);
        let end = MOVE_RANGE_END[i].load(Ordering::Relaxed);
        if base != 0 && addr >= base && end_needed <= end {
            let meta = MOVE_RANGE_META[i].load(Ordering::Relaxed);
            return Some((meta & 0x0F, meta >> 4));
        }
    }
    None
}

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
unsafe extern "C" fn detour_insert_float(entry: *mut u8) -> u64 {
    let base = HOOK_GAME_BASE.load(Ordering::Acquire);
    if base == 0 {
        return 0;
    }
    let orig: InsertFloatInnerFn = core::mem::transmute(base + RVA_INSERT_FLOAT_INNER);
    if !MOVE_DUMP_ACTIVE.load(Ordering::Relaxed) {
        return orig(entry);
    }

    INSERT_FLOAT_TOTAL_HITS.fetch_add(1, Ordering::Relaxed);
    let entry_addr = entry as usize;
    if let Some((owner, buf_idx)) = match_atomic_move_range(entry_addr) {
        INSERT_FLOAT_MATCH_HITS.fetch_add(1, Ordering::Relaxed);
        // Read hash and value BEFORE calling orig(entry), then return orig(entry) untouched.
        if let (Some(hash), Some(val)) = (
            mem_read_u32(entry_addr + 0x08),
            mem_read_f32(entry_addr + 0x10),
        ) {
            if MOVE_DUMP_BUSY
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                if MOVE_DUMP_ACTIVE.load(Ordering::Acquire) {
                    let buf = &mut *MOVE_DUMP_BUFFER.0.get();
                    buf.record_signal(owner, buf_idx, hash, val, SignalSource::Hook);
                }
                MOVE_DUMP_BUSY.store(false, Ordering::Release);
            }
        }
    }
    orig(entry)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnimDirectorMoveSlot {
    pub k: u8,
    pub phase: i8,
    pub comp_idx: u8,
    pub comp_ptr: usize,
    pub player_ptr: usize,
}

fn read_u8_with(addr: usize, read: &mut impl FnMut(usize, &mut [u8]) -> bool) -> Option<u8> {
    let mut b = [0u8; 1];
    mem_read_slice_with(addr, &mut b, |a, o| read(a, o)).then_some(b[0])
}

fn read_u32_with(addr: usize, read: &mut impl FnMut(usize, &mut [u8]) -> bool) -> Option<u32> {
    let mut b = [0u8; 4];
    mem_read_slice_with(addr, &mut b, |a, o| read(a, o)).then(|| u32::from_le_bytes(b))
}

fn read_usize_with(addr: usize, read: &mut impl FnMut(usize, &mut [u8]) -> bool) -> Option<usize> {
    let mut b = [0u8; 8];
    mem_read_slice_with(addr, &mut b, |a, o| read(a, o)).then(|| u64::from_le_bytes(b) as usize)
}

/// Safely traverse `fwAnimDirector`'s `22 × 6` index map (`mgr + 0x18`), component array
/// (`mgr + 0xA0`), and component count (`mgr + 0x190`) using only bounded reads.
///
/// Replaces direct invocation of `0x05306060` (which indexes `mgr + 0xA0 + 0x1E * 8` =
/// `mgr + 0x190` on empty `0x1E` slots, reading `m_ComponentCount` as a pointer).
pub fn read_anim_director_move_slots_with(
    base: usize,
    mgr: usize,
    mut read: impl FnMut(usize, &mut [u8]) -> bool,
) -> Vec<AnimDirectorMoveSlot> {
    let mut out = Vec::new();
    if base == 0 || !is_sane_user_ptr(mgr) {
        return out;
    }
    let Some(move_type_addr) = base.checked_add(RVA_MOVE_COMP_TYPE) else {
        return out;
    };
    let Some(move_type_u8) = read_u8_with(move_type_addr, &mut read) else {
        return out;
    };
    let move_type = move_type_u8 as usize;
    if move_type >= ANIM_DIR_MAX_COMP_TYPES {
        return out;
    }
    let Some(count_addr) = mgr.checked_add(ANIM_DIR_OFF_COMP_COUNT) else {
        return out;
    };
    let Some(comp_count_u32) = read_u32_with(count_addr, &mut read) else {
        return out;
    };
    let comp_count = comp_count_u32 as usize;
    if comp_count > ANIM_DIR_EMPTY_SLOT {
        return out;
    }

    for k in 0..MAX_MOVE_SLOTS_PER_OWNER {
        let slot_off = ANIM_DIR_OFF_SLOT_MAP + move_type * MAX_MOVE_SLOTS_PER_OWNER + k;
        let Some(idx_addr) = mgr.checked_add(slot_off) else {
            continue;
        };
        let Some(idx_u8) = read_u8_with(idx_addr, &mut read) else {
            continue;
        };
        let idx = idx_u8 as usize;
        if idx >= ANIM_DIR_EMPTY_SLOT || idx >= comp_count {
            continue;
        }
        let Some(comp_slot_addr) = mgr.checked_add(ANIM_DIR_OFF_COMPONENTS + idx * 8) else {
            continue;
        };
        let Some(comp_ptr) = read_usize_with(comp_slot_addr, &mut read) else {
            continue;
        };
        if !is_sane_user_ptr(comp_ptr) {
            continue;
        }
        let Some(comp_type_addr) = comp_ptr.checked_add(ANIM_COMP_OFF_TYPE) else {
            continue;
        };
        if read_u8_with(comp_type_addr, &mut read) != Some(move_type_u8) {
            continue;
        }
        let Some(player_field_addr) = comp_ptr.checked_add(ANIM_COMP_OFF_PLAYER) else {
            continue;
        };
        let Some(player_ptr) = read_usize_with(player_field_addr, &mut read) else {
            continue;
        };
        if !is_sane_user_ptr(player_ptr) {
            continue;
        }
        out.push(AnimDirectorMoveSlot {
            k: k as u8,
            phase: k as i8 - 1,
            comp_idx: idx_u8,
            comp_ptr,
            player_ptr,
        });
    }
    out
}

/// Safely walk child sub-network `fwMoveNetworkPlayer*`s via `root + 0x218` (`first_child`)
/// and `child + 0x210` (`next_sibling`). Caps at `max_children` and rejects cycles/duplicates.
pub fn walk_child_players_with(
    root_player: usize,
    max_children: usize,
    mut read: impl FnMut(usize, &mut [u8]) -> bool,
) -> Vec<usize> {
    let mut children = Vec::new();
    if max_children == 0 || !is_sane_user_ptr(root_player) {
        return children;
    }
    let Some(first_addr) = root_player.checked_add(PLAYER_OFF_FIRST_CHILD) else {
        return children;
    };
    let Some(mut cur) = read_usize_with(first_addr, &mut read) else {
        return children;
    };
    while cur != 0 && children.len() < max_children {
        if !is_sane_user_ptr(cur) || cur == root_player || children.contains(&cur) {
            break;
        }
        children.push(cur);
        let Some(next_addr) = cur.checked_add(PLAYER_OFF_NEXT_SIBLING) else {
            break;
        };
        let Some(next) = read_usize_with(next_addr, &mut read) else {
            break;
        };
        cur = next;
    }
    children
}

#[cfg(all(windows, not(test)))]
fn read_player_buf_headers(player_addr: usize) -> [MoveBufferHeader; PLAYER_PARAM_BUF_COUNT] {
    let mut headers = [MoveBufferHeader::default(); PLAYER_PARAM_BUF_COUNT];
    for (buf_idx, &buf_off) in PLAYER_PARAM_BUF_OFFS.iter().enumerate() {
        let Some(param_buf_addr) = player_addr.checked_add(buf_off) else {
            continue;
        };
        let Some(counts_addr) = param_buf_addr.checked_add(MV_BUF_OFF_COUNT) else {
            continue;
        };
        let mut counts = [0u8; 6];
        if !mem_read_slice(counts_addr, &mut counts) {
            continue;
        }
        let Some(base_addr) = param_buf_addr.checked_add(MV_BUF_OFF_BASE) else {
            continue;
        };
        let type_mask = param_buf_addr
            .checked_add(MV_BUF_OFF_TYPE_MASK)
            .and_then(mem_read_usize)
            .unwrap_or(0) as u64;
        let used_off = MV_BUF_OFF_USED - MV_BUF_OFF_COUNT;
        let cap_off = MV_BUF_OFF_CAP - MV_BUF_OFF_COUNT;
        headers[buf_idx] = MoveBufferHeader {
            base: mem_read_usize(base_addr).unwrap_or(0),
            type_mask,
            count: u16::from_le_bytes([counts[0], counts[1]]),
            used: u16::from_le_bytes([counts[used_off], counts[used_off + 1]]),
            cap: u16::from_le_bytes([counts[cap_off], counts[cap_off + 1]]),
        };
    }
    headers
}

#[cfg(all(windows, not(test)))]
fn push_player_slot_and_ranges(
    owner: u8,
    slot_k: u8,
    phase: i8,
    is_child: bool,
    raw_ptr: usize,
    player_ptr: usize,
    slots: &mut [MoveSlotInfo; MAX_MOVE_SLOTS_TOTAL],
    slot_count: &mut usize,
    ranges: &mut [MoveRange; MAX_MOVE_RANGES],
    range_count: &mut usize,
) -> bool {
    if slots[..*slot_count]
        .iter()
        .any(|existing| existing.owner == owner && existing.player == player_ptr)
    {
        return false;
    }
    let buf_headers = read_player_buf_headers(player_ptr);
    if *slot_count < MAX_MOVE_SLOTS_TOTAL {
        slots[*slot_count] = MoveSlotInfo {
            owner,
            slot: slot_k,
            phase,
            is_child,
            raw_ptr,
            player: player_ptr,
            buf_headers,
        };
        *slot_count += 1;
    }
    for (buf_idx, hdr) in buf_headers.iter().copied().enumerate() {
        if is_sane_buf_header(hdr) {
            if let Some(end) = hdr.base.checked_add(hdr.cap as usize) {
                if *range_count < MAX_MOVE_RANGES {
                    ranges[*range_count] = MoveRange {
                        base: hdr.base,
                        end,
                        owner,
                        buf_idx: buf_idx as u8,
                    };
                    *range_count += 1;
                }
            }
        }
    }
    true
}

#[cfg(all(windows, not(test)))]
fn discover_owner_slots(
    base: usize,
    owner: u8,
    entity_id: u32,
    slots: &mut [MoveSlotInfo; MAX_MOVE_SLOTS_TOTAL],
    slot_count: &mut usize,
    ranges: &mut [MoveRange; MAX_MOVE_RANGES],
    range_count: &mut usize,
) -> usize {
    if entity_id == 0 {
        return 0;
    }
    let get_mgr: MoveMgrFn = unsafe { core::mem::transmute(base + RVA_MOVE_MGR) };
    let mgr = unsafe { get_mgr(entity_id) };
    if mgr.is_null() {
        return 0;
    }
    let mgr_addr = mgr as usize;
    for sl in read_anim_director_move_slots_with(base, mgr_addr, mem_read_slice) {
        if !push_player_slot_and_ranges(
            owner,
            sl.k,
            sl.phase,
            false,
            sl.comp_ptr,
            sl.player_ptr,
            slots,
            slot_count,
            ranges,
            range_count,
        ) {
            continue;
        }
        for child_ptr in
            walk_child_players_with(sl.player_ptr, MAX_MOVE_CHILDREN_PER_SLOT, mem_read_slice)
        {
            let _ = push_player_slot_and_ranges(
                owner,
                sl.k,
                sl.phase,
                true,
                sl.player_ptr,
                child_ptr,
                slots,
                slot_count,
                ranges,
                range_count,
            );
        }
    }
    mgr_addr
}

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
fn publish_atomic_ranges(ranges: &[MoveRange], count: usize) {
    let n = count.min(MAX_MOVE_RANGES);
    MOVE_RANGE_COUNT.store(0, Ordering::Release);
    for i in 0..n {
        let r = ranges[i];
        MOVE_RANGE_BASE[i].store(r.base, Ordering::Relaxed);
        MOVE_RANGE_END[i].store(r.end, Ordering::Relaxed);
        MOVE_RANGE_META[i].store((r.owner & 0x0F) | (r.buf_idx << 4), Ordering::Relaxed);
    }
    MOVE_RANGE_COUNT.store(n, Ordering::Release);
}

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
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
        // Verify all 3 call sites can reach their trampoline slots with a signed 32-bit rel32.
        let targets = [
            (RVA_SIGNAL_RUNNER_FLUSH_CALL, addr),
            (RVA_BIKE_STATE_CALL, addr + TRAMPOLINE_SLOT_STRIDE),
            (RVA_INSERT_FLOAT_CALL, addr + TRAMPOLINE_SLOT_STRIDE * 2),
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

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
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

#[cfg(all(windows, not(test), feature = "cadence-hooks"))]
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

#[cfg(feature = "cadence-hooks")]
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
        let if_stub = trampoline + TRAMPOLINE_SLOT_STRIDE * 2;

        let flush_bytes = encode_abs_jmp_stub(detour_signal_flush as *const () as usize);
        let state_bytes = encode_abs_jmp_stub(detour_bike_state_set as *const () as usize);
        let if_bytes = encode_abs_jmp_stub(detour_insert_float as *const () as usize);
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
            core::ptr::copy_nonoverlapping(if_bytes.as_ptr(), if_stub as *mut u8, if_bytes.len());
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
                "insert_float",
                base + RVA_INSERT_FLOAT_CALL,
                base + RVA_INSERT_FLOAT_INNER,
                if_stub,
            ),
        ) {
            (Ok(s0), Ok(s1), Ok(s2)) => [s0, s1, s2],
            (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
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
            "GTBikeVI [CADENCE]: 3 hooks installed (base=0x{base:X}, tramp=0x{trampoline:X}, flush=0x{:X}, state=0x{:X}, insert_float=0x{:X})",
            sites[0].call_addr, sites[1].call_addr, sites[2].call_addr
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
    let cleared = clear_global_coast_bool();
    let restored_runner = restore_global_runner_count();
    #[cfg(not(test))]
    {
        if cleared {
            vicehook::log("GTBikeVI [CADENCE]: cleared coast bool on unload");
        }
        if restored_runner {
            vicehook::log("GTBikeVI [CADENCE]: restored BikePedalRateRunner->count = 1 on unload");
        }
    }
    #[cfg(test)]
    let _ = (cleared, restored_runner);
    #[cfg(all(windows, not(test), feature = "cadence-hooks"))]
    {
        let installed = match HOOK_STATE.lock() {
            Ok(mut guard) => guard.take(),
            Err(_) => None,
        };
        let Some(hooks) = installed else {
            return;
        };
        let mut results = [false; 3];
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
            vicehook::log("GTBikeVI [CADENCE]: all 3 hooks restored and trampoline freed on unload");
        } else {
            vicehook::log(&format!(
                "GTBikeVI [CADENCE]: WARNING partial hook restore (flush={}, state={}, insert_float={}); keeping trampoline mapped",
                results[0], results[1], results[2]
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
    bb_latched: Option<i32>,
    bb_coast_bool: Option<u8>,
    runner_count: Option<u32>,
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
    dirty_pulses: u64,
    insert_match_hits: u64,
    insert_total_hits: u64,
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

#[cfg(feature = "cadence-hooks")]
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
        dirty_pulses: ACTION_DIRTY_PULSES.load(Ordering::Relaxed),
        insert_match_hits: INSERT_FLOAT_MATCH_HITS.load(Ordering::Relaxed),
        insert_total_hits: INSERT_FLOAT_TOTAL_HITS.load(Ordering::Relaxed),
        ..CadenceSample::default()
    };

    if let Some(bb) = get_ped_bb(base, ped_id) {
        let try_f: BbTryGetFloatFn = unsafe { core::mem::transmute(base + RVA_BB_TRY_GET_FLOAT) };
        let try_i: BbTryGetIntFn = unsafe { core::mem::transmute(base + RVA_BB_TRY_GET_INT) };
        let try_b: BbTryGetBoolFn = unsafe { core::mem::transmute(base + RVA_BB_TRY_GET_BOOL) };
        let mut rate_val = 0.0f32;
        if unsafe { try_f(bb, BB_KEY_BIKE_PEDAL_RATE as u64, &mut rate_val) } != 0 {
            s.bb_rate = Some(rate_val);
        }
        let mut state_val = 0i32;
        if unsafe { try_i(bb, BB_KEY_BIKE_PEDAL_STATE as u64, &mut state_val) } != 0 {
            s.bb_state = Some(state_val);
        }
        let mut latched_val = 0i32;
        if unsafe { try_i(bb, BB_KEY_PEDAL_STATE_LATCHED as u64, &mut latched_val) } != 0 {
            s.bb_latched = Some(latched_val);
        }
        let mut coast_val = 0u8;
        if unsafe { try_b(bb, BB_KEY_COAST_BOOL, &mut coast_val) } != 0 {
            s.bb_coast_bool = Some(u8::from(coast_val != 0));
        }
    }
    if ped_id != 0 {
        s.runner_count = read_runner_count(base, ped_id);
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

fn fmt_opt_u32(v: Option<u32>) -> String {
    match v {
        Some(x) => format!("{x}"),
        None => "-".to_string(),
    }
}

fn format_param_value(val: ParamValue) -> String {
    match val {
        ParamValue::Float(v) => format!("{v:.4}"),
        ParamValue::I32(v) => format!("{v}"),
        ParamValue::U32(v) => format!("0x{v:X}"),
        ParamValue::Bool(b) => (if b { "1" } else { "0" }).to_string(),
        ParamValue::Event => "event".to_string(),
        ParamValue::Vec4([x, y, z, w]) => format!("({x:.3},{y:.3},{z:.3},{w:.3})"),
        ParamValue::Clip(c) => format!("clip=0x{c:X}"),
        ParamValue::Ptr(p) => format!("ptr=0x{p:X}"),
        ParamValue::Raw(bytes) => {
            use core::fmt::Write;
            let mut s = String::from("raw=");
            for b in bytes {
                let _ = write!(s, "{b:02X}");
            }
            s
        }
    }
}

fn format_overlay_line(mode: CadenceProbeMode, s: &CadenceSample) -> String {
    let base = format!(
        "CAD [{}] bb_r={} bb_s={} l={} cb={} rm={} cs={} eff={} f={}/{} vt={} rpm={:.0}",
        mode.label(),
        fmt_opt_f32(s.bb_rate),
        fmt_opt_i32(s.bb_state),
        fmt_opt_i32(s.bb_latched),
        fmt_opt_u8(s.bb_coast_bool),
        fmt_opt_u32(s.runner_count),
        fmt_opt_i32(s.ctrl_state),
        fmt_opt_f32(s.effort),
        fmt_opt_u8(s.f0),
        fmt_opt_u8(s.f1),
        fmt_opt_u8(s.veh_type),
        s.rpm,
    );
    if mode.needs_hooks() {
        format!(
            "{base} fh={} cm={} sh={} dp={} if={}/{}",
            s.flush_hits,
            s.flush_ctx_match as u8,
            s.state_hits,
            s.dirty_pulses,
            s.insert_match_hits,
            s.insert_total_hits
        )
    } else {
        base
    }
}

fn format_log_line(mode: CadenceProbeMode, s: &CadenceSample) -> String {
    let is_bike = u8::from(s.veh_type == Some(VEHICLE_TYPE_BICYCLE));
    format!(
        "GTBikeVI [CADENCE] mode={} ped=0x{:X} veh=0x{:X} vt={}(bike={is_bike}) bb_rate={} bb_state={} latch={} cb={} rm={} ctrl_state={} effort={} f0/f1={}/{} rpm={:.1} fh={} ctx=0x{:X} cm={} sh={} st={}->{} dp={} if={}/{}",
        mode.label(),
        s.ped_id,
        s.veh_id,
        fmt_opt_u8(s.veh_type),
        fmt_opt_f32(s.bb_rate),
        fmt_opt_i32(s.bb_state),
        fmt_opt_i32(s.bb_latched),
        fmt_opt_u8(s.bb_coast_bool),
        fmt_opt_u32(s.runner_count),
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
        s.dirty_pulses,
        s.insert_match_hits,
        s.insert_total_hits,
    )
}

fn format_move_dump_lines(buf: &MoveDumpBuffer) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!(
        "GTBikeVI [MOVE-DUMP] summary hits={} ped=0x{:X} veh=0x{:X} ped_mgr=0x{:X} veh_mgr=0x{:X} slots={} ranges={} if_match={} if_total={} signals={} overflow={}",
        buf.capture_hits,
        buf.ped_id,
        buf.veh_id,
        buf.ped_mgr_addr,
        buf.veh_mgr_addr,
        buf.slot_count,
        buf.range_count,
        buf.hook_match_hits,
        buf.hook_total_hits,
        buf.signal_count,
        buf.signal_overflow,
    ));

    for (i, sl) in buf.slots[..buf.slot_count].iter().enumerate() {
        use core::fmt::Write;
        let mut bufs_str = String::new();
        for (j, hdr) in sl.buf_headers.iter().enumerate() {
            if j > 0 {
                bufs_str.push(',');
            }
            let _ = write!(
                bufs_str,
                "(b=0x{:X},tm=0x{:x},c={},u={},cap={})",
                hdr.base, hdr.type_mask, hdr.count, hdr.used, hdr.cap
            );
        }
        let kind = if sl.is_child { "child" } else { "root" };
        lines.push(format!(
            "GTBikeVI [MOVE-DUMP] slot[{i}] owner={} kind={} idx={} phase={} raw=0x{:X} player=0x{:X} bufs=[{bufs_str}]",
            owner_label(sl.owner),
            kind,
            sl.slot,
            sl.phase,
            sl.raw_ptr,
            sl.player,
        ));
    }

    let mut sigs: Vec<MoveSignalEntry> = buf.signals[..buf.signal_count]
        .iter()
        .copied()
        .filter(|s| s.active)
        .collect();
    sigs.sort_by(|a, b| {
        b.hits
            .cmp(&a.hits)
            .then_with(|| (a.owner, a.ptype, a.hash).cmp(&(b.owner, b.ptype, b.hash)))
    });
    for (i, s) in sigs.iter().enumerate() {
        if s.ptype == MV_PARAM_TYPE_FLOAT {
            lines.push(format!(
                "GTBikeVI [MOVE-DUMP] sig[{i}] hash=0x{:08X} ptype=0x{:02X} owner={} buf={} hits={} (b={},h={}) min={:.4} max={:.4} last={:.4}",
                s.hash,
                s.ptype,
                owner_label(s.owner),
                s.buf_idx,
                s.hits,
                s.buf_hits,
                s.hook_hits,
                s.min,
                s.max,
                s.last,
            ));
        } else {
            lines.push(format!(
                "GTBikeVI [MOVE-DUMP] sig[{i}] hash=0x{:08X} ptype=0x{:02X} owner={} buf={} hits={} (b={},h={}) val={}",
                s.hash,
                s.ptype,
                owner_label(s.owner),
                s.buf_idx,
                s.hits,
                s.buf_hits,
                s.hook_hits,
                format_param_value(s.last_val),
            ));
        }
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
    coast_bool_active: bool,
    last_coast_ped_id: u32,
    runner_muted: bool,
    last_runner_ped_id: u32,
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
            coast_bool_active: false,
            last_coast_ped_id: 0,
            runner_muted: false,
            last_runner_ped_id: 0,
        }
    }

    fn restore_runner_count(&mut self, base: usize) {
        if self.runner_muted {
            if base != 0 && self.last_runner_ped_id != 0 {
                let _ = set_runner_count_live(base, self.last_runner_ped_id, Some(0), 1);
            }
            self.runner_muted = false;
            self.last_runner_ped_id = 0;
        }
        RUNNER_MUTED.store(false, Ordering::Release);
        #[cfg(all(windows, not(test)))]
        {
            RUNNER_MUTED_BASE.store(0, Ordering::Release);
            RUNNER_MUTED_PED_ID.store(0, Ordering::Release);
        }
    }

    fn mute_runner_count(&mut self, base: usize, ped_id: u32) {
        if self.runner_muted && self.last_runner_ped_id != 0 && self.last_runner_ped_id != ped_id {
            let _ = set_runner_count_live(base, self.last_runner_ped_id, Some(0), 1);
            self.runner_muted = false;
            self.last_runner_ped_id = 0;
        }
        if set_runner_count_live(base, ped_id, None, 0) {
            self.runner_muted = true;
            self.last_runner_ped_id = ped_id;
            #[cfg(all(windows, not(test)))]
            {
                RUNNER_MUTED_BASE.store(base, Ordering::Release);
                RUNNER_MUTED_PED_ID.store(ped_id, Ordering::Release);
            }
            RUNNER_MUTED.store(true, Ordering::Release);
        }
    }

    fn clear_coast_bool(&mut self, base: usize) {
        if self.coast_bool_active {
            if base != 0 && self.last_coast_ped_id != 0 {
                let _ = write_coast_bool(base, self.last_coast_ped_id, false);
            }
            self.coast_bool_active = false;
            self.last_coast_ped_id = 0;
        }
        COAST_BOOL_ACTIVE.store(false, Ordering::Release);
        #[cfg(all(windows, not(test)))]
        {
            COAST_BOOL_BASE.store(0, Ordering::Release);
            COAST_BOOL_PED_ID.store(0, Ordering::Release);
        }
    }

    fn set_coast_bool(&mut self, base: usize, ped_id: u32, active: bool) {
        if !active {
            self.clear_coast_bool(base);
            return;
        }
        if self.coast_bool_active && self.last_coast_ped_id != 0 && self.last_coast_ped_id != ped_id
        {
            let _ = write_coast_bool(base, self.last_coast_ped_id, false);
        }
        if write_coast_bool(base, ped_id, true) {
            self.coast_bool_active = true;
            self.last_coast_ped_id = ped_id;
            #[cfg(all(windows, not(test)))]
            {
                COAST_BOOL_BASE.store(base, Ordering::Release);
                COAST_BOOL_PED_ID.store(ped_id, Ordering::Release);
            }
            COAST_BOOL_ACTIVE.store(true, Ordering::Release);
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
                "GTBikeVI [CADENCE]: all 20 GTA VI 1.0.2.1 signatures verified (base=0x{b:X})"
            )),
            Err(name) => vicehook::log(&format!(
                "GTBikeVI [CADENCE]: signature check FAILED at '{name}' (base=0x{base:X})"
            )),
        }
        self.sig_check = Some(res);
        res
    }

    pub fn cycle_mode(&mut self) {
        let verified_base = match self.sig_check {
            Some(Ok(b)) => b,
            _ => 0,
        };
        self.clear_coast_bool(verified_base);
        self.restore_runner_count(verified_base);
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

        #[cfg(feature = "cadence-hooks")]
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
        #[cfg(not(feature = "cadence-hooks"))]
        if let Err(name) = self.ensure_sigs() {
            self.hook_error = Some(name);
            let msg = format!("GTBikeVI: Cadence probe SIG MISMATCH ({name})");
            vicehook::log(&msg);
            vicehook::notify(&msg);
            self.last_overlay_line = format!("CAD [{}] SIG MISMATCH: {name}", self.mode.label());
            return;
        }

        #[cfg(feature = "cadence-hooks")]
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

    fn tick_dump_move(&mut self, base: usize, now: Instant, refs: EntityRefs, on_bike: bool) {
        #[cfg(all(windows, not(test)))]
        {
            let run_discovery_and_walk = |ped_id: u32, veh_id: u32, buf: &mut MoveDumpBuffer| {
                let mut slots = [MoveSlotInfo::default(); MAX_MOVE_SLOTS_TOTAL];
                let mut slot_count = 0usize;
                let mut ranges = [MoveRange::default(); MAX_MOVE_RANGES];
                let mut range_count = 0usize;

                let ped_mgr = discover_owner_slots(
                    base,
                    OWNER_PED,
                    ped_id,
                    &mut slots,
                    &mut slot_count,
                    &mut ranges,
                    &mut range_count,
                );
                let veh_mgr = discover_owner_slots(
                    base,
                    OWNER_VEH,
                    veh_id,
                    &mut slots,
                    &mut slot_count,
                    &mut ranges,
                    &mut range_count,
                );

                #[cfg(feature = "cadence-hooks")]
                let ranges_changed = buf.range_count != range_count
                    || buf.ranges[..range_count] != ranges[..range_count];
                buf.ped_id = ped_id;
                buf.veh_id = veh_id;
                buf.ped_mgr_addr = ped_mgr;
                buf.veh_mgr_addr = veh_mgr;
                buf.slot_count = slot_count;
                buf.slots = slots;
                buf.range_count = range_count;
                buf.ranges = ranges;
                #[cfg(feature = "cadence-hooks")]
                if ranges_changed {
                    publish_atomic_ranges(&buf.ranges, buf.range_count);
                }

                for sl in &slots[..slot_count] {
                    if sl.player == 0 {
                        continue;
                    }
                    for (buf_idx, &hdr) in sl.buf_headers.iter().enumerate() {
                        if !is_sane_buf_header(hdr) {
                            continue;
                        }
                        walk_mv_param_buffer_with(
                            sl.owner,
                            buf_idx as u8,
                            hdr,
                            mem_read_slice,
                            |owner, idx, ptype, hash, val| {
                                buf.record_param(
                                    owner,
                                    idx,
                                    ptype,
                                    hash,
                                    val,
                                    SignalSource::Buffer,
                                );
                            },
                        );
                    }
                }
                buf.capture_hits = buf.capture_hits.saturating_add(1);
                (slot_count, range_count)
            };

            match self.dump_state {
                DumpState::Idle => {
                    if !on_bike || refs.ped_id == 0 {
                        self.last_overlay_line = "CAD [DUMP MOVE] MOUNT BIKE".to_string();
                        return;
                    }
                    MOVE_DUMP_ACTIVE.store(false, Ordering::Release);
                    #[cfg(feature = "cadence-hooks")]
                    MOVE_RANGE_COUNT.store(0, Ordering::Release);
                    INSERT_FLOAT_TOTAL_HITS.store(0, Ordering::Relaxed);
                    INSERT_FLOAT_MATCH_HITS.store(0, Ordering::Relaxed);
                    if MOVE_DUMP_BUSY
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        return;
                    }
                    let (slot_count, range_count) = unsafe {
                        let buf = &mut *MOVE_DUMP_BUFFER.0.get();
                        buf.reset();
                        run_discovery_and_walk(refs.ped_id, refs.veh_id, buf)
                    };
                    MOVE_DUMP_BUSY.store(false, Ordering::Release);
                    PLAYER_PED_ID.store(refs.ped_id, Ordering::Release);
                    PLAYER_VEH_ID.store(refs.veh_id, Ordering::Release);
                    MOVE_DUMP_ACTIVE.store(true, Ordering::Release);
                    self.dump_state = DumpState::Capturing { started_at: now };
                    vicehook::log(&format!(
                        "GTBikeVI [MOVE-DUMP]: started 2s capture (ped=0x{:X}, veh=0x{:X}, slots={slot_count}, ranges={range_count})",
                        refs.ped_id, refs.veh_id
                    ));
                    self.last_overlay_line =
                        format!("CAD [DUMP MOVE] CAPTURING 2.0s sl={slot_count}");
                }
                DumpState::Capturing { started_at } => {
                    if on_bike && refs.ped_id != 0 {
                        PLAYER_PED_ID.store(refs.ped_id, Ordering::Release);
                        PLAYER_VEH_ID.store(refs.veh_id, Ordering::Release);
                        if MOVE_DUMP_BUSY
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                        {
                            let _ = unsafe {
                                let buf = &mut *MOVE_DUMP_BUFFER.0.get();
                                run_discovery_and_walk(refs.ped_id, refs.veh_id, buf)
                            };
                            MOVE_DUMP_BUSY.store(false, Ordering::Release);
                        }
                    }
                    let elapsed = now.duration_since(started_at);
                    if elapsed < MOVE_DUMP_DURATION {
                        let rem = MOVE_DUMP_DURATION.saturating_sub(elapsed).as_secs_f32();
                        self.last_overlay_line = format!(
                            "CAD [DUMP MOVE] CAP {rem:.1}s if={}/{}",
                            INSERT_FLOAT_MATCH_HITS.load(Ordering::Relaxed),
                            INSERT_FLOAT_TOTAL_HITS.load(Ordering::Relaxed)
                        );
                        return;
                    }
                    MOVE_DUMP_ACTIVE.store(false, Ordering::Release);
                    #[cfg(feature = "cadence-hooks")]
                    MOVE_RANGE_COUNT.store(0, Ordering::Release);
                    if MOVE_DUMP_BUSY
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        return;
                    }
                    let mut snapshot = unsafe { (*MOVE_DUMP_BUFFER.0.get()).clone() };
                    MOVE_DUMP_BUSY.store(false, Ordering::Release);
                    snapshot.hook_total_hits = INSERT_FLOAT_TOTAL_HITS.load(Ordering::Relaxed);
                    snapshot.hook_match_hits = INSERT_FLOAT_MATCH_HITS.load(Ordering::Relaxed);
                    for line in format_move_dump_lines(&snapshot) {
                        vicehook::log(&line);
                    }
                    vicehook::notify("GTBikeVI: MoVE dump logged to ViceHook.log");
                    self.dump_state = DumpState::Done;
                    self.last_overlay_line = format!(
                        "CAD [DUMP MOVE] DONE sl={} sig={} if={}/{}",
                        snapshot.slot_count,
                        snapshot.signal_count,
                        snapshot.hook_match_hits,
                        snapshot.hook_total_hits
                    );
                }
                DumpState::Done => {}
            }
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = (base, now, refs, on_bike);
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

        // Sample BEFORE executing this tick's writes so ViceHook.log shows the true
        // game-evaluated state from the previous frame rather than intra-frame overwrites.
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

        // Execute active mode writes after pre-write telemetry sampling.
        match self.mode {
            CadenceProbeMode::Off | CadenceProbeMode::Observe => {
                self.clear_coast_bool(base);
                self.restore_runner_count(base);
                clear_override_atomics();
            }
            CadenceProbeMode::DumpMove => {
                self.clear_coast_bool(base);
                self.restore_runner_count(base);
                ACTIVE_RATE_BITS.store(0, Ordering::Release);
                STATE_OVERRIDE.store(STATE_OVERRIDE_NONE, Ordering::Release);
                self.tick_dump_move(base, now, refs, on_bike);
            }
            CadenceProbeMode::HookCoast | CadenceProbeMode::HookLiveCadence => {
                MOVE_DUMP_ACTIVE.store(false, Ordering::Release);
                #[cfg(all(windows, not(test), feature = "cadence-hooks"))]
                MOVE_RANGE_COUNT.store(0, Ordering::Release);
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

                    if refs.veh_type == Some(VEHICLE_TYPE_BICYCLE)
                        && refs.veh_id != 0
                        && !refs.ped_ptr.is_null()
                    {
                        #[cfg(feature = "cadence-hooks")]
                        {
                            // With `cadence-hooks` enabled, `0x0127BFE3` intercepts subsequent writes
                            // and we edge-trigger `0x009F03F0` + `ActionDirtyComp +0x62 = 1` on mismatch.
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
                                    pulse_action_dirty(base, refs.ped_id);
                                } else {
                                    self.last_forced_state = None;
                                }
                            }
                        }

                        // Zero-patch coasting & live RPM control:
                        // - Coasting: release ACT_GAS to 0.0 (zero Path-B braking), keep
                        //   `bb_bool[0x0000_0003_43F8_EDCE] = 1` as belt-and-suspenders, restore
                        //   `BikePedalRateRunner->count = 1` if muted, and pulse
                        //   `ActionDirtyComp + 0x62 = 1` until latch settles at 0.
                        // - Pedaling: clear `bb_bool = 0`, mute the live
                        //   `BikePedalRateRunner->count = 0` (dtor-safe, re-walked every tick),
                        //   and write `0xFD3C3275` via `0x00320C60`.
                        if desired_state == BIKE_STATE_COAST {
                            self.restore_runner_count(base);
                            #[cfg(all(windows, not(test)))]
                            unsafe {
                                sys::vehiclePedal(veh, crate::autopilot::VH_PEDAL_GAS, 0.0, 60);
                            }
                            self.set_coast_bool(base, refs.ped_id, true);
                            if read_ped_bb_latched(base, refs.ped_id) != Some(BIKE_STATE_COAST) {
                                pulse_action_dirty(base, refs.ped_id);
                            }
                        } else {
                            self.clear_coast_bool(base);
                            self.mute_runner_count(base, refs.ped_id);
                            #[cfg(all(windows, not(test)))]
                            if let Some(rate) = rate_opt {
                                let setter: SignalSetWrapperFn =
                                    unsafe { core::mem::transmute(base + RVA_SIGNAL_SET_WRAPPER) };
                                unsafe { setter(refs.ped_id, BB_KEY_BIKE_PEDAL_RATE, rate) };
                            }
                        }
                    } else {
                        self.clear_coast_bool(base);
                        self.restore_runner_count(base);
                    }
                } else {
                    self.clear_coast_bool(base);
                    self.restore_runner_count(base);
                    self.last_forced_state = None;
                    clear_override_atomics();
                }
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
        assert_eq!(BIKE_STATE_COAST, 0);
        assert_eq!(BIKE_STATE_KICKOFF, 1);
        assert_eq!(BIKE_STATE_PEDAL, 2);
        assert_eq!(BIKE_STATE_SPRINT, 3);

        // Coasting <= 5.0 RPM and invalid values -> state 0 (COAST / FREEWHEEL)
        for rpm in [0.0, 0.5, 1.0, 5.0, -10.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                compute_live_cadence_override(rpm),
                LiveCadenceOverride {
                    state: 0,
                    rate: None,
                }
            );
        }
        // Very low pedaling above 5.0 RPM clamps up to 0.25
        let tiny = compute_live_cadence_override(6.0);
        assert_eq!(tiny.state, 2);
        assert_eq!(tiny.rate, Some(0.25));

        // 30 RPM -> 30 / 75 = 0.40
        let slow = compute_live_cadence_override(30.0);
        assert_eq!(slow.state, BIKE_STATE_PEDAL);
        assert!((slow.rate.unwrap() - 0.4).abs() < 1e-6);

        // 55 RPM -> 55 / 75 = 0.7333...
        let low = compute_live_cadence_override(55.0);
        assert_eq!(low.state, BIKE_STATE_PEDAL);
        assert!((low.rate.unwrap() - (55.0 / 75.0)).abs() < 1e-6);

        // 75 RPM -> 1.00
        let ref_rpm = compute_live_cadence_override(75.0);
        assert_eq!(ref_rpm.state, BIKE_STATE_PEDAL);
        assert!((ref_rpm.rate.unwrap() - 1.0).abs() < 1e-6);

        // 120 RPM -> 120 / 75 = 1.60
        let sprint = compute_live_cadence_override(120.0);
        assert_eq!(sprint.state, BIKE_STATE_PEDAL);
        assert!((sprint.rate.unwrap() - 1.6).abs() < 1e-6);

        // 150 RPM -> 2.00
        let high = compute_live_cadence_override(150.0);
        assert_eq!(high.state, BIKE_STATE_PEDAL);
        assert!((high.rate.unwrap() - 2.0).abs() < 1e-6);

        // Extreme RPM clamps to 2.2
        let max = compute_live_cadence_override(200.0);
        assert_eq!(max.state, BIKE_STATE_PEDAL);
        assert_eq!(max.rate, Some(2.2));
    }

    #[cfg(feature = "cadence-hooks")]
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

    #[cfg(feature = "cadence-hooks")]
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

    #[cfg(feature = "cadence-hooks")]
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

    #[cfg(feature = "cadence-hooks")]
    #[test]
    fn callsite_patch_insert_float_disp_mod8_3() {
        // Real 1.0.2.1 InsertFloatInner call site: 0x04E4_DFB2 (disp_mod8 = 3, rel32 = 0xFFF54F29 -> 0x04DA_2EE0)
        let base: usize = 0x0000_7FF6_0000_0000;
        let call_addr = base + RVA_INSERT_FLOAT_CALL;
        assert_eq!(call_addr, base + 0x04E4_DFB2);
        assert_eq!((call_addr + 1) & 7, 3);
        let qword_addr = (call_addr + 1) & !7;
        assert_eq!(qword_addr, base + 0x04E4_DFB0);

        let orig_bytes: [u8; 8] = SIG_INSERT_FLOAT_HASH_CALL[0x0C..0x14].try_into().unwrap();
        assert_eq!(orig_bytes, [0x89, 0xC1, 0xE8, 0x29, 0x4F, 0xF5, 0xFF, 0x48]);
        let orig_qword = u64::from_le_bytes(orig_bytes);
        let stub_addr = base + 0x0020_0000;

        let patch = compute_callsite_patch(call_addr, orig_qword, stub_addr).unwrap();
        assert_eq!(patch.qword_addr, qword_addr);
        assert_eq!(patch.disp_mod8, 3);
        assert_eq!(patch.orig_rel32, -0x000A_B0D7);
        assert!(verify_call_target(
            call_addr,
            patch.orig_rel32,
            base + RVA_INSERT_FLOAT_INNER
        ));
        assert!(verify_call_target(call_addr, patch.new_rel32, stub_addr));

        // Surrounding bytes (0..3 and 7) must stay untouched!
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
    fn move_range_matching_and_header_sanity() {
        let ranges = [
            MoveRange {
                base: 0x1000_0000,
                end: 0x1000_0080,
                owner: OWNER_PED,
                buf_idx: 1,
            },
            MoveRange {
                base: 0x2000_0000,
                end: 0x2000_0040,
                owner: OWNER_VEH,
                buf_idx: 2,
            },
        ];

        assert_eq!(match_move_range(0, &ranges), None);
        assert_eq!(match_move_range(0x0FFF_FFFF, &ranges), None);
        assert_eq!(match_move_range(0x1000_0000, &ranges), Some((OWNER_PED, 1)));
        assert_eq!(match_move_range(0x1000_006C, &ranges), Some((OWNER_PED, 1))); // +0x14 == end
        assert_eq!(match_move_range(0x1000_006D, &ranges), None); // +0x14 exceeds end
        assert_eq!(match_move_range(0x2000_0010, &ranges), Some((OWNER_VEH, 2)));
        assert_eq!(match_move_range(0x3000_0000, &ranges), None);

        assert!(is_sane_buf_header(MoveBufferHeader {
            base: 0x1000_0000,
            type_mask: 0x1F,
            count: 4,
            used: 0x40,
            cap: 0x80,
        }));
        assert!(!is_sane_buf_header(MoveBufferHeader {
            base: 0,
            type_mask: 0,
            count: 0,
            used: 0,
            cap: 0x80,
        }));
        assert!(!is_sane_buf_header(MoveBufferHeader {
            base: 0x1000_0000,
            type_mask: 0,
            count: 1,
            used: 0x90,
            cap: 0x80,
        }));
        assert!(!is_sane_buf_header(MoveBufferHeader {
            base: 0x1000_0000,
            type_mask: 0,
            count: 1,
            used: 0,
            cap: 0,
        }));
    }

    #[test]
    fn mv_param_buffer_downward_walker_and_accumulator() {
        const CAP: usize = 0x180;
        const BASE: usize = 0x4000_0000;
        let mut mem = [0xAAu8; CAP];

        let write_hdr = |buf: &mut [u8], off: usize, hash: u32, meta: u16, stride: u8, ptype: u8| {
            buf[off..off + 8].fill(0);
            buf[off + 0x08..off + 0x0C].copy_from_slice(&hash.to_le_bytes());
            buf[off + 0x0C..off + 0x0E].copy_from_slice(&meta.to_le_bytes());
            buf[off + 0x0E] = stride;
            buf[off + 0x0F] = ptype;
        };

        // Pack 11 entries downward at [CAP - 0x154 .. CAP] = [0x2C .. 0x180]:
        //   0x2C..0x40 (0x14): float   0x04 hash=0x11112222 val=1.25
        //   0x40..0x50 (0x10): bool    0x02 hash=0xB0010002 meta bit13=1 -> true
        //   0x50..0x60 (0x10): tomb    0x00 hash=0xDEAD0000 (skipped, advances off)
        //   0x60..0x70 (0x10): bool    0x03 hash=0xB0010003 meta bit13=0 -> false
        //   0x70..0x80 (0x10): bool    0x0D hash=0xB001000D meta bit13=1 -> true
        //   0x80..0x90 (0x10): event   0x0A hash=0xEEEE000A
        //   0x90..0xA4 (0x14): u32     0x05 hash=0x55550005 val=0xCAFEBABE
        //   0xA4..0xB8 (0x14): i32     0x06 hash=0x66660006 val=-42
        //   0xB8..0xD0 (0x18): ptr     0x14 hash=0x14140014 val=0x0000_0001_2345_6789
        //   0xD0..0x100 (0x30): clip   0x1A hash=0x1A1A001A clip u64 @ +0x28 = 0xDEAD_BEEF_CAFE_001A
        //   0x100..0x120 (0x20): vec4  0x0B hash=0x0B0B000B [1.0, 2.0, 3.0, 4.0]
        //   0x120..0x148 (0x28): float 0x04 hash=0x33334444 val=-0.50 (padded stride)
        //   0x148..0x180 (0x38): unk   0x7F hash=0x7F7F007F raw fallback
        let mut cur = 0x2Cusize;
        write_hdr(&mut mem, cur, 0x1111_2222, 0, 0x14, MV_PARAM_TYPE_FLOAT);
        mem[cur + 0x10..cur + 0x14].copy_from_slice(&1.25f32.to_le_bytes());
        cur += 0x14; // 0x40

        write_hdr(&mut mem, cur, 0xB001_0002, 1 << 13, 0x10, MV_PARAM_TYPE_BOOL_A);
        cur += 0x10; // 0x50

        write_hdr(&mut mem, cur, 0xDEAD_0000, 0, 0x10, MV_PARAM_TYPE_TOMBSTONE);
        cur += 0x10; // 0x60

        write_hdr(&mut mem, cur, 0xB001_0003, 0, 0x10, MV_PARAM_TYPE_BOOL_B);
        cur += 0x10; // 0x70

        write_hdr(&mut mem, cur, 0xB001_000D, 1 << 13, 0x10, MV_PARAM_TYPE_BOOL_D);
        cur += 0x10; // 0x80

        write_hdr(&mut mem, cur, 0xEEEE_000A, 0, 0x10, MV_PARAM_TYPE_EVENT);
        cur += 0x10; // 0x90

        write_hdr(&mut mem, cur, 0x5555_0005, 0, 0x14, MV_PARAM_TYPE_U32);
        mem[cur + 0x10..cur + 0x14].copy_from_slice(&0xCAFE_BABEu32.to_le_bytes());
        cur += 0x14; // 0xA4

        write_hdr(&mut mem, cur, 0x6666_0006, 0, 0x14, MV_PARAM_TYPE_I32);
        mem[cur + 0x10..cur + 0x14].copy_from_slice(&(-42i32).to_le_bytes());
        cur += 0x14; // 0xB8

        write_hdr(&mut mem, cur, 0x1414_0014, 0, 0x18, 0x14);
        mem[cur + 0x10..cur + 0x18].copy_from_slice(&0x0000_0001_2345_6789u64.to_le_bytes());
        cur += 0x18; // 0xD0

        write_hdr(&mut mem, cur, 0x1A1A_001A, 0, 0x30, MV_PARAM_TYPE_CLIP);
        mem[cur + 0x10..cur + 0x28].fill(0);
        mem[cur + 0x28..cur + 0x30].copy_from_slice(&0xDEAD_BEEF_CAFE_001Au64.to_le_bytes());
        cur += 0x30; // 0x100

        write_hdr(&mut mem, cur, 0x0B0B_000B, 0, 0x20, 0x0B);
        for (i, lane) in [1.0f32, 2.0, 3.0, 4.0].into_iter().enumerate() {
            mem[cur + 0x10 + i * 4..cur + 0x14 + i * 4].copy_from_slice(&lane.to_le_bytes());
        }
        cur += 0x20; // 0x120

        write_hdr(&mut mem, cur, 0x3333_4444, 0, 0x28, MV_PARAM_TYPE_FLOAT);
        mem[cur + 0x10..cur + 0x14].copy_from_slice(&(-0.50f32).to_le_bytes());
        cur += 0x28; // 0x148

        write_hdr(&mut mem, cur, 0x7F7F_007F, 0, 0x38, 0x7F);
        mem[cur + 0x10..cur + 0x18].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        cur += 0x38; // 0x180
        assert_eq!(cur, CAP);

        let hdr = MoveBufferHeader {
            base: BASE,
            type_mask: 0x0400_5F7C,
            count: 13,
            used: (CAP - 0x2C) as u16,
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
            OWNER_PED,
            1,
            hdr,
            |a, o| read_mem(&mem, a, o),
            |owner, idx, ptype, hash, val| {
                dump.record_param(owner, idx, ptype, hash, val, SignalSource::Buffer)
            },
        );
        assert_eq!(walked, 13);
        assert_eq!(dump.signal_count, 12); // tombstone skipped
        assert_eq!(dump.signal_overflow, 0);

        let find_sig = |d: &MoveDumpBuffer, ptype: u8, hash: u32| -> MoveSignalEntry {
            *d.signals[..d.signal_count]
                .iter()
                .find(|s| s.ptype == ptype && s.hash == hash)
                .unwrap()
        };
        assert_eq!(
            find_sig(&dump, MV_PARAM_TYPE_FLOAT, 0x1111_2222).last_val,
            ParamValue::Float(1.25)
        );
        assert_eq!(
            find_sig(&dump, MV_PARAM_TYPE_BOOL_A, 0xB001_0002).last_val,
            ParamValue::Bool(true)
        );
        assert_eq!(
            find_sig(&dump, MV_PARAM_TYPE_BOOL_B, 0xB001_0003).last_val,
            ParamValue::Bool(false)
        );
        assert_eq!(
            find_sig(&dump, MV_PARAM_TYPE_BOOL_D, 0xB001_000D).last_val,
            ParamValue::Bool(true)
        );
        assert_eq!(
            find_sig(&dump, MV_PARAM_TYPE_EVENT, 0xEEEE_000A).last_val,
            ParamValue::Event
        );
        assert_eq!(
            find_sig(&dump, MV_PARAM_TYPE_U32, 0x5555_0005).last_val,
            ParamValue::U32(0xCAFE_BABE)
        );
        assert_eq!(
            find_sig(&dump, MV_PARAM_TYPE_I32, 0x6666_0006).last_val,
            ParamValue::I32(-42)
        );
        assert_eq!(
            find_sig(&dump, 0x14, 0x1414_0014).last_val,
            ParamValue::Ptr(0x0000_0001_2345_6789)
        );
        assert_eq!(
            find_sig(&dump, MV_PARAM_TYPE_CLIP, 0x1A1A_001A).last_val,
            ParamValue::Clip(0xDEAD_BEEF_CAFE_001A)
        );
        assert_eq!(
            find_sig(&dump, 0x0B, 0x0B0B_000B).last_val,
            ParamValue::Vec4([1.0, 2.0, 3.0, 4.0])
        );
        assert_eq!(
            find_sig(&dump, MV_PARAM_TYPE_FLOAT, 0x3333_4444).last_val,
            ParamValue::Float(-0.50)
        );
        assert_eq!(
            find_sig(&dump, 0x7F, 0x7F7F_007F).last_val,
            ParamValue::Raw([1, 2, 3, 4, 5, 6, 7, 8])
        );
        assert!(dump.signals[..dump.signal_count]
            .iter()
            .all(|s| s.hash != 0xDEAD_0000));

        // hdr.count bounds iteration early.
        let mut short_hdr = hdr;
        short_hdr.count = 2;
        let mut short_seen = 0usize;
        let short_walked = walk_mv_param_buffer_with(
            OWNER_PED,
            1,
            short_hdr,
            |a, o| read_mem(&mem, a, o),
            |_, _, _, _, _| short_seen += 1,
        );
        assert_eq!(short_walked, 2);
        assert_eq!(short_seen, 2);

        // Hook hit with the same (owner, ptype=float, hash) merges cleanly.
        dump.record_signal(OWNER_PED, 1, 0x1111_2222, 0.25, SignalSource::Hook);
        assert_eq!(dump.signal_count, 12);
        let merged = find_sig(&dump, MV_PARAM_TYPE_FLOAT, 0x1111_2222);
        assert_eq!(merged.hits, 2);
        assert_eq!(merged.buf_hits, 1);
        assert_eq!(merged.hook_hits, 1);
        assert_eq!(merged.min, 0.25);
        assert_eq!(merged.max, 1.25);
        assert_eq!(merged.last, 0.25);

        // Same hash on a different owner (veh vs ped) gets its own slot.
        walk_mv_param_buffer_with(
            OWNER_VEH,
            2,
            hdr,
            |a, o| read_mem(&mem, a, o),
            |owner, idx, ptype, hash, val| {
                dump.record_param(owner, idx, ptype, hash, val, SignalSource::Buffer)
            },
        );
        assert_eq!(dump.signal_count, 24);

        // Safety guards: zero base, empty used, used > cap, count == 0, and invalid stride < 0x10.
        assert_eq!(
            walk_mv_param_buffer_with(
                OWNER_PED,
                0,
                MoveBufferHeader {
                    base: 0,
                    type_mask: 0,
                    count: 1,
                    used: 0x14,
                    cap: 0x40
                },
                |a, o| read_mem(&mem, a, o),
                |_, _, _, _, _| panic!("should not emit"),
            ),
            0
        );
        assert_eq!(
            walk_mv_param_buffer_with(
                OWNER_PED,
                0,
                MoveBufferHeader {
                    base: BASE,
                    type_mask: 0,
                    count: 0,
                    used: 0,
                    cap: 0x40
                },
                |a, o| read_mem(&mem, a, o),
                |_, _, _, _, _| panic!("should not emit"),
            ),
            0
        );
        assert_eq!(
            walk_mv_param_buffer_with(
                OWNER_PED,
                0,
                MoveBufferHeader {
                    base: BASE,
                    type_mask: 0,
                    count: 1,
                    used: CAP as u16 + 0x10,
                    cap: CAP as u16
                },
                |a, o| read_mem(&mem, a, o),
                |_, _, _, _, _| panic!("should not emit"),
            ),
            0
        );
        mem[0x2C + 0x0E] = 0x08; // corrupt stride < 0x10 stops immediately
        assert_eq!(
            walk_mv_param_buffer_with(
                OWNER_PED,
                0,
                hdr,
                |a, o| read_mem(&mem, a, o),
                |_, _, _, _, _| panic!("should not emit"),
            ),
            0
        );

        // Table overflow increments signal_overflow without panicking or overwriting.
        for i in 0..(MAX_MOVE_SIGNALS + 5) {
            dump.record_signal(OWNER_PED, 0, i as u32, i as f32, SignalSource::Hook);
        }
        assert_eq!(dump.signal_count, MAX_MOVE_SIGNALS);
        assert_eq!(dump.signal_overflow, 29);

        // Formatting sorts signals by hits descending and formats slots + type_mask cleanly.
        dump.reset();
        assert_eq!(dump.slot_count, 0);
        assert_eq!(dump.signal_count, 0);
        assert_eq!(dump.signal_overflow, 0);
        dump.ped_id = 0x42;
        dump.veh_id = 0x99;
        dump.ped_mgr_addr = 0x1000_0000;
        dump.veh_mgr_addr = 0x2000_0000;
        dump.slot_count = 1;
        dump.slots[0] = MoveSlotInfo {
            owner: OWNER_PED,
            slot: 2,
            phase: 1,
            is_child: false,
            raw_ptr: 0x3000_0000,
            player: 0x3000_0100,
            buf_headers: [
                MoveBufferHeader {
                    base: BASE,
                    type_mask: 0x1F,
                    count: 1,
                    used: 0x14,
                    cap: CAP as u16,
                },
                MoveBufferHeader::default(),
                MoveBufferHeader::default(),
                MoveBufferHeader::default(),
                MoveBufferHeader::default(),
            ],
        };
        dump.range_count = 1;
        dump.capture_hits = 7;
        dump.hook_match_hits = 3;
        dump.hook_total_hits = 42;
        dump.record_signal(OWNER_PED, 0, 0xAAAA_1111, 0.5, SignalSource::Buffer);
        dump.record_signal(OWNER_VEH, 1, 0xBBBB_2222, 1.0, SignalSource::Hook);
        dump.record_signal(OWNER_VEH, 1, 0xBBBB_2222, 2.0, SignalSource::Hook);
        dump.record_param(
            OWNER_PED,
            0,
            MV_PARAM_TYPE_BOOL_A,
            0xCCCC_3333,
            ParamValue::Bool(true),
            SignalSource::Buffer,
        );
        let lines = format_move_dump_lines(&dump);
        assert_eq!(lines.len(), 5);
        assert!(lines[0].starts_with("GTBikeVI [MOVE-DUMP] summary hits=7"));
        assert!(lines[0].contains("if_match=3 if_total=42"));
        assert!(lines[1].contains("owner=ped kind=root idx=2 phase=1"));
        assert!(lines[1].contains("tm=0x1f"));
        assert!(lines[2].contains("hash=0xBBBB2222 ptype=0x04 owner=veh"));
        assert!(lines[2].contains("hits=2 (b=0,h=2)"));
        assert!(lines[3].contains("hash=0xCCCC3333 ptype=0x02 owner=ped"));
        assert!(lines[3].contains("val=1"));
        assert!(lines[4].contains("hash=0xAAAA1111 ptype=0x04 owner=ped"));
    }

    #[test]
    fn child_player_list_traversal_with_cycle_and_cap() {
        const ROOT: usize = 0x0000_0004_0000_0000;
        const C0: usize = 0x0000_0004_0000_1000;
        const C1: usize = 0x0000_0004_0000_2000;
        const C2: usize = 0x0000_0004_0000_3000;

        let mut root = [0u8; 0x220];
        let mut c0 = [0u8; 0x220];
        let mut c1 = [0u8; 0x220];
        let mut c2 = [0u8; 0x220];
        let set_u64 = |buf: &mut [u8], off: usize, v: u64| {
            buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
        };

        set_u64(&mut root, PLAYER_OFF_FIRST_CHILD, C0 as u64);
        set_u64(&mut c0, PLAYER_OFF_NEXT_SIBLING, C1 as u64);
        set_u64(&mut c1, PLAYER_OFF_NEXT_SIBLING, C2 as u64);
        set_u64(&mut c2, PLAYER_OFF_NEXT_SIBLING, 0);

        let read_nodes =
            |r: &[u8], n0: &[u8], n1: &[u8], n2: &[u8], addr: usize, out: &mut [u8]| -> bool {
                for (start, data) in [(ROOT, r), (C0, n0), (C1, n1), (C2, n2)] {
                    if let Some(rel) = addr.checked_sub(start) {
                        if rel + out.len() <= data.len() {
                            out.copy_from_slice(&data[rel..rel + out.len()]);
                            return true;
                        }
                    }
                }
                false
            };

        // Normal traversal.
        assert_eq!(
            walk_child_players_with(ROOT, MAX_MOVE_CHILDREN_PER_SLOT, |a, o| read_nodes(
                &root, &c0, &c1, &c2, a, o
            )),
            vec![C0, C1, C2]
        );

        // Max cap stops cleanly at 2 children.
        assert_eq!(
            walk_child_players_with(ROOT, 2, |a, o| read_nodes(&root, &c0, &c1, &c2, a, o)),
            vec![C0, C1]
        );

        // Cycle back to C0 terminates without duplicating.
        set_u64(&mut c1, PLAYER_OFF_NEXT_SIBLING, C0 as u64);
        assert_eq!(
            walk_child_players_with(ROOT, MAX_MOVE_CHILDREN_PER_SLOT, |a, o| read_nodes(
                &root, &c0, &c1, &c2, a, o
            )),
            vec![C0, C1]
        );

        // Cycle back to ROOT terminates cleanly.
        set_u64(&mut c1, PLAYER_OFF_NEXT_SIBLING, ROOT as u64);
        assert_eq!(
            walk_child_players_with(ROOT, MAX_MOVE_CHILDREN_PER_SLOT, |a, o| read_nodes(
                &root, &c0, &c1, &c2, a, o
            )),
            vec![C0, C1]
        );

        // Non-sane pointer terminates cleanly.
        set_u64(&mut c0, PLAYER_OFF_NEXT_SIBLING, 0x0042);
        assert_eq!(
            walk_child_players_with(ROOT, MAX_MOVE_CHILDREN_PER_SLOT, |a, o| read_nodes(
                &root, &c0, &c1, &c2, a, o
            )),
            vec![C0]
        );
    }

    #[test]
    fn anim_director_slot_map_parsing() {
        const BASE: usize = 0x0000_7FF6_0000_0000;
        const MGR: usize = 0x0000_0001_0000_0000;
        const COMP0: usize = 0x0000_0002_0000_0000;
        const COMP1: usize = 0x0000_0002_0000_0100;
        const COMP_BAD_TYPE: usize = 0x0000_0002_0000_0200;
        const COMP_BAD_PLAYER: usize = 0x0000_0002_0000_0300;
        const PLAYER0: usize = 0x0000_0003_0000_0000;
        const PLAYER1: usize = 0x0000_0003_0000_0200;
        const MOVE_TYPE: u8 = 5;

        let mut move_type_byte = [MOVE_TYPE; 1];
        let mut mgr_mem = [0x1Eu8; 0x200];
        let set_u32 = |buf: &mut [u8], off: usize, v: u32| {
            buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
        };
        let set_u64 = |buf: &mut [u8], off: usize, v: u64| {
            buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
        };

        // Populate m_ComponentCount = 5 (<= 0x1E).
        set_u32(&mut mgr_mem, ANIM_DIR_OFF_COMP_COUNT, 5);
        set_u64(&mut mgr_mem, ANIM_DIR_OFF_COMPONENTS + 0 * 8, COMP0 as u64);
        set_u64(&mut mgr_mem, ANIM_DIR_OFF_COMPONENTS + 1 * 8, COMP1 as u64);
        set_u64(
            &mut mgr_mem,
            ANIM_DIR_OFF_COMPONENTS + 2 * 8,
            COMP_BAD_TYPE as u64,
        );
        set_u64(
            &mut mgr_mem,
            ANIM_DIR_OFF_COMPONENTS + 3 * 8,
            0x0000_0000_0000_0042, // non-sane comp_ptr (< MIN_USER_PTR)
        );
        set_u64(
            &mut mgr_mem,
            ANIM_DIR_OFF_COMPONENTS + 4 * 8,
            COMP_BAD_PLAYER as u64,
        );

        let map_base = ANIM_DIR_OFF_SLOT_MAP + (MOVE_TYPE as usize) * MAX_MOVE_SLOTS_PER_OWNER;
        mgr_mem[map_base + 0] = 0; // k=0 (phase=-1) -> valid COMP0 / PLAYER0
        mgr_mem[map_base + 1] = 0x1E; // k=1 (phase=0)  -> empty sentinel (must NOT read mgr+0x190 as ptr)
        mgr_mem[map_base + 2] = 5; // k=2 (phase=1)  -> idx == comp_count (out of bounds, skipped)
        mgr_mem[map_base + 3] = 2; // k=3 (phase=2)  -> comp+0x11 mismatch (skipped)
        mgr_mem[map_base + 4] = 3; // k=4 (phase=3)  -> non-sane comp_ptr (skipped)
        mgr_mem[map_base + 5] = 1; // k=5 (phase=4) -> valid COMP1 / PLAYER1

        let mut comp0 = [0u8; 0x30];
        comp0[ANIM_COMP_OFF_TYPE] = MOVE_TYPE;
        set_u64(&mut comp0, ANIM_COMP_OFF_PLAYER, PLAYER0 as u64);

        let mut comp1 = [0u8; 0x30];
        comp1[ANIM_COMP_OFF_TYPE] = MOVE_TYPE;
        set_u64(&mut comp1, ANIM_COMP_OFF_PLAYER, PLAYER1 as u64);

        let mut comp_bad_type = [0u8; 0x30];
        comp_bad_type[ANIM_COMP_OFF_TYPE] = MOVE_TYPE + 1;
        set_u64(&mut comp_bad_type, ANIM_COMP_OFF_PLAYER, PLAYER0 as u64);

        let mut comp_bad_player = [0u8; 0x30];
        comp_bad_player[ANIM_COMP_OFF_TYPE] = MOVE_TYPE;
        set_u64(&mut comp_bad_player, ANIM_COMP_OFF_PLAYER, 0x0000_0000_0000_1234);

        let read_region = |mt: &[u8; 1], mgr: &[u8], addr: usize, out: &mut [u8]| -> bool {
            let regions: [(usize, &[u8]); 6] = [
                (BASE + RVA_MOVE_COMP_TYPE, mt),
                (MGR, mgr),
                (COMP0, &comp0),
                (COMP1, &comp1),
                (COMP_BAD_TYPE, &comp_bad_type),
                (COMP_BAD_PLAYER, &comp_bad_player),
            ];
            for (start, data) in regions {
                if let Some(rel) = addr.checked_sub(start) {
                    if rel + out.len() <= data.len() {
                        out.copy_from_slice(&data[rel..rel + out.len()]);
                        return true;
                    }
                }
            }
            false
        };

        let resolved = read_anim_director_move_slots_with(BASE, MGR, |a, o| {
            read_region(&move_type_byte, &mgr_mem, a, o)
        });
        assert_eq!(
            resolved,
            vec![
                AnimDirectorMoveSlot {
                    k: 0,
                    phase: -1,
                    comp_idx: 0,
                    comp_ptr: COMP0,
                    player_ptr: PLAYER0,
                },
                AnimDirectorMoveSlot {
                    k: 5,
                    phase: 4,
                    comp_idx: 1,
                    comp_ptr: COMP1,
                    player_ptr: PLAYER1,
                },
            ]
        );

        // Non-sane player_ptr is skipped even when comp_type matches.
        mgr_mem[map_base + 5] = 4;
        let only_first = read_anim_director_move_slots_with(BASE, MGR, |a, o| {
            read_region(&move_type_byte, &mgr_mem, a, o)
        });
        assert_eq!(only_first.len(), 1);
        assert_eq!(only_first[0].comp_ptr, COMP0);

        // Invalid comp_count > 0x1E returns empty.
        set_u32(&mut mgr_mem, ANIM_DIR_OFF_COMP_COUNT, 31);
        assert!(read_anim_director_move_slots_with(BASE, MGR, |a, o| {
            read_region(&move_type_byte, &mgr_mem, a, o)
        })
        .is_empty());

        // Invalid move_type >= 22 returns empty.
        set_u32(&mut mgr_mem, ANIM_DIR_OFF_COMP_COUNT, 5);
        move_type_byte[0] = ANIM_DIR_MAX_COMP_TYPES as u8;
        assert!(read_anim_director_move_slots_with(BASE, MGR, |a, o| {
            read_region(&move_type_byte, &mgr_mem, a, o)
        })
        .is_empty());

        // Buffer offsets & range capacity invariants.
        assert_eq!(PLAYER_PARAM_BUF_OFFS, [0x18, 0x48, 0x80, 0xB0, 0xE0]);
        assert!(
            MAX_MOVE_RANGES >= 2 * MAX_MOVE_SLOTS_PER_OWNER * PLAYER_PARAM_BUF_OFFS.len()
        );
    }

    #[cfg(feature = "cadence-hooks")]
    #[test]
    fn abs_jmp_stub_encoding() {
        let target: usize = 0x0123_4567_89AB_CDEF;
        let stub = encode_abs_jmp_stub(target);
        assert_eq!(&stub[0..6], &[0xFF, 0x25, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(u64::from_le_bytes(stub[6..14].try_into().unwrap()), target as u64);
    }

    #[test]
    fn signature_lengths_and_constants() {
        // Verify signature lengths and embedded target invariants
        assert_eq!(SIG_ENTITY_REF.len(), 24);
        assert_eq!(SIG_VEH_REF.len(), 20);
        assert_eq!(SIG_PED_BLACKBOARD.len(), 32);
        assert_eq!(SIG_VEH_CONTROL.len(), 32);
        assert_eq!(SIG_SIGNAL_SET_WRAPPER.len(), 24);
        assert_eq!(SIG_BB_TRY_GET_FLOAT.len(), 24);
        assert_eq!(SIG_BB_TRY_GET_INT.len(), 24);
        assert_eq!(SIG_BB_TRY_GET_BOOL.len(), 24);
        assert_eq!(SIG_BB_SET_BOOL.len(), 24);
        assert_eq!(BB_KEY_PEDAL_STATE_LATCHED, 0x779D_E490);
        assert_eq!(BB_KEY_COAST_BOOL, 0x0000_0003_43F8_EDCE);
        assert_eq!(SIG_SIGNAL_FLUSH.len(), 28);
        assert_eq!(SIG_SIGNAL_RUNNER_FLUSH.len(), 24);
        assert_eq!(SIG_BIKE_PEDAL_CTOR.len(), 36);
        assert_eq!(SIG_BIKE_STATE_SET.len(), 28);
        assert_eq!(SIG_BIKE_STATE_CALLSITE.len(), 24);
        assert_eq!(SIG_ACTION_DIRTY_COMP.len(), 28);
        assert_eq!(SIG_RUNNER_MGR_CAT.len(), 24);
        assert_eq!(SIG_RUNNER_CAT_REM.len(), 24);
        assert_eq!(SIG_MOVE_MGR.len(), 24);
        assert_eq!(SIG_GET_MOVE_SLOT.len(), 28);
        assert_eq!(SIG_INSERT_FLOAT_HASH_CALL.len(), 24);

        // Verify SIG_RUNNER_MGR_CAT embeds RVA_RUNNER_MGR_PTR and RVA_RUNNER_CAT_ID (rip + disp32)
        let mgr_disp = i32::from_le_bytes(SIG_RUNNER_MGR_CAT[3..7].try_into().unwrap());
        assert_eq!(
            (RVA_RUNNER_MGR_CAT_SIG + 7) as i128 + mgr_disp as i128,
            RVA_RUNNER_MGR_PTR as i128
        );
        let cat_disp = i32::from_le_bytes(SIG_RUNNER_MGR_CAT[10..14].try_into().unwrap());
        assert_eq!(
            (RVA_RUNNER_MGR_CAT_SIG + 14) as i128 + cat_disp as i128,
            RVA_RUNNER_CAT_ID as i128
        );

        // Verify SIG_RUNNER_CAT_REM independently resolves the same globals
        let mgr_disp2 = i32::from_le_bytes(SIG_RUNNER_CAT_REM[3..7].try_into().unwrap());
        assert_eq!(
            (RVA_RUNNER_CAT_REM_SIG + 7) as i128 + mgr_disp2 as i128,
            RVA_RUNNER_MGR_PTR as i128
        );
        let cat_disp2 = i32::from_le_bytes(SIG_RUNNER_CAT_REM[10..14].try_into().unwrap());
        assert_eq!(
            (RVA_RUNNER_CAT_REM_SIG + 14) as i128 + cat_disp2 as i128,
            RVA_RUNNER_CAT_ID as i128
        );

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

        // Verify SIG_GET_MOVE_SLOT references RVA_MOVE_COMP_TYPE (rip + disp32)
        let move_type_disp = i32::from_le_bytes(SIG_GET_MOVE_SLOT[3..7].try_into().unwrap());
        assert_eq!(
            (RVA_GET_MOVE_SLOT + 7) as i128 + move_type_disp as i128,
            RVA_MOVE_COMP_TYPE as i128
        );

        // Verify all 3 hooked call-site signatures actually have 0xE8 at their call offsets
        assert_eq!(SIG_SIGNAL_RUNNER_FLUSH[SIGNAL_RUNNER_FLUSH_CALL_OFF], 0xE8);
        assert_eq!(SIG_BIKE_STATE_CALLSITE[BIKE_STATE_CALL_OFF], 0xE8);
        assert_eq!(SIG_INSERT_FLOAT_HASH_CALL[INSERT_FLOAT_CALL_OFF], 0xE8);
    }

    #[test]
    fn restore_on_unload_is_safe_noop_when_no_hooks_installed() {
        restore_on_unload();
    }

    #[test]
    fn log_and_overlay_lines_include_latch_and_coast_bool() {
        let s = CadenceSample {
            ped_id: 0x100,
            veh_id: 0x200,
            veh_type: Some(VEHICLE_TYPE_BICYCLE),
            bb_rate: Some(1.0),
            bb_state: Some(2),
            bb_latched: Some(2),
            bb_coast_bool: Some(1),
            runner_count: Some(0),
            ctrl_state: Some(0),
            effort: Some(0.5),
            f0: Some(1),
            f1: Some(0),
            rpm: 0.0,
            ..CadenceSample::default()
        };
        let log = format_log_line(CadenceProbeMode::HookCoast, &s);
        assert!(log.contains("latch=2"));
        assert!(log.contains("cb=1"));
        assert!(log.contains("rm=0"));
        let ovr = format_overlay_line(CadenceProbeMode::HookCoast, &s);
        assert!(ovr.contains("l=2"));
        assert!(ovr.contains("cb=1"));
        assert!(ovr.contains("rm=0"));
    }

    #[test]
    fn find_bike_pedal_rate_runner_walks_and_guards() {
        const BASE: usize = 0x0000_7FF6_0000_0000;
        const MGR: usize = 0x0000_0001_0000_0000;
        const BUCKETS: usize = 0x0000_0001_1000_0000;
        const CAT_ID: u32 = 0x0000_002A;
        const PED_ID: u32 = 0x0002_0003; // masked with 0x1FFFF -> bucket 3
        const BUCKET_ADDR: usize = BUCKETS + 3 * RUNNER_BUCKET_STRIDE;
        const CAT_ENTRIES: usize = 0x0000_0001_2000_0000;
        const CONTAINERS: usize = 0x0000_0001_3000_0000;
        const CONT_OK: usize = 0x0000_0001_4000_0000;
        const RUNNERS: usize = 0x0000_0001_5000_0000;
        const RUN_BAD_VT: usize = 0x0000_0001_6000_0000;
        const RUN_BAD_HASH: usize = 0x0000_0001_6000_0100;
        const RUN_OK: usize = 0x0000_0001_6000_0200;
        const ENTRIES_BAD: usize = 0x0000_0001_7000_0000;
        const ENTRIES_OK: usize = 0x0000_0001_7000_0100;

        let set_u32 = |buf: &mut [u8], off: usize, v: u32| {
            buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
        };
        let set_u64 = |buf: &mut [u8], off: usize, v: u64| {
            buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
        };

        let mut mgr_ptr = [0u8; 8];
        set_u64(&mut mgr_ptr, 0, MGR as u64);
        let mut cat_id_bytes = [0u8; 4];
        set_u32(&mut cat_id_bytes, 0, CAT_ID);
        let mut mgr = [0u8; 0xC0];
        set_u64(&mut mgr, RUNNER_MGR_OFF_BUCKETS, BUCKETS as u64);

        let mut bucket = [0u8; 16];
        set_u32(&mut bucket, 0x04, 2);
        set_u64(&mut bucket, 0x08, CAT_ENTRIES as u64);

        let mut cat_entries = [0u8; 0x30];
        // entry 0: wrong cat_id -> skipped
        set_u32(&mut cat_entries, 0x04, 1);
        set_u64(&mut cat_entries, 0x08, CONTAINERS as u64);
        set_u32(&mut cat_entries, RUNNER_CAT_OFF_ID, CAT_ID + 1);
        // entry 1: matching cat_id
        set_u32(&mut cat_entries, 0x18 + 0x04, 1);
        set_u64(&mut cat_entries, 0x18 + 0x08, CONTAINERS as u64);
        set_u32(&mut cat_entries, 0x18 + RUNNER_CAT_OFF_ID, CAT_ID);

        let mut containers = [0u8; 8];
        set_u64(&mut containers, 0, CONT_OK as u64);

        let mut cont_ok = [0u8; 0x40];
        set_u32(&mut cont_ok, RUNNER_CONT_OFF_COUNT, 3);
        set_u64(&mut cont_ok, RUNNER_CONT_OFF_ARRAY, RUNNERS as u64);

        let mut runners = [0u8; 24];
        set_u64(&mut runners, 0, RUN_BAD_VT as u64);
        set_u64(&mut runners, 8, RUN_BAD_HASH as u64);
        set_u64(&mut runners, 16, RUN_OK as u64);

        let expected_vt = (BASE + RVA_BIKE_PEDAL_RATE_VTABLE) as u64;
        let mut run_bad_vt = [0u8; 0x18];
        set_u64(&mut run_bad_vt, 0, expected_vt + 8);
        set_u64(&mut run_bad_vt, RUNNER_OFF_ENTRIES, ENTRIES_OK as u64);

        let mut run_bad_hash = [0u8; 0x18];
        set_u64(&mut run_bad_hash, 0, expected_vt);
        set_u64(&mut run_bad_hash, RUNNER_OFF_ENTRIES, ENTRIES_BAD as u64);

        let mut run_ok = [0u8; 0x18];
        set_u64(&mut run_ok, 0, expected_vt);
        set_u32(&mut run_ok, RUNNER_OFF_COUNT, 1);
        set_u64(&mut run_ok, RUNNER_OFF_ENTRIES, ENTRIES_OK as u64);

        let mut entries_bad = [0u8; 4];
        set_u32(&mut entries_bad, 0, 0xDEAD_BEEF);
        let mut entries_ok = [0u8; 4];
        set_u32(&mut entries_ok, 0, BB_KEY_BIKE_PEDAL_RATE);

        let make_regions =
            |b: &[u8], c: &[u8], r0: &[u8], r2: &[u8], e1: &[u8]| -> Vec<(usize, Vec<u8>)> {
                vec![
                    (BASE + RVA_RUNNER_MGR_PTR, mgr_ptr.to_vec()),
                    (BASE + RVA_RUNNER_CAT_ID, cat_id_bytes.to_vec()),
                    (MGR, mgr.to_vec()),
                    (BUCKET_ADDR, b.to_vec()),
                    (CAT_ENTRIES, c.to_vec()),
                    (CONTAINERS, containers.to_vec()),
                    (CONT_OK, cont_ok.to_vec()),
                    (RUNNERS, runners.to_vec()),
                    (RUN_BAD_VT, r0.to_vec()),
                    (RUN_BAD_HASH, run_bad_hash.to_vec()),
                    (RUN_OK, r2.to_vec()),
                    (ENTRIES_BAD, entries_bad.to_vec()),
                    (ENTRIES_OK, e1.to_vec()),
                ]
            };

        let read_vec = |regions: &[(usize, Vec<u8>)], addr: usize, out: &mut [u8]| -> bool {
            for (start, data) in regions {
                if let Some(rel) = addr.checked_sub(*start) {
                    if rel + out.len() <= data.len() {
                        out.copy_from_slice(&data[rel..rel + out.len()]);
                        return true;
                    }
                }
            }
            false
        };

        // Valid chain skips bad vtable and bad entries[0] hash to find RUN_OK.
        let regions = make_regions(&bucket, &cat_entries, &run_bad_vt, &run_ok, &entries_ok);
        assert_eq!(
            find_bike_pedal_rate_runner_with(BASE, PED_ID, |a, o| read_vec(&regions, a, o)),
            Some(RUN_OK)
        );

        // Zero base or zero ped_id returns None.
        assert_eq!(
            find_bike_pedal_rate_runner_with(0, PED_ID, |a, o| read_vec(&regions, a, o)),
            None
        );
        assert_eq!(
            find_bike_pedal_rate_runner_with(BASE, 0, |a, o| read_vec(&regions, a, o)),
            None
        );

        // Wrong entries[0] hash on RUN_OK returns None.
        let mut wrong_entries = [0u8; 4];
        set_u32(&mut wrong_entries, 0, 0x1234_5678);
        let regions_bad_hash =
            make_regions(&bucket, &cat_entries, &run_bad_vt, &run_ok, &wrong_entries);
        assert_eq!(
            find_bike_pedal_rate_runner_with(BASE, PED_ID, |a, o| read_vec(&regions_bad_hash, a, o)),
            None
        );

        // Empty bucket returns None.
        let mut empty_bucket = [0u8; 16];
        set_u32(&mut empty_bucket, 0x04, 0);
        set_u64(&mut empty_bucket, 0x08, CAT_ENTRIES as u64);
        let regions_empty =
            make_regions(&empty_bucket, &cat_entries, &run_bad_vt, &run_ok, &entries_ok);
        assert_eq!(
            find_bike_pedal_rate_runner_with(BASE, PED_ID, |a, o| read_vec(&regions_empty, a, o)),
            None
        );

        // Oversized count is clamped to RUNNER_MAX_WALK (still finds RUN_OK safely without OOB panic).
        let mut huge_bucket = [0u8; 16];
        set_u32(&mut huge_bucket, 0x04, 999_999);
        set_u64(&mut huge_bucket, 0x08, CAT_ENTRIES as u64);
        let regions_huge =
            make_regions(&huge_bucket, &cat_entries, &run_bad_vt, &run_ok, &entries_ok);
        assert_eq!(
            find_bike_pedal_rate_runner_with(BASE, PED_ID, |a, o| read_vec(&regions_huge, a, o)),
            Some(RUN_OK)
        );

        // Non-sane pointers return None cleanly.
        let mut bad_mgr_ptr = [0u8; 8];
        set_u64(&mut bad_mgr_ptr, 0, 0x0042);
        assert_eq!(
            find_bike_pedal_rate_runner_with(BASE, PED_ID, |a, o| {
                if a == BASE + RVA_RUNNER_MGR_PTR && o.len() == 8 {
                    o.copy_from_slice(&bad_mgr_ptr);
                    true
                } else {
                    false
                }
            }),
            None
        );
        let mut bad_cat_ptr_bucket = [0u8; 16];
        set_u32(&mut bad_cat_ptr_bucket, 0x04, 1);
        set_u64(&mut bad_cat_ptr_bucket, 0x08, 0xFFFF_FFFF_FFFF_F000);
        let regions_bad_ptr = make_regions(
            &bad_cat_ptr_bucket,
            &cat_entries,
            &run_bad_vt,
            &run_ok,
            &entries_ok,
        );
        assert_eq!(
            find_bike_pedal_rate_runner_with(BASE, PED_ID, |a, o| read_vec(&regions_bad_ptr, a, o)),
            None
        );

        // Wrong vtable on all runners returns None.
        let mut bad_run_ok = run_ok;
        set_u64(&mut bad_run_ok, 0, expected_vt + 0x10);
        let regions_bad_vt = make_regions(&bucket, &cat_entries, &run_bad_vt, &bad_run_ok, &entries_ok);
        assert_eq!(
            find_bike_pedal_rate_runner_with(BASE, PED_ID, |a, o| read_vec(&regions_bad_vt, a, o)),
            None
        );
    }
}
