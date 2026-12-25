//! Opt-in cycling kit equipper for GTA VI (`1.0.2.1` + ViceHook `0.29.2`).
//!
//! MetaPed 12-byte asset key layout and cycling clothing item/pack hashes are
//! sourced from MIT-licensed Kerosene data.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtbikevi_protocol::cmd_flags;
use vicehook::{sys, Entity};

/// Cooldown after a failed equip attempt before retrying streaming.
pub const KIT_RETRY_COOLDOWN: Duration = Duration::from_secs(5);

pub const GENDER_FEMALE: u8 = 0;
pub const GENDER_MALE: u8 = 1;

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

/// Build a 12-byte GTA VI MetaPed asset key (`[item_le32, pack_le32, (gender<<4)|1, 0x00, 0x0F, 0xFF]`).
/// Layout derived from MIT-licensed Kerosene MetaPed key research.
pub const fn build_metaped_key(item: u32, pack: u32, gender: u8) -> [u8; 12] {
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
        (gender << 4) | 1,
        0x00,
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

pub fn kit_keys_for_gender(gender: u8) -> [(&'static str, [u8; 12]); 4] {
    let (g, pieces) = if gender == GENDER_FEMALE {
        (GENDER_FEMALE, &FEMALE_KIT_PIECES)
    } else {
        (GENDER_MALE, &MALE_KIT_PIECES)
    };
    [
        (pieces[0].name, build_metaped_key(pieces[0].item, pieces[0].pack, g)),
        (pieces[1].name, build_metaped_key(pieces[1].item, pieces[1].pack, g)),
        (pieces[2].name, build_metaped_key(pieces[2].item, pieces[2].pack, g)),
        (pieces[3].name, build_metaped_key(pieces[3].item, pieces[3].pack, g)),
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

/// Extract ped gender (`0` = female, `1` = male) from worn key byte 8 high nibble.
/// Defaults to male (`1`) when unreadable or unexpected.
pub(crate) fn detect_gender_from_worn_keys(keys: &[VhWornKey]) -> u8 {
    keys.iter()
        .find(|k| k.has_key != 0)
        .map(|k| k.key[8] >> 4)
        .filter(|&g| g == GENDER_FEMALE || g == GENDER_MALE)
        .unwrap_or(GENDER_MALE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CyclingKitState {
    Off,
    Equipped {
        saved_outfit_id: u32,
        ped: Entity,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KitAction {
    None,
    Equip,
    Restore {
        saved_outfit_id: u32,
        ped: Entity,
    },
}

/// Pure transition guard for the cycling kit state machine.
pub fn decide_kit_action(
    state: CyclingKitState,
    equip_enabled: bool,
    on_bike: bool,
    ped: Entity,
    now: Instant,
    last_attempt: Option<Instant>,
    cooldown: Duration,
) -> KitAction {
    match state {
        CyclingKitState::Off => {
            if !equip_enabled || !on_bike || !ped.valid() {
                return KitAction::None;
            }
            if let Some(prev) = last_attempt {
                if now.duration_since(prev) < cooldown {
                    return KitAction::None;
                }
            }
            KitAction::Equip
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
    }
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
    last_attempt: Option<Instant>,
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
            last_attempt: None,
        }
    }

    pub fn tick(&mut self, now: Instant, ped: Entity, on_bike: bool, equip_enabled: bool) {
        let action = decide_kit_action(
            self.state,
            equip_enabled,
            on_bike,
            ped,
            now,
            self.last_attempt,
            KIT_RETRY_COOLDOWN,
        );
        match action {
            KitAction::None => {}
            KitAction::Equip => self.equip(now, ped),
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

    fn equip(&mut self, now: Instant, ped: Entity) {
        self.last_attempt = Some(now);

        let feat_apply = unsafe { sys::getHookFeature(c"outfitApply".as_ptr()) };
        let feat_equip = unsafe { sys::getHookFeature(c"pedWornEquip".as_ptr()) };
        let feat_keys = unsafe { sys::getHookFeature(c"pedWornKeys".as_ptr()) };
        if feat_apply == 0 || feat_equip == 0 {
            vicehook::log(&format!(
                "GTBikeVI [KIT]: unavailable (outfitApply={feat_apply} pedWornEquip={feat_equip})"
            ));
            return;
        }

        let saved_outfit_id = unsafe { sys::outfitSave(ped) };
        if saved_outfit_id == 0 {
            vicehook::log("GTBikeVI [KIT]: outfitSave returned 0; retrying after cooldown");
            return;
        }

        let gender = if feat_keys != 0 {
            detect_gender_from_worn_keys(&read_worn_keys(ped))
        } else {
            GENDER_MALE
        };
        let pieces = kit_keys_for_gender(gender);

        let mut equipped = 0usize;
        for (name, key) in pieces {
            let ok = unsafe { sys::pedWornEquip(ped, key.as_ptr()) != 0 };
            if ok {
                equipped += 1;
            }
            vicehook::log(&format!(
                "GTBikeVI [KIT]: equip '{name}' (gender={gender}) ok={ok}"
            ));
            vicehook::wait(0);
        }

        if equipped == 0 {
            vicehook::log("GTBikeVI [KIT]: 0/4 pieces equipped; restoring original outfit");
            apply_and_release(saved_outfit_id, ped);
            return;
        }

        self.state = CyclingKitState::Equipped {
            saved_outfit_id,
            ped,
        };
        set_global_saved_outfit(Some((saved_outfit_id, ped)));
        vicehook::log(&format!(
            "GTBikeVI [KIT]: equipped {equipped}/{} pieces (gender={gender}, saved=0x{saved_outfit_id:08X})",
            pieces.len()
        ));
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
    fn metaped_key_packing_male_and_female() {
        let male = kit_keys_for_gender(GENDER_MALE);
        assert_eq!(
            male[0].1,
            [0xCF, 0xE3, 0x45, 0xA0, 0x90, 0x1C, 0xE2, 0x44, 0x11, 0x00, 0x0F, 0xFF]
        );
        assert_eq!(
            male[1].1,
            [0x62, 0xA6, 0xFC, 0xCC, 0x90, 0x1C, 0xE2, 0x44, 0x11, 0x00, 0x0F, 0xFF]
        );
        assert_eq!(
            male[2].1,
            [0xE5, 0xC6, 0x08, 0x81, 0x2A, 0x53, 0xA9, 0x0C, 0x11, 0x00, 0x0F, 0xFF]
        );
        assert_eq!(
            male[3].1,
            [0xD1, 0xFC, 0xBB, 0x90, 0x90, 0x1C, 0xE2, 0x44, 0x11, 0x00, 0x0F, 0xFF]
        );

        let female = kit_keys_for_gender(GENDER_FEMALE);
        assert_eq!(
            female[0].1,
            [0x6F, 0xE6, 0xF8, 0x31, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x00, 0x0F, 0xFF]
        );
        assert_eq!(
            female[1].1,
            [0x18, 0x6B, 0xFA, 0xD3, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x00, 0x0F, 0xFF]
        );
        assert_eq!(
            female[2].1,
            [0x08, 0xB4, 0x45, 0x68, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x00, 0x0F, 0xFF]
        );
        assert_eq!(
            female[3].1,
            [0xCB, 0x5B, 0x5B, 0x7A, 0x90, 0x1C, 0xE2, 0x44, 0x01, 0x00, 0x0F, 0xFF]
        );

        // Unknown gender safely falls back to male kit.
        assert_eq!(kit_keys_for_gender(9), male);
    }

    #[test]
    fn gender_detection_reads_byte_8_high_nibble_and_defaults_male() {
        assert_eq!(detect_gender_from_worn_keys(&[]), GENDER_MALE);

        let empty_key = VhWornKey {
            has_key: 0,
            key: [0, 0, 0, 0, 0, 0, 0, 0, 0x01, 0, 0, 0xFF],
            ..VhWornKey::default()
        };
        assert_eq!(detect_gender_from_worn_keys(&[empty_key]), GENDER_MALE);

        let female_key = VhWornKey {
            has_key: 1,
            key: [0, 0, 0, 0, 0, 0, 0, 0, 0x01, 0, 0x0F, 0xFF],
            ..VhWornKey::default()
        };
        assert_eq!(detect_gender_from_worn_keys(&[empty_key, female_key]), GENDER_FEMALE);

        let male_key = VhWornKey {
            has_key: 1,
            key: [0, 0, 0, 0, 0, 0, 0, 0, 0x11, 0, 0x0F, 0xFF],
            ..VhWornKey::default()
        };
        assert_eq!(detect_gender_from_worn_keys(&[male_key]), GENDER_MALE);

        let invalid_nibble = VhWornKey {
            has_key: 1,
            key: [0, 0, 0, 0, 0, 0, 0, 0, 0xF1, 0, 0x0F, 0xFF],
            ..VhWornKey::default()
        };
        assert_eq!(detect_gender_from_worn_keys(&[invalid_nibble]), GENDER_MALE);
    }

    #[test]
    fn kit_state_machine_guards_transitions_and_cooldown() {
        let t0 = Instant::now();
        let p1 = fake_ped(1);
        let p2 = fake_ped(2);

        // Disabled or off-bike or invalid ped -> None.
        assert_eq!(
            decide_kit_action(CyclingKitState::Off, false, true, p1, t0, None, KIT_RETRY_COOLDOWN),
            KitAction::None
        );
        assert_eq!(
            decide_kit_action(CyclingKitState::Off, true, false, p1, t0, None, KIT_RETRY_COOLDOWN),
            KitAction::None
        );
        assert_eq!(
            decide_kit_action(
                CyclingKitState::Off,
                true,
                true,
                Entity::default(),
                t0,
                None,
                KIT_RETRY_COOLDOWN,
            ),
            KitAction::None
        );

        // Enabled + on bike -> Equip.
        assert_eq!(
            decide_kit_action(CyclingKitState::Off, true, true, p1, t0, None, KIT_RETRY_COOLDOWN),
            KitAction::Equip
        );

        // Retry blocked inside 5 s cooldown, allowed once elapsed.
        assert_eq!(
            decide_kit_action(
                CyclingKitState::Off,
                true,
                true,
                p1,
                t0 + Duration::from_secs(4),
                Some(t0),
                KIT_RETRY_COOLDOWN,
            ),
            KitAction::None
        );
        assert_eq!(
            decide_kit_action(
                CyclingKitState::Off,
                true,
                true,
                p1,
                t0 + KIT_RETRY_COOLDOWN,
                Some(t0),
                KIT_RETRY_COOLDOWN,
            ),
            KitAction::Equip
        );

        let equipped = CyclingKitState::Equipped {
            saved_outfit_id: 42,
            ped: p1,
        };
        // Remains equipped while enabled, on bike, same ped.
        assert_eq!(
            decide_kit_action(equipped, true, true, p1, t0, None, KIT_RETRY_COOLDOWN),
            KitAction::None
        );
        // Disabling, dismounting, or switching ped restores saved outfit.
        assert_eq!(
            decide_kit_action(equipped, false, true, p1, t0, None, KIT_RETRY_COOLDOWN),
            KitAction::Restore {
                saved_outfit_id: 42,
                ped: p1,
            }
        );
        assert_eq!(
            decide_kit_action(equipped, true, false, p1, t0, None, KIT_RETRY_COOLDOWN),
            KitAction::Restore {
                saved_outfit_id: 42,
                ped: p1,
            }
        );
        assert_eq!(
            decide_kit_action(equipped, true, true, p2, t0, None, KIT_RETRY_COOLDOWN),
            KitAction::Restore {
                saved_outfit_id: 42,
                ped: p1,
            }
        );
    }

    #[test]
    fn worn_key_matches_main_h_layout() {
        assert_eq!(core::mem::size_of::<VhWornKey>(), 24);
    }
}
