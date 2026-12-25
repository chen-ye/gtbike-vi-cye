//! Opt-in cycling kit equipper for GTA VI (`1.0.2.1` + ViceHook `0.29.2`).
//!
//! MetaPed 12-byte asset key layout and cycling clothing item/pack hashes are
//! sourced from MIT-licensed Kerosene data, adjusted for ViceHook `0.29.2`
//! `pedWornKeys` output observed on GTA VI `1.0.2.1` (`01 04 0F FF` trailer).
//!
//! ViceHook's `pedWornEquip` synchronously calls `scriptWait(0)` internally
//! (up to 360 frames waiting for asset residency and 60 frames after a failed
//! equip command — ~3.8-4.0 s per failed piece and ~20 s for an unresident
//! asset at GTA VI's ~16-21 script ticks/s), which suspends the plugin's HUD
//! and hotkey loop. To stay responsive and never trap the plugin in a loop:
//! - Equip at most 1 piece per frame via an explicit state machine.
//! - Abort early if the first piece fails, any piece exceeds 1.5 s, or 2 pieces fail.
//! - Latch `Failed { ped }` until `Equip Cycling Kit` is toggled OFF or the ped changes.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtbikevi_protocol::cmd_flags;
use vicehook::natives::PED;
use vicehook::{sys, Entity};

/// Abort equipping additional pieces if a single `pedWornEquip` call exceeds this duration.
pub const KIT_PIECE_SLOW_ABORT: Duration = Duration::from_millis(1500);

/// Maximum failed `pedWornEquip` calls before aborting remaining pieces.
pub const KIT_MAX_FAILURES: usize = 2;

/// Default MetaPed key byte 8 (`(0 << 4) | 1`) matching ViceHook `pedWornKeys` on `1.0.2.1`.
pub const DEFAULT_KEY_BYTE8: u8 = 0x01;

/// Default MetaPed key byte 9 (`0x04`) matching ViceHook `pedWornKeys` on `1.0.2.1`.
pub const DEFAULT_KEY_BYTE9: u8 = 0x04;

/// Matches `VhWornKey` in ViceHook `sdk/inc/main.h` (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct VhWornKey {
    pub item: u32,
    pub category: u32,
    pub key: [u8; 12],
    pub has_key: u32,
}

const _: () = assert!(core::mem::size_of::<VhWornKey>() == 24);

/// Build a 12-byte GTA VI MetaPed asset key (`[item_le32, pack_le32, byte8, byte9, 0x0F, 0xFF]`).
/// Verified against ViceHook `pedWornKeys` output on GTA VI `1.0.2.1`, which emits
/// `01 04 0F FF` for both Jason/male cyclist NPCs and female NPCs.
pub const fn build_metaped_key(item: u32, pack: u32, key_byte8: u8, key_byte9: u8) -> [u8; 12] {
    let i = item.to_le_bytes();
    let p = pack.to_le_bytes();
    [
        i[0],
        i[1],
        i[2],
        i[3],
        p[0],
        p[1],
        p[2],
        p[3],
        key_byte8,
        key_byte9,
        0x0F,
        0xFF,
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KitPiece {
    pub name: &'static str,
    pub item: u32,
    pub pack: u32,
}

// Male cycling kit pieces (MIT Kerosene MetaPed hashes).
pub const MALE_KIT_PIECES: [KitPiece; 4] = [
    KitPiece {
        name: "Cycle Helmet 2",
        item: 0xA045_E3CF,
        pack: 0x44E2_1C90,
    },
    KitPiece {
        name: "Sports T-Shirt 1",
        item: 0xCCFC_A662,
        pack: 0x44E2_1C90,
    },
    KitPiece {
        name: "Sports Shorts 1",
        item: 0x8108_C6E5,
        pack: 0x0CA9_532A,
    },
    KitPiece {
        name: "Casual Gloves 3",
        item: 0x90BB_FCD1,
        pack: 0x44E2_1C90,
    },
];

// Female cycling kit pieces (MIT Kerosene MetaPed hashes).
pub const FEMALE_KIT_PIECES: [KitPiece; 4] = [
    KitPiece {
        name: "Cycle Helmet 2",
        item: 0x31F8_E66F,
        pack: 0x44E2_1C90,
    },
    KitPiece {
        name: "Sports Shades 1",
        item: 0xD3FA_6B18,
        pack: 0x44E2_1C90,
    },
    KitPiece {
        name: "Swallow Cycle Shorts",
        item: 0x6845_B408,
        pack: 0x44E2_1C90,
    },
    KitPiece {
        name: "Casual Gloves 3",
        item: 0x7A5B_5BCB,
        pack: 0x44E2_1C90,
    },
];

pub fn kit_keys_for_ped(
    is_male: bool,
    key_byte8: u8,
    key_byte9: u8,
) -> [(&'static str, [u8; 12]); 4] {
    let pieces = if is_male {
        &MALE_KIT_PIECES
    } else {
        &FEMALE_KIT_PIECES
    };
    [
        (
            pieces[0].name,
            build_metaped_key(pieces[0].item, pieces[0].pack, key_byte8, key_byte9),
        ),
        (
            pieces[1].name,
            build_metaped_key(pieces[1].item, pieces[1].pack, key_byte8, key_byte9),
        ),
        (
            pieces[2].name,
            build_metaped_key(pieces[2].item, pieces[2].pack, key_byte8, key_byte9),
        ),
        (
            pieces[3].name,
            build_metaped_key(pieces[3].item, pieces[3].pack, key_byte8, key_byte9),
        ),
    ]
}

#[inline]
pub fn is_kit_requested(flags: u16) -> bool {
    (flags & cmd_flags::EQUIP_CYCLING_KIT) != 0
}

pub(crate) fn read_worn_keys(ped: Entity) -> Vec<VhWornKey> {
    let mut cap = 64usize;
    loop {
        let mut buf = vec![VhWornKey::default(); cap];
        let n = unsafe { sys::pedWornKeys(ped, buf.as_mut_ptr().cast(), cap as i32) };
        if n <= 0 {
            return Vec::new();
        }
        let n = n as usize;
        if n <= cap {
            buf.truncate(n);
            return buf;
        }
        cap = n.min(256);
        if cap < n {
            buf.resize(cap, VhWornKey::default());
            let _ = unsafe { sys::pedWornKeys(ped, buf.as_mut_ptr().cast(), cap as i32) };
            return buf;
        }
    }
}

/// Extract the ped's MetaPed key trailer bytes `(byte8, byte9)` from a valid worn key.
/// Note: Do NOT use `key[8] >> 4` to detect male vs female — ViceHook `pedWornKeys` on
/// GTA VI `1.0.2.1` emits `0x01` (nibble `0`) for both Jason/male NPCs and female NPCs.
/// Use `PED::IS_PED_MALE` for selecting `MALE_KIT_PIECES` vs `FEMALE_KIT_PIECES`.
pub(crate) fn key_trailer_from_worn_keys(keys: &[VhWornKey]) -> (u8, u8) {
    keys.iter()
        .find(|k| k.has_key != 0 && (k.key[8] & 0x0F) == 1 && k.key[11] == 0xFF)
        .map(|k| (k.key[8], k.key[9]))
        .unwrap_or((DEFAULT_KEY_BYTE8, DEFAULT_KEY_BYTE9))
}

fn format_key_hex(key: &[u8; 12]) -> String {
    let mut out = String::with_capacity(24);
    for b in key {
        use core::fmt::Write as _;
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CyclingKitState {
    Off,
    Equipping {
        saved_outfit_id: u32,
        ped: Entity,
        is_male: bool,
        key_byte8: u8,
        key_byte9: u8,
        next_idx: usize,
        equipped: usize,
        failures: usize,
    },
    Equipped {
        saved_outfit_id: u32,
        ped: Entity,
    },
    /// Latched after a failed equip attempt so we never retry in a loop until
    /// `Equip Cycling Kit` is toggled OFF or the player switches to another ped.
    Failed {
        ped: Entity,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KitAction {
    None,
    BeginEquip,
    EquipNext {
        saved_outfit_id: u32,
        ped: Entity,
        is_male: bool,
        key_byte8: u8,
        key_byte9: u8,
        next_idx: usize,
        equipped: usize,
        failures: usize,
    },
    Restore {
        saved_outfit_id: u32,
        ped: Entity,
    },
    ResetFailed,
}

/// Pure transition guard for the cycling kit state machine.
pub fn decide_kit_action(
    state: CyclingKitState,
    equip_enabled: bool,
    on_bike: bool,
    ped: Entity,
) -> KitAction {
    match state {
        CyclingKitState::Off => {
            if equip_enabled && on_bike && ped.valid() {
                KitAction::BeginEquip
            } else {
                KitAction::None
            }
        }
        CyclingKitState::Equipping {
            saved_outfit_id,
            ped: saved_ped,
            is_male,
            key_byte8,
            key_byte9,
            next_idx,
            equipped,
            failures,
        } => {
            if !equip_enabled || !on_bike || saved_ped != ped {
                KitAction::Restore {
                    saved_outfit_id,
                    ped: saved_ped,
                }
            } else {
                KitAction::EquipNext {
                    saved_outfit_id,
                    ped: saved_ped,
                    is_male,
                    key_byte8,
                    key_byte9,
                    next_idx,
                    equipped,
                    failures,
                }
            }
        }
        CyclingKitState::Equipped {
            saved_outfit_id,
            ped: saved_ped,
        } => {
            if !equip_enabled || !on_bike || saved_ped != ped {
                KitAction::Restore {
                    saved_outfit_id,
                    ped: saved_ped,
                }
            } else {
                KitAction::None
            }
        }
        CyclingKitState::Failed { ped: failed_ped } => {
            if !equip_enabled || (ped.valid() && failed_ped != ped) {
                KitAction::ResetFailed
            } else {
                KitAction::None
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceOutcome {
    Continue,
    FinishEquipped { reason: &'static str },
    AbortRestore { reason: &'static str },
}

/// Decide whether to continue, finish, or abort after attempting a single kit piece.
pub fn decide_after_piece(
    piece_idx: usize,
    total_pieces: usize,
    ok: bool,
    elapsed: Duration,
    equipped: usize,
    failures: usize,
) -> PieceOutcome {
    if piece_idx == 0 && !ok {
        return PieceOutcome::AbortRestore {
            reason: "first piece failed",
        };
    }
    if elapsed > KIT_PIECE_SLOW_ABORT {
        return if equipped > 0 {
            PieceOutcome::FinishEquipped {
                reason: "piece exceeded 1.5s budget; keeping equipped pieces",
            }
        } else {
            PieceOutcome::AbortRestore {
                reason: "piece exceeded 1.5s budget",
            }
        };
    }
    if failures >= KIT_MAX_FAILURES {
        return if equipped > 0 {
            PieceOutcome::FinishEquipped {
                reason: "max failures reached; keeping equipped pieces",
            }
        } else {
            PieceOutcome::AbortRestore {
                reason: "max failures reached",
            }
        };
    }
    if piece_idx + 1 >= total_pieces {
        return if equipped > 0 {
            PieceOutcome::FinishEquipped { reason: "complete" }
        } else {
            PieceOutcome::AbortRestore {
                reason: "0 pieces equipped",
            }
        };
    }
    PieceOutcome::Continue
}

static ACTIVE_SAVED_OUTFIT: Mutex<Option<(u32, Entity)>> = Mutex::new(None);

fn set_global_saved_outfit(entry: Option<(u32, Entity)>) {
    if let Ok(mut guard) = ACTIVE_SAVED_OUTFIT.lock() {
        *guard = entry;
    }
}

fn apply_and_release(saved_outfit_id: u32, ped: Entity) {
    if saved_outfit_id == 0 {
        return;
    }
    let ok = if ped.valid() {
        unsafe { sys::outfitApply(ped, saved_outfit_id) != 0 }
    } else {
        false
    };
    unsafe { sys::outfitRelease(saved_outfit_id) };
    vicehook::log(&format!(
        "GTBikeVI [KIT]: restored outfit=0x{saved_outfit_id:08X} ok={ok}"
    ));
}

/// Restore and release any active cycling-kit outfit snapshot during `__gtbikevi_unload`.
pub fn restore_and_release() {
    let entry = ACTIVE_SAVED_OUTFIT.lock().ok().and_then(|mut g| g.take());
    if let Some((saved_outfit_id, ped)) = entry {
        apply_and_release(saved_outfit_id, ped);
    }
}

pub struct CyclingKit {
    state: CyclingKitState,
}

impl Default for CyclingKit {
    fn default() -> Self {
        Self::new()
    }
}

impl CyclingKit {
    pub const fn new() -> Self {
        Self {
            state: CyclingKitState::Off,
        }
    }

    pub fn tick(&mut self, _now: Instant, ped: Entity, on_bike: bool, equip_enabled: bool) {
        let action = decide_kit_action(self.state, equip_enabled, on_bike, ped);
        match action {
            KitAction::None => {}
            KitAction::ResetFailed => {
                self.state = CyclingKitState::Off;
                // If user switched to a different ped while enabled and on a bike, begin cleanly on next tick.
            }
            KitAction::BeginEquip => self.begin_equip(ped),
            KitAction::EquipNext {
                saved_outfit_id,
                ped: saved_ped,
                is_male,
                key_byte8,
                key_byte9,
                next_idx,
                equipped,
                failures,
            } => self.equip_one_piece(
                saved_outfit_id,
                saved_ped,
                is_male,
                key_byte8,
                key_byte9,
                next_idx,
                equipped,
                failures,
            ),
            KitAction::Restore {
                saved_outfit_id,
                ped: saved_ped,
            } => {
                self.state = CyclingKitState::Off;
                set_global_saved_outfit(None);
                apply_and_release(saved_outfit_id, saved_ped);
            }
        }
    }

    fn begin_equip(&mut self, ped: Entity) {
        let feat_apply = unsafe { sys::getHookFeature(c"outfitApply".as_ptr()) };
        let feat_equip = unsafe { sys::getHookFeature(c"pedWornEquip".as_ptr()) };
        let feat_keys = unsafe { sys::getHookFeature(c"pedWornKeys".as_ptr()) };
        if feat_apply == 0 || feat_equip == 0 {
            vicehook::log(&format!(
                "GTBikeVI [KIT]: unavailable (outfitApply={feat_apply} pedWornEquip={feat_equip}); latching failed until toggled off"
            ));
            self.state = CyclingKitState::Failed { ped };
            return;
        }

        let saved_outfit_id = unsafe { sys::outfitSave(ped) };
        if saved_outfit_id == 0 {
            vicehook::log(
                "GTBikeVI [KIT]: outfitSave returned 0; latching failed until toggled off",
            );
            self.state = CyclingKitState::Failed { ped };
            return;
        }

        // Register immediately so hot-reload mid-Equipping still restores and releases the snapshot.
        set_global_saved_outfit(Some((saved_outfit_id, ped)));

        let is_male = PED::IS_PED_MALE(ped);
        let (key_byte8, key_byte9) = if feat_keys != 0 {
            key_trailer_from_worn_keys(&read_worn_keys(ped))
        } else {
            (DEFAULT_KEY_BYTE8, DEFAULT_KEY_BYTE9)
        };

        vicehook::log(&format!(
            "GTBikeVI [KIT]: begin saved=0x{saved_outfit_id:08X} is_male={is_male} trailer=({key_byte8:02X},{key_byte9:02X},0F,FF)"
        ));

        self.state = CyclingKitState::Equipping {
            saved_outfit_id,
            ped,
            is_male,
            key_byte8,
            key_byte9,
            next_idx: 0,
            equipped: 0,
            failures: 0,
        };
    }

    #[allow(clippy::too_many_arguments)]
    fn equip_one_piece(
        &mut self,
        saved_outfit_id: u32,
        ped: Entity,
        is_male: bool,
        key_byte8: u8,
        key_byte9: u8,
        next_idx: usize,
        mut equipped: usize,
        mut failures: usize,
    ) {
        let pieces = kit_keys_for_ped(is_male, key_byte8, key_byte9);
        let Some((name, key)) = pieces.get(next_idx).copied() else {
            self.state = CyclingKitState::Failed { ped };
            set_global_saved_outfit(None);
            apply_and_release(saved_outfit_id, ped);
            return;
        };

        let t0 = Instant::now();
        let ok = unsafe { sys::pedWornEquip(ped, key.as_ptr()) != 0 };
        let elapsed = t0.elapsed();
        if ok {
            equipped += 1;
        } else {
            failures += 1;
        }

        vicehook::log(&format!(
            "GTBikeVI [KIT]: [{}/{}] '{name}' is_male={is_male} key={} ok={ok} elapsed={}ms",
            next_idx + 1,
            pieces.len(),
            format_key_hex(&key),
            elapsed.as_millis()
        ));

        match decide_after_piece(next_idx, pieces.len(), ok, elapsed, equipped, failures) {
            PieceOutcome::Continue => {
                self.state = CyclingKitState::Equipping {
                    saved_outfit_id,
                    ped,
                    is_male,
                    key_byte8,
                    key_byte9,
                    next_idx: next_idx + 1,
                    equipped,
                    failures,
                };
            }
            PieceOutcome::FinishEquipped { reason } => {
                self.state = CyclingKitState::Equipped {
                    saved_outfit_id,
                    ped,
                };
                vicehook::log(&format!(
                    "GTBikeVI [KIT]: equipped {equipped}/{} pieces ({reason}, saved=0x{saved_outfit_id:08X})",
                    pieces.len()
                ));
            }
            PieceOutcome::AbortRestore { reason } => {
                self.state = CyclingKitState::Failed { ped };
                set_global_saved_outfit(None);
                vicehook::log(&format!(
                    "GTBikeVI [KIT]: aborting ({reason}); restoring original outfit and latching failed until toggled off"
                ));
                apply_and_release(saved_outfit_id, ped);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_ped(id: u64) -> Entity {
        Entity { a: id, b: 0 }
    }

    #[test]
    fn flag_bit_matches_bit_9() {
        assert_eq!(cmd_flags::EQUIP_CYCLING_KIT, 1 << 9);
        assert!(is_kit_requested(1 << 9));
        assert!(!is_kit_requested(0));
        assert!(!is_kit_requested(0x01FF));
    }

    #[test]
    fn metaped_key_packing_uses_1021_trailer() {
        let male = kit_keys_for_ped(true, DEFAULT_KEY_BYTE8, DEFAULT_KEY_BYTE9);
        assert_eq!(
            male[0].1,
            [0xCF, 0xE3, 0x45, 0xA0, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x04, 0x0F, 0xFF]
        );
        assert_eq!(
            male[1].1,
            [0x62, 0xA6, 0xFC, 0xCC, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x04, 0x0F, 0xFF]
        );
        assert_eq!(
            male[2].1,
            [0xE5, 0xC6, 0x08, 0x81, 0x2A, 0x53, 0xA9, 0x0C, 0x01, 0x04, 0x0F, 0xFF]
        );
        assert_eq!(
            male[3].1,
            [0xD1, 0xFC, 0xBB, 0x90, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x04, 0x0F, 0xFF]
        );

        let female = kit_keys_for_ped(false, DEFAULT_KEY_BYTE8, DEFAULT_KEY_BYTE9);
        assert_eq!(
            female[0].1,
            [0x6F, 0xE6, 0xF8, 0x31, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x04, 0x0F, 0xFF]
        );
        assert_eq!(
            female[1].1,
            [0x18, 0x6B, 0xFA, 0xD3, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x04, 0x0F, 0xFF]
        );
        assert_eq!(
            female[2].1,
            [0x08, 0xB4, 0x45, 0x68, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x04, 0x0F, 0xFF]
        );
        assert_eq!(
            female[3].1,
            [0xCB, 0x5B, 0x5B, 0x7A, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x04, 0x0F, 0xFF]
        );
    }

    #[test]
    fn key_trailer_extracts_valid_bytes_or_defaults() {
        assert_eq!(
            key_trailer_from_worn_keys(&[]),
            (DEFAULT_KEY_BYTE8, DEFAULT_KEY_BYTE9)
        );

        let invalid_empty = VhWornKey {
            has_key: 0,
            key: [0, 0, 0, 0, 0, 0, 0, 0, 0x11, 0x00, 0x0F, 0xFF],
            ..VhWornKey::default()
        };
        let invalid_marker = VhWornKey {
            has_key: 1,
            key: [0, 0, 0, 0, 0, 0, 0, 0, 0x10, 0x00, 0x0F, 0xFF],
            ..VhWornKey::default()
        };
        assert_eq!(
            key_trailer_from_worn_keys(&[invalid_empty, invalid_marker]),
            (0x01, 0x04)
        );

        let live_key = VhWornKey {
            has_key: 1,
            key: [0xDD, 0xD9, 0x43, 0xBF, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x04, 0x0F, 0xFF],
            ..VhWornKey::default()
        };
        assert_eq!(
            key_trailer_from_worn_keys(&[invalid_empty, live_key]),
            (0x01, 0x04)
        );

        let alt_key = VhWornKey {
            has_key: 1,
            key: [0xAA, 0xBB, 0xCC, 0xDD, 0x90, 0x1C, 0xE2, 0x44, 0x11, 0x02, 0x0F, 0xFF],
            ..VhWornKey::default()
        };
        assert_eq!(key_trailer_from_worn_keys(&[alt_key]), (0x11, 0x02));
    }

    #[test]
    fn kit_state_machine_steps_one_piece_and_latches_failure() {
        let p1 = fake_ped(1);
        let p2 = fake_ped(2);

        // Disabled, off-bike, or invalid ped -> None.
        assert_eq!(decide_kit_action(CyclingKitState::Off, false, true, p1), KitAction::None);
        assert_eq!(decide_kit_action(CyclingKitState::Off, true, false, p1), KitAction::None);
        assert_eq!(
            decide_kit_action(CyclingKitState::Off, true, true, Entity::default()),
            KitAction::None
        );

        // Enabled + on bike -> BeginEquip.
        assert_eq!(
            decide_kit_action(CyclingKitState::Off, true, true, p1),
            KitAction::BeginEquip
        );

        // Equipping advances one piece per tick while enabled/on bike/same ped.
        let equipping = CyclingKitState::Equipping {
            saved_outfit_id: 99,
            ped: p1,
            is_male: true,
            key_byte8: 0x01,
            key_byte9: 0x04,
            next_idx: 1,
            equipped: 1,
            failures: 0,
        };
        assert_eq!(
            decide_kit_action(equipping, true, true, p1),
            KitAction::EquipNext {
                saved_outfit_id: 99,
                ped: p1,
                is_male: true,
                key_byte8: 0x01,
                key_byte9: 0x04,
                next_idx: 1,
                equipped: 1,
                failures: 0,
            }
        );
        // Toggling off, dismounting, or changing ped mid-Equipping immediately restores.
        assert_eq!(
            decide_kit_action(equipping, false, true, p1),
            KitAction::Restore {
                saved_outfit_id: 99,
                ped: p1,
            }
        );
        assert_eq!(
            decide_kit_action(equipping, true, false, p1),
            KitAction::Restore {
                saved_outfit_id: 99,
                ped: p1,
            }
        );
        assert_eq!(
            decide_kit_action(equipping, true, true, p2),
            KitAction::Restore {
                saved_outfit_id: 99,
                ped: p1,
            }
        );

        // Failed state stays latched on the same ped (even across dismount/remount)
        // until toggled OFF or switched to a different ped.
        let failed = CyclingKitState::Failed { ped: p1 };
        assert_eq!(decide_kit_action(failed, true, true, p1), KitAction::None);
        assert_eq!(decide_kit_action(failed, true, false, p1), KitAction::None);
        assert_eq!(decide_kit_action(failed, false, true, p1), KitAction::ResetFailed);
        assert_eq!(decide_kit_action(failed, true, true, p2), KitAction::ResetFailed);

        let equipped = CyclingKitState::Equipped {
            saved_outfit_id: 42,
            ped: p1,
        };
        assert_eq!(decide_kit_action(equipped, true, true, p1), KitAction::None);
        assert_eq!(
            decide_kit_action(equipped, false, true, p1),
            KitAction::Restore {
                saved_outfit_id: 42,
                ped: p1,
            }
        );
        assert_eq!(
            decide_kit_action(equipped, true, false, p1),
            KitAction::Restore {
                saved_outfit_id: 42,
                ped: p1,
            }
        );
        assert_eq!(
            decide_kit_action(equipped, true, true, p2),
            KitAction::Restore {
                saved_outfit_id: 42,
                ped: p1,
            }
        );
    }

    #[test]
    fn early_abort_policy_stops_on_first_failure_slow_call_or_two_failures() {
        let fast = Duration::from_millis(200);
        let slow = Duration::from_millis(1600);

        // Piece 0 fails -> abort immediately.
        assert!(matches!(
            decide_after_piece(0, 4, false, fast, 0, 1),
            PieceOutcome::AbortRestore { .. }
        ));
        // Piece 0 succeeds fast -> continue to piece 1.
        assert_eq!(decide_after_piece(0, 4, true, fast, 1, 0), PieceOutcome::Continue);
        // Slow piece with 0 equipped -> abort.
        assert!(matches!(
            decide_after_piece(0, 4, false, slow, 0, 1),
            PieceOutcome::AbortRestore { .. }
        ));
        // Slow piece with >=1 equipped -> stop and keep what worked.
        assert!(matches!(
            decide_after_piece(0, 4, true, slow, 1, 0),
            PieceOutcome::FinishEquipped { .. }
        ));
        // One failure after piece 0 succeeded -> continue once.
        assert_eq!(decide_after_piece(1, 4, false, fast, 1, 1), PieceOutcome::Continue);
        // Second failure -> stop and keep equipped piece.
        assert!(matches!(
            decide_after_piece(2, 4, false, fast, 1, 2),
            PieceOutcome::FinishEquipped { .. }
        ));
        // Last piece succeeds -> complete.
        assert!(matches!(
            decide_after_piece(3, 4, true, fast, 4, 0),
            PieceOutcome::FinishEquipped { .. }
        ));
    }

    #[test]
    fn worn_key_matches_main_h_layout() {
        assert_eq!(core::mem::size_of::<VhWornKey>(), 24);
    }
}
