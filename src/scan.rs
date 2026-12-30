//! Finding signatures: byte patterns with `??` for "any byte".

use std::fmt;
use std::io;

use crate::process::ProcessMemory;

/// How much memory is read at once while searching: 1 MiB (1,048,576 bytes).
const CHUNK_SIZE: usize = 1 << 20;

/// A signature like `F8 01 74 04 83 65`, where `??` matches any byte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    /// One entry per byte: `Some(byte)` must match exactly, `None` is a `??`.
    bytes: Vec<Option<u8>>,
}

/// Why a pattern's text couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternError {
    Empty,
    NotAByte(String),
}

impl fmt::Display for PatternError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatternError::Empty => write!(formatter, "the pattern is empty"),
            PatternError::NotAByte(word) => {
                write!(formatter, "`{word}` is not a byte like `F8` or a `??`")
            }
        }
    }
}

impl std::error::Error for PatternError {}

impl Pattern {
    /// Reads space-separated bytes in hex, like `"F8 ?? 74"`.
    pub fn parse(text: &str) -> Result<Pattern, PatternError> {
        let mut bytes = Vec::new();
        for word in text.split_whitespace() {
            bytes.push(parse_one_byte(word)?);
        }
        if bytes.is_empty() {
            return Err(PatternError::Empty);
        }
        Ok(Pattern { bytes })
    }

    /// How many bytes the pattern covers.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Always false: `parse` refuses empty patterns.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Whether the pattern matches `memory` starting at `position`.
    fn matches_at(&self, memory: &[u8], position: usize) -> bool {
        // This is here because I'm dumb and I'll forget this Rust thing eventually lol.
        // `..` runs after the `+`, so it's `position .. (position + len)`, a start and an end.
        // Position 4 with a 3 byte pattern is 4..7, so bytes 4, 5 and 6 (7 isn't included).
        // `get` needs both numbers, like asking for "pages 4 to 7" and not just "page 7".
        let Some(window) = memory.get(position..position + self.len()) else {
            return false; // the pattern would run past the end
        };
        for (actual, expected) in window.iter().zip(&self.bytes) {
            if let Some(expected) = expected
                && actual != expected
            {
                return false;
            }
        }
        true
    }
}

/// `"F8"` becomes `Some(0xF8)`, `"??"` becomes `None`.
fn parse_one_byte(word: &str) -> Result<Option<u8>, PatternError> {
    if word == "??" {
        return Ok(None);
    }
    if word.len() != 2 {
        return Err(PatternError::NotAByte(word.to_string()));
    }
    match u8::from_str_radix(word, 16) {
        Ok(byte) => Ok(Some(byte)),
        Err(_) => Err(PatternError::NotAByte(word.to_string())),
    }
}

/// Searches every readable region below `below` for all `patterns` in one pass.
///
/// Returns one list per pattern, in the same order, each in address order and at most
/// `max_matches` long. A region that can't be read is skipped.
pub fn find_patterns(
    memory: &impl ProcessMemory,
    patterns: &[&Pattern],
    max_matches: usize,
    below: u64,
) -> io::Result<Vec<Vec<u64>>> {
    find_patterns_in_chunks(memory, patterns, max_matches, below, CHUNK_SIZE)
}

/// `find_patterns` with the chunk size chosen by the caller, so tests can use tiny chunks.
fn find_patterns_in_chunks(
    memory: &impl ProcessMemory,
    patterns: &[&Pattern],
    max_matches: usize,
    below: u64,
    chunk_size: usize,
) -> io::Result<Vec<Vec<u64>>> {
    let mut matches = vec![Vec::new(); patterns.len()];
    for region in memory.regions()? {
        if !region.readable || region.start >= below {
            continue;
        }
        let end = region.end.min(below);
        search_region(memory, region.start, end, patterns, max_matches, chunk_size, &mut matches);
        if every_list_is_full(&matches, max_matches) {
            break;
        }
    }
    Ok(matches)
}

/// Reads `start..end` one chunk at a time and records every match.
///
/// Each read takes `chunk_size` bytes plus `longest pattern - 1` extra bytes, so a match that
/// starts near the end of one chunk is still read whole. Only matches that *start* inside the
/// chunk's own `chunk_size` bytes count; the rest are found by the next chunk, so nothing is
/// found twice.
fn search_region(
    memory: &impl ProcessMemory,
    start: u64,
    end: u64,
    patterns: &[&Pattern],
    max_matches: usize,
    chunk_size: usize,
    matches: &mut [Vec<u64>],
) {
    let overlap = longest_pattern(patterns).saturating_sub(1);
    let mut buffer = vec![0u8; chunk_size + overlap];
    let mut chunk_start = start;
    while chunk_start < end {
        let bytes_left = (end - chunk_start) as usize;
        let chunk = &mut buffer[..bytes_left.min(chunk_size + overlap)];
        if memory.read(chunk_start, chunk).is_err() {
            return; // unreadable: skip the rest of this region
        }
        let positions = chunk.len().min(chunk_size);
        for position in 0..positions {
            for (index, pattern) in patterns.iter().enumerate() {
                if matches[index].len() < max_matches && pattern.matches_at(chunk, position) {
                    matches[index].push(chunk_start + position as u64);
                }
            }
        }
        chunk_start += chunk_size as u64;
    }
}

fn longest_pattern(patterns: &[&Pattern]) -> usize {
    patterns.iter().map(|pattern| pattern.len()).max().unwrap_or(0)
}

fn every_list_is_full(matches: &[Vec<u64>], max_matches: usize) -> bool {
    matches.iter().all(|list| list.len() >= max_matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;

    const BELOW_4_GB: u64 = 1 << 32;

    #[test]
    fn parse_reads_bytes_and_wildcards() {
        let pattern = Pattern::parse("F8 ?? 74").unwrap();
        assert_eq!(pattern.len(), 3);
    }

    #[test]
    fn parse_rejects_bad_text() {
        assert!(Pattern::parse("").is_err());
        assert!(Pattern::parse("ZZ").is_err());
        assert!(Pattern::parse("F").is_err());
    }

    #[test]
    fn finds_a_pattern_with_a_wildcard() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0x00, 0xF8, 0xAA, 0x74]);
        let pattern = Pattern::parse("F8 ?? 74").unwrap();

        let matches = find_patterns(&memory, &[&pattern], 10, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![vec![0x1001]]);
    }

    #[test]
    fn finds_a_match_that_crosses_a_chunk_boundary() {
        let mut memory = FakeMemory::new();
        // 16 bytes; the pattern sits at bytes 6 to 9, so chunks of 8 cut it in half.
        let mut bytes = [0u8; 16];
        bytes[6..10].copy_from_slice(&[0xF8, 0x01, 0x74, 0x04]);
        memory.put(0x1000, &bytes);
        let pattern = Pattern::parse("F8 01 74 04").unwrap();

        let matches = find_patterns_in_chunks(&memory, &[&pattern], 10, BELOW_4_GB, 8).unwrap();

        assert_eq!(matches, vec![vec![0x1006]]);
    }

    #[test]
    fn stops_at_max_matches() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0xF8, 0x01, 0xF8, 0x01, 0xF8, 0x01, 0xF8, 0x01, 0xF8, 0x01]);
        let pattern = Pattern::parse("F8 01").unwrap();

        let matches = find_patterns(&memory, &[&pattern], 2, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![vec![0x1000, 0x1002]]);
    }

    #[test]
    fn ignores_regions_above_the_limit() {
        let mut memory = FakeMemory::new();
        memory.put(0x1_0000_0000, &[0xF8, 0x01, 0x74]);
        let pattern = Pattern::parse("F8 01 74").unwrap();

        let matches = find_patterns(&memory, &[&pattern], 10, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![Vec::<u64>::new()]);
    }

    #[test]
    fn searches_several_patterns_in_one_pass() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0xAA, 0xBB, 0x00, 0xCC, 0xDD]);
        let first = Pattern::parse("CC DD").unwrap();
        let second = Pattern::parse("AA BB").unwrap();

        let matches = find_patterns(&memory, &[&first, &second], 10, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![vec![0x1003], vec![0x1000]]);
    }
}
