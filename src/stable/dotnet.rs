//! The two building blocks every osu! value uses: following a pointer and reading a .NET string.

use crate::error::Error;
use crate::process::{ProcessMemory, read_u32};

/// A .NET string object: `[type pointer][length][letters...]`
const STRING_LENGTH: u64 = 0x4; // 4
const STRING_LETTERS: u64 = 0x8; // 8

/// No file name or folder is anywhere near this long. Longer means we're reading garbage.
const MAX_LETTERS: u32 = 512;

/// Reads 4 bytes and treats them as an address.
/// 0 means "nothing there yet", usually because osu! is still loading.
pub(crate) fn read_pointer(memory: &impl ProcessMemory, address: u64) -> Result<u64, Error> {
    let pointer = read_u32(memory, address)?;
    if pointer == 0 {
        return Err(Error::BadRead("null pointer"));
    }
    Ok(pointer as u64)
}

/// Reads the string a field points to. The field holds a pointer, not the text itself:
///
/// ```text
/// field ──▶ string object: [type][length][l e t t e r s]
///                                 +4      +8
/// ```
pub(crate) fn read_dotnet_string(memory: &impl ProcessMemory, field: u64) -> Result<String, Error> {
    let string = read_pointer(memory, field)?;
    let length = read_u32(memory, string + STRING_LENGTH)?;
    // Check before making the buffer, or garbage like 5,000,000 would make us grab 10 MB for nothing
    if length > MAX_LETTERS {
        return Err(Error::BadRead("string too long"));
    }
    let mut bytes = vec![0u8; length as usize * 2]; // UTF-16 = 2 bytes per letter
    memory.read(string + STRING_LETTERS, &mut bytes)?;
    decode_utf16(&bytes)
}

/// `61 00 62 00` becomes "ab": each pair of bytes is one letter, smallest byte first.
fn decode_utf16(bytes: &[u8]) -> Result<String, Error> {
    // Cuts the bytes into pairs: [61, 00, 62, 00] → [[61, 00], [62, 00]]. `::<2>` is the pair size
    // (the turbofish lol). It also gives back a leftover byte if the count is odd; `_` ignores it.
    let (pairs, _) = bytes.as_chunks::<2>();
    let letters: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    String::from_utf16(&letters).map_err(|_| Error::BadRead("broken UTF-16 in a string"))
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
}
