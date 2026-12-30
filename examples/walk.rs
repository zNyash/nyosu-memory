//! Walks the path to the beatmap's file name in a fake osu!, printing every read.
//!
//! Run it with: `cargo run --example walk --features fake`
//!
//! The memory is laid out like the real game: a signature in the code, a slot address just
//! before it, two pointer hops, then a .NET string. Only the addresses are made up.

use std::io;

use nyosu_memory::process::fake::FakeMemory;
use nyosu_memory::process::read_u32;
use nyosu_memory::scan::{Pattern, find_patterns};
use nyosu_memory::{ProcessMemory, Region};

// Where things live in this fake osu!. In the real game they move on every launch.
const CODE_START: u64 = 0x0A3C_1000;
const SLOT: u64 = 0x0A3C_1228; // holds the address of "the current beatmap" holder
const HOLDER: u64 = 0x0612_0040; // holds the address of the beatmap object
const BEATMAP: u64 = 0x0230_8000; // the beatmap object itself
const FILE_NAME_STRING: u64 = 0x0231_5500; // the .NET string with the file name

// Fixed distances, found once by a person (tosu's values).
const SLOT_BEFORE_MATCH: u64 = 0xC; // 12
const FILE_NAME_FIELD: u64 = 0x90; // 144
const STRING_LENGTH: u64 = 0x4; // 4
const STRING_TEXT: u64 = 0x8; // 8

const FILE_NAME: &str = "Camellia - Exit This Earth's Atomosphere (Rinzler) [Evolution].osu";

fn main() -> io::Result<()> {
    let memory = LoggingMemory {
        inner: build_fake_osu(),
    };

    step("1. Search the code for the beatmap signature F8 01 74 04 83 65");
    let signature = Pattern::parse("F8 01 74 04 83 65").expect("the pattern text is valid");
    let matches = find_patterns(&memory, &[&signature], 24, 1 << 32)?;
    let Some(&match_address) = matches[0].first() else {
        println!("   not found");
        return Ok(());
    };
    println!("   found at {}", hex(match_address));

    step("2. The slot sits 12 bytes (0xC) before the match");
    let slot = match_address - SLOT_BEFORE_MATCH;
    println!("   {} - 12 = {}", hex(match_address), hex(slot));

    step("3. Hop 1: read the slot. Its 4 bytes are an address");
    let holder = read_u32(&memory, slot)? as u64;

    step("4. Hop 2: read that address. Its 4 bytes are the beatmap object's address");
    let beatmap = read_u32(&memory, holder)? as u64;

    step("5. The file name field is 144 bytes (0x90) into the beatmap object");
    let field = beatmap + FILE_NAME_FIELD;
    println!("   {} + 144 = {}", hex(beatmap), hex(field));
    let string = read_u32(&memory, field)? as u64;
    println!("   so the string object is at {}", hex(string));

    step("6. The string's length is 4 bytes in");
    let length = read_u32(&memory, string + STRING_LENGTH)?;
    println!("   {length} letters, 2 bytes each (UTF-16)");

    step("7. The letters start 8 bytes in");
    let mut text = vec![0u8; length as usize * 2];
    memory.read(string + STRING_TEXT, &mut text)?;
    println!("   \"{}\"", decode_utf16(&text));
    Ok(())
}

/// Wraps any memory and prints every read: one more type keeping the `ProcessMemory` promise.
struct LoggingMemory<M: ProcessMemory> {
    inner: M,
}

impl<M: ProcessMemory> ProcessMemory for LoggingMemory<M> {
    fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
        let result = self.inner.read(address, buffer);
        let shown = describe_bytes(buffer, &result);
        println!("   read {:>4} bytes at {} → {shown}", buffer.len(), hex(address));
        result
    }

    fn regions(&self) -> io::Result<Vec<Region>> {
        let regions = self.inner.regions()?;
        println!("   osu! has {} regions:", regions.len());
        for region in &regions {
            println!("     {} .. {}", hex(region.start), hex(region.end));
        }
        Ok(regions)
    }

    fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }
}

fn describe_bytes(buffer: &[u8], result: &io::Result<()>) -> String {
    if result.is_err() {
        return "could not read".to_string();
    }
    if buffer.len() > 16 {
        return "(too many to show)".to_string();
    }
    let bytes: Vec<String> = buffer.iter().map(|byte| format!("{byte:02X}")).collect();
    let mut shown = bytes.join(" ");
    if buffer.len() == 4 {
        let number = u32::from_le_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]);
        shown.push_str(&format!("  (little-endian: {} = {number})", hex(number as u64)));
    }
    shown
}

/// Builds memory shaped like osu!'s: code with the signature, the holder, the object, the string.
fn build_fake_osu() -> FakeMemory {
    let mut memory = FakeMemory::new();

    // Some unrelated memory first, so the search has something to walk past.
    memory.put(0x0040_0000, &[0x4D, 0x5A, 0x90, 0x00, 0x03, 0x00, 0x00, 0x00]);

    // The code. The 4 bytes at SLOT are the end of an instruction that uses the slot's address,
    // then more instructions, then the signature 12 bytes after SLOT.
    let mut code = vec![0xCCu8; 0x300]; // 0xCC is filler
    let slot_offset = (SLOT - CODE_START) as usize;
    code[slot_offset - 1] = 0xA1; // "mov eax, [address]" starts here...
    code[slot_offset..slot_offset + 4].copy_from_slice(&(HOLDER as u32).to_le_bytes()); // ...this is the address
    code[slot_offset + 4..slot_offset + 12].copy_from_slice(&[0x85, 0xC0, 0x74, 0x0A, 0x8B, 0x40, 0x10, 0x83]);
    code[slot_offset + 12..slot_offset + 18].copy_from_slice(&[0xF8, 0x01, 0x74, 0x04, 0x83, 0x65]);
    memory.put(CODE_START, &code);

    // The holder: 4 bytes pointing at the beatmap object.
    memory.put_u32(HOLDER, BEATMAP as u32);

    // The beatmap object: 0x120 (288) bytes of fields; we fill in the file name's.
    let mut object = vec![0u8; 0x120];
    let field = FILE_NAME_FIELD as usize;
    object[field..field + 4].copy_from_slice(&(FILE_NAME_STRING as u32).to_le_bytes());
    memory.put(BEATMAP, &object);

    // The .NET string: a type pointer, the length, then the letters in UTF-16.
    memory.put(FILE_NAME_STRING, &dotnet_string(FILE_NAME));

    memory
}

fn dotnet_string(text: &str) -> Vec<u8> {
    let letters: Vec<u16> = text.encode_utf16().collect();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x7900_1234u32.to_le_bytes()); // the type pointer (unused here)
    bytes.extend_from_slice(&(letters.len() as u32).to_le_bytes());
    for letter in letters {
        bytes.extend_from_slice(&letter.to_le_bytes());
    }
    bytes
}

fn decode_utf16(bytes: &[u8]) -> String {
    let (pairs, _) = bytes.as_chunks::<2>();
    let letters: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    String::from_utf16_lossy(&letters)
}

fn step(title: &str) {
    println!("\n{title}");
}

fn hex(value: u64) -> String {
    format!("0x{:04X}_{:04X}", value >> 16, value & 0xFFFF)
}
