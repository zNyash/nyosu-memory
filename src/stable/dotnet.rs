//! The building blocks every osu! value uses: following a pointer, reading a .NET string and
//! reading a .NET list.

use crate::error::Error;
use crate::process::{ProcessMemory, i32_at, read_block, read_i32, read_u32, u32_at};

/// A .NET string object: `[type pointer][length][letters...]`
const STRING_LENGTH: u64 = 0x4; // 4
const STRING_LETTERS: u64 = 0x8; // 8

/// No file name or folder is anywhere near this long. Longer means we're reading garbage.
const MAX_LETTERS: u32 = 512;

/// A .NET `List<T>` object: the items array pointer and the item count.
const LIST_ITEMS: u64 = 0x4; // 4
const LIST_COUNT: u64 = 0xC; // 12
const LIST_HEADER_SIZE: usize = 0x10; // 16

/// The array behind a list: its length (how many it can hold) and then the items.
const ARRAY_CAPACITY: u64 = 0x4; // 4
const ARRAY_ITEMS: u64 = 0x8; // 8

/// Reads 4 bytes and treats them as an address.
/// 0 means "nothing there yet", usually because osu! is still loading.
pub(crate) fn read_pointer(memory: &impl ProcessMemory, address: u64) -> Result<u64, Error> {
    let pointer = read_u32(memory, address)?;
    if pointer == 0 {
        return Err(Error::BadRead("null pointer"));
    }
    Ok(pointer as u64)
}

/// Like `read_pointer`, but a null pointer is `None` instead of an error. Use it where osu! can
/// legitimately have nothing there, like the gameplay object before a play starts.
pub(crate) fn read_pointer_or_none(
    memory: &impl ProcessMemory,
    address: u64,
) -> Result<Option<u64>, Error> {
    let pointer = read_u32(memory, address)?;
    if pointer == 0 {
        return Ok(None);
    }
    Ok(Some(pointer as u64))
}

/// Reads the string a field points to. The field holds a pointer, not the text itself:
///
/// ```text
/// field ──▶ string object: [type][length][l e t t e r s]
///                                 +4      +8
/// ```
pub(crate) fn read_dotnet_string(memory: &impl ProcessMemory, field: u64) -> Result<String, Error> {
    let string = read_pointer(memory, field)?;
    read_string_at(memory, string)
}

/// Reads the string object at `string`, the address a pointer holds.
pub(crate) fn read_string_at(memory: &impl ProcessMemory, string: u64) -> Result<String, Error> {
    let length = read_u32(memory, string + STRING_LENGTH)?;
    // Check before making the buffer, or garbage like 5,000,000 would make us grab 10 MB for nothing
    if length > MAX_LETTERS {
        return Err(Error::BadRead("string too long"));
    }
    let mut bytes = vec![0u8; length as usize * 2]; // UTF-16 = 2 bytes per letter
    memory.read(string + STRING_LETTERS, &mut bytes)?;
    decode_utf16(&bytes)
}

/// The string behind a pointer we already read from a block. A null pointer is empty text, since
/// osu! leaves some text fields null until they're filled in.
pub(crate) fn string_or_empty(memory: &impl ProcessMemory, pointer: u32) -> Result<String, Error> {
    if pointer == 0 {
        return Ok(String::new());
    }
    read_string_at(memory, pointer as u64)
}

/// `61 00 62 00` becomes "ab": each pair of bytes is one letter, smallest byte first.
fn decode_utf16(bytes: &[u8]) -> Result<String, Error> {
    // Cuts the bytes into pairs: [61, 00, 62, 00] → [[61, 00], [62, 00]]. `::<2>` is the pair size
    // (the turbofish lol). It also gives back a leftover byte if the count is odd; `_` ignores it.
    let (pairs, _) = bytes.as_chunks::<2>();
    let letters: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    String::from_utf16(&letters).map_err(|_| Error::BadRead("broken UTF-16 in a string"))
}

/// A .NET `List<T>` of 4-byte items (pointers or i32 numbers), already checked to make sense.
pub(crate) struct List {
    /// The array the items live in.
    items: u64,
    /// How many items the list holds.
    count: usize,
}

impl List {
    /// The address of item `index` in the array (the array's own length comes first).
    fn item_address(&self, index: usize) -> u64 {
        self.items + ARRAY_ITEMS + index as u64 * 4
    }

    /// How many items the list holds.
    pub(crate) fn count(&self) -> usize {
        self.count
    }

    /// Reads the items from index `from` on, in one read. Each item comes back as its 4 bytes as
    /// a number: a pointer, or an i32 once cast. `from` past the end gives nothing.
    pub(crate) fn read_items(
        &self,
        memory: &impl ProcessMemory,
        from: usize,
    ) -> Result<Vec<u32>, Error> {
        if from >= self.count {
            return Ok(Vec::new());
        }
        let mut bytes = vec![0u8; (self.count - from) * 4];
        memory.read(self.item_address(from), &mut bytes)?;
        let (words, _) = bytes.as_chunks::<4>();
        Ok(words.iter().map(|word| u32::from_le_bytes(*word)).collect())
    }
}

/// Reads the `List<T>` object at `list`. `max_count` is the most items it can sensibly hold; more
/// is garbage. A count that doesn't fit its array is garbage too.
pub(crate) fn read_list(
    memory: &impl ProcessMemory,
    list: u64,
    max_count: usize,
) -> Result<List, Error> {
    let header = read_block::<LIST_HEADER_SIZE>(memory, list)?;
    let items = u32_at(&header, LIST_ITEMS) as u64;
    let count = checked_count(i32_at(&header, LIST_COUNT), max_count)?;
    if count == 0 {
        return Ok(List { items, count });
    }
    if items == 0 {
        return Err(Error::BadRead("list has items but no array"));
    }
    let capacity = read_i32(memory, items + ARRAY_CAPACITY)?;
    let fits = usize::try_from(capacity).is_ok_and(|capacity| count <= capacity);
    if !fits {
        return Err(Error::BadRead("list has more items than its array holds"));
    }
    Ok(List { items, count })
}

/// Turns a count read from osu! into a `usize`, or says it's garbage if it's negative or too big.
fn checked_count(count: i32, max_count: usize) -> Result<usize, Error> {
    let Ok(count) = usize::try_from(count) else {
        return Err(Error::BadRead("list count is negative"));
    };
    if count > max_count {
        return Err(Error::BadRead("list count makes no sense"));
    }
    Ok(count)
}

/// Test helper: writes `text` at `at` the way .NET lays out a string (length at +4, letters at +8).
#[cfg(test)]
pub(crate) fn put_dotnet_string(
    memory: &mut crate::process::fake::FakeMemory,
    at: u64,
    text: &str,
) {
    let letters: Vec<u16> = text.encode_utf16().collect();
    let mut bytes = vec![0u8; STRING_LETTERS as usize];
    bytes[STRING_LENGTH as usize..].copy_from_slice(&(letters.len() as u32).to_le_bytes());
    for letter in letters {
        bytes.extend_from_slice(&letter.to_le_bytes());
    }
    memory.put(at, &bytes);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;

    #[test]
    fn read_pointer_follows_four_bytes() {
        let mut memory = FakeMemory::new();
        memory.put_u32(0x10, 0x3000);
        assert_eq!(read_pointer(&memory, 0x10).unwrap(), 0x3000);
    }

    #[test]
    fn a_null_pointer_is_a_bad_read() {
        let mut memory = FakeMemory::new();
        memory.put_u32(0x10, 0);
        assert!(matches!(
            read_pointer(&memory, 0x10),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn a_null_pointer_or_none_is_none() {
        let mut memory = FakeMemory::new();
        memory.put_u32(0x10, 0);
        memory.put_u32(0x14, 0x3000);
        assert_eq!(read_pointer_or_none(&memory, 0x10).unwrap(), None);
        assert_eq!(read_pointer_or_none(&memory, 0x14).unwrap(), Some(0x3000));
    }

    #[test]
    fn reads_a_dotnet_string() {
        let mut memory = FakeMemory::new();
        memory.put_u32(0x10, 0x500); // the field points at the string object
        memory.put_u32(0x504, 2); // 2 letters
        memory.put(0x508, &[0x61, 0x00, 0x62, 0x00]); // "ab" in UTF-16
        assert_eq!(read_dotnet_string(&memory, 0x10).unwrap(), "ab");
    }

    #[test]
    fn a_string_longer_than_512_is_a_bad_read() {
        let mut memory = FakeMemory::new();
        memory.put_u32(0x10, 0x500);
        memory.put_u32(0x504, 5_000_000);
        assert!(matches!(
            read_dotnet_string(&memory, 0x10),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn an_empty_string_is_fine() {
        let mut memory = FakeMemory::new();
        memory.put_u32(0x10, 0x500);
        memory.put_u32(0x504, 0);
        assert_eq!(read_dotnet_string(&memory, 0x10).unwrap(), "");
    }

    #[test]
    fn a_null_text_field_reads_as_empty_text() {
        let memory = FakeMemory::new();
        assert_eq!(string_or_empty(&memory, 0).unwrap(), "");
    }

    #[test]
    fn a_text_field_that_is_set_reads_normally() {
        let mut memory = FakeMemory::new();
        put_dotnet_string(&mut memory, 0x500, "cd");
        memory.put_u32(0x10, 0x500);
        assert_eq!(read_dotnet_string(&memory, 0x10).unwrap(), "cd");
        assert_eq!(string_or_empty(&memory, 0x500).unwrap(), "cd");
    }

    /// Writes a `List<T>` at `list` with `items` in an array at `array`, which can hold `capacity`.
    fn put_list(memory: &mut FakeMemory, list: u64, array: u64, items: &[i32], capacity: i32) {
        memory.put(list, &[0u8; LIST_HEADER_SIZE]);
        memory.put_u32(list + LIST_ITEMS, array as u32);
        memory.put_u32(list + LIST_COUNT, items.len() as u32);
        memory.put_u32(array + ARRAY_CAPACITY, capacity as u32);
        for (index, item) in items.iter().enumerate() {
            memory.put_u32(array + ARRAY_ITEMS + index as u64 * 4, *item as u32);
        }
    }

    #[test]
    fn reads_the_items_of_a_list() {
        let mut memory = FakeMemory::new();
        put_list(&mut memory, 0x100, 0x200, &[10, 20, 30], 4);

        let list = read_list(&memory, 0x100, 100).unwrap();

        assert_eq!(list.read_items(&memory, 0).unwrap(), vec![10, 20, 30]);
    }

    #[test]
    fn an_empty_list_with_no_array_is_fine() {
        let mut memory = FakeMemory::new();
        memory.put(0x100, &[0u8; LIST_HEADER_SIZE]);
        memory.put_u32(0x100 + LIST_ITEMS, 0);
        memory.put_u32(0x100 + LIST_COUNT, 0);

        let list = read_list(&memory, 0x100, 100).unwrap();

        assert_eq!(list.read_items(&memory, 0).unwrap(), Vec::<u32>::new());
    }

    #[test]
    fn a_negative_or_too_big_count_is_a_bad_read() {
        for count in [-1, 101] {
            let mut memory = FakeMemory::new();
            put_list(&mut memory, 0x100, 0x200, &[], 200);
            memory.put_u32(0x100 + LIST_COUNT, count as u32);
            assert!(
                matches!(read_list(&memory, 0x100, 100), Err(Error::BadRead(_))),
                "count {count}"
            );
        }
    }

    #[test]
    fn a_count_above_the_array_capacity_is_a_bad_read() {
        let mut memory = FakeMemory::new();
        put_list(&mut memory, 0x100, 0x200, &[1, 2, 3], 2);
        assert!(matches!(
            read_list(&memory, 0x100, 100),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn items_with_no_array_is_a_bad_read() {
        let mut memory = FakeMemory::new();
        memory.put(0x100, &[0u8; LIST_HEADER_SIZE]);
        memory.put_u32(0x100 + LIST_ITEMS, 0);
        memory.put_u32(0x100 + LIST_COUNT, 2);
        assert!(matches!(
            read_list(&memory, 0x100, 100),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn reads_only_the_items_from_index_from_on() {
        let mut memory = FakeMemory::new();
        put_list(&mut memory, 0x100, 0x200, &[], 4);
        memory.put_u32(0x100 + LIST_COUNT, 3);
        // Only the header, then items 1 and 2. Item 0 isn't in memory, so reading it would fail.
        memory.put_u32(0x200 + ARRAY_CAPACITY, 4);
        memory.put(0x200 + ARRAY_ITEMS + 4, &[20, 0, 0, 0, 30, 0, 0, 0]);

        let list = read_list(&memory, 0x100, 100).unwrap();

        assert_eq!(list.read_items(&memory, 1).unwrap(), vec![20, 30]);
    }

    #[test]
    fn reading_from_past_the_end_gives_nothing_and_reads_nothing() {
        let mut memory = FakeMemory::new();
        put_list(&mut memory, 0x100, 0x200, &[10, 20], 4);

        let list = read_list(&memory, 0x100, 100).unwrap();

        assert_eq!(list.read_items(&memory, 2).unwrap(), Vec::<u32>::new());
        assert_eq!(list.read_items(&memory, 9).unwrap(), Vec::<u32>::new());
    }
}
