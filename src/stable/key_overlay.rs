//! The key overlay: the keys you see while playing. osu! has K1, K2, M1 and M2 (catch has left,
//! right and dash).
//!
//! ```text
//! overlay = [ruleset + 0xAC]
//! list    = [overlay + 0x10]         items = [list + 0x4], key i = the pointer at [items + 0x8 + i * 4]
//! key     +0x14 i32 presses          +0x1C u8 is pressed
//! ```

use crate::error::Error;
use crate::process::{ProcessMemory, i32_at, read_block, u8_at};
use crate::stable::dotnet::{read_list, read_pointer_or_none};
use crate::stable::gameplay::read_ruleset;
use crate::stable::signatures::Slots;

const RULESET_KEY_OVERLAY: u64 = 0xAC; // 172
const OVERLAY_KEYS: u64 = 0x10; // 16
const KEY_PRESSES: u64 = 0x14; // 20
const KEY_IS_PRESSED: u64 = 0x1C; // 28
const KEY_BLOCK: usize = 0x1D; // 29, up to and including the pressed byte
/// osu! has a handful of keys. More than this is garbage.
const KEY_LIMIT: usize = 32;

/// One key of the overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayKey {
    /// Whether the key is held down right now.
    pub is_pressed: bool,
    /// How many times the key has been pressed in this play.
    pub presses: i32,
}

/// The keys of the overlay, in osu!'s order. `None` while there's no play or no overlay yet.
pub(crate) fn read_key_overlay(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<Vec<OverlayKey>>, Error> {
    let Some(ruleset) = read_ruleset(memory, slots)? else {
        return Ok(None);
    };
    let Some(overlay) = read_pointer_or_none(memory, ruleset + RULESET_KEY_OVERLAY)? else {
        return Ok(None);
    };
    let Some(list) = read_pointer_or_none(memory, overlay + OVERLAY_KEYS)? else {
        return Ok(None);
    };
    let key_pointers = read_list(memory, list, KEY_LIMIT)?.read_items(memory, 0)?;
    let mut keys = Vec::with_capacity(key_pointers.len());
    for pointer in key_pointers {
        keys.push(read_key(memory, pointer)?);
    }
    Ok(Some(keys))
}

fn read_key(memory: &impl ProcessMemory, pointer: u32) -> Result<OverlayKey, Error> {
    if pointer == 0 {
        return Err(Error::BadRead("null key in the overlay"));
    }
    let block = read_block::<KEY_BLOCK>(memory, pointer as u64)?;
    Ok(OverlayKey {
        is_pressed: u8_at(&block, KEY_IS_PRESSED) != 0,
        presses: i32_at(&block, KEY_PRESSES),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;

    const RULESET_SLOT: u64 = 0x1000;
    const RULESET: u64 = 0x2000;
    const OVERLAY: u64 = 0x3000;
    const LIST: u64 = 0x4000;
    const ARRAY: u64 = 0x5000;
    const FIRST_KEY: u64 = 0x6000;

    fn slots() -> Slots {
        Slots {
            ruleset: Some(RULESET_SLOT),
            ..Slots::default()
        }
    }

    /// A key object at `at`, with its press count and pressed flag.
    fn put_key(memory: &mut FakeMemory, at: u64, presses: i32, is_pressed: bool) {
        let mut key = vec![0u8; KEY_BLOCK];
        key[KEY_PRESSES as usize..KEY_PRESSES as usize + 4].copy_from_slice(&presses.to_le_bytes());
        key[KEY_IS_PRESSED as usize] = u8::from(is_pressed);
        memory.put(at, &key);
    }

    /// A list at `LIST` whose array holds the key pointers `keys`.
    fn put_key_list(memory: &mut FakeMemory, keys: &[u32]) {
        memory.put(LIST, &[0u8; 16]);
        memory.put_u32(LIST + 0x4, ARRAY as u32);
        memory.put_u32(LIST + 0xC, keys.len() as u32);
        memory.put(ARRAY, &[0u8; 8]);
        memory.put_u32(ARRAY + 4, 40);
        for (index, key) in keys.iter().enumerate() {
            memory.put_u32(ARRAY + 8 + index as u64 * 4, *key);
        }
    }

    /// A whole overlay with four keys: K1 pressed 10 times and held, K2 idle, M1 held, M2 idle.
    fn fake_overlay() -> FakeMemory {
        let mut memory = FakeMemory::new();
        memory.put_u32(RULESET_SLOT, RULESET as u32);
        memory.put_u32(RULESET + RULESET_KEY_OVERLAY, OVERLAY as u32);
        memory.put_u32(OVERLAY + OVERLAY_KEYS, LIST as u32);
        let keys = [
            FIRST_KEY,
            FIRST_KEY + 0x40,
            FIRST_KEY + 0x80,
            FIRST_KEY + 0xC0,
        ];
        put_key_list(&mut memory, &keys.map(|key| key as u32));
        put_key(&mut memory, FIRST_KEY, 10, true);
        put_key(&mut memory, FIRST_KEY + 0x40, 3, false);
        put_key(&mut memory, FIRST_KEY + 0x80, 0, true);
        put_key(&mut memory, FIRST_KEY + 0xC0, 7, false);
        memory
    }

    #[test]
    fn reads_the_keys_in_osus_order() {
        let memory = fake_overlay();
        assert_eq!(
            read_key_overlay(&memory, &slots()).unwrap(),
            Some(vec![
                OverlayKey {
                    is_pressed: true,
                    presses: 10
                },
                OverlayKey {
                    is_pressed: false,
                    presses: 3
                },
                OverlayKey {
                    is_pressed: true,
                    presses: 0
                },
                OverlayKey {
                    is_pressed: false,
                    presses: 7
                },
            ])
        );
    }

    #[test]
    fn no_play_or_no_overlay_is_none() {
        let mut no_ruleset = fake_overlay();
        no_ruleset.put_u32(RULESET_SLOT, 0);
        assert_eq!(read_key_overlay(&no_ruleset, &slots()).unwrap(), None);

        let mut no_overlay = fake_overlay();
        no_overlay.put_u32(RULESET + RULESET_KEY_OVERLAY, 0);
        assert_eq!(read_key_overlay(&no_overlay, &slots()).unwrap(), None);

        let mut no_list = fake_overlay();
        no_list.put_u32(OVERLAY + OVERLAY_KEYS, 0);
        assert_eq!(read_key_overlay(&no_list, &slots()).unwrap(), None);
    }

    #[test]
    fn an_overlay_with_no_keys_is_an_empty_list() {
        let mut memory = fake_overlay();
        put_key_list(&mut memory, &[]);
        assert_eq!(
            read_key_overlay(&memory, &slots()).unwrap(),
            Some(Vec::new())
        );
    }

    #[test]
    fn more_than_32_keys_is_a_bad_read() {
        let mut memory = fake_overlay();
        memory.put_u32(LIST + 0xC, 33);
        assert!(matches!(
            read_key_overlay(&memory, &slots()),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn a_null_key_is_a_bad_read() {
        let mut memory = fake_overlay();
        put_key_list(&mut memory, &[0]);
        assert!(matches!(
            read_key_overlay(&memory, &slots()),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn a_missing_ruleset_signature_is_named() {
        let memory = fake_overlay();
        assert!(matches!(
            read_key_overlay(&memory, &Slots::default()),
            Err(Error::SignatureNotFound("ruleset"))
        ));
    }
}
