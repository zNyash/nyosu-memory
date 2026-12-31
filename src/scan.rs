//! Finding signatures: byte patterns with `??` for "any byte".

use std::fmt;
use std::io;
use std::ops::Range;

use memchr::memmem::Finder;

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

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// The longest stretch of bytes with no `??` in it, and how far into the pattern it starts.
    /// `"8B ?? 8B D7 39 ?? E8"` gives `Some((2, [8B, D7, 39]))`. On a tie the first one wins.
    fn longest_fixed_run(&self) -> Option<(usize, Vec<u8>)> {
        let mut longest: Option<(usize, Vec<u8>)> = None;
        let mut start = 0;
        for run in self.bytes.split(|byte| byte.is_none()) {
            let run_is_longer = match &longest {
                Some((_, longest_run)) => run.len() > longest_run.len(),
                None => !run.is_empty(),
            };
            if run_is_longer {
                longest = Some((start, run.iter().flatten().copied().collect()));
            }
            start += run.len() + 1; // skip past the run and the `??` after it
        }
        longest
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

/// One signature to look for, and how to tell that a match is the right one.
pub struct Search<'a> {
    pub pattern: &'a Pattern,
    /// Gets a match's address. `true` stops looking for this pattern.
    pub is_the_one: &'a dyn Fn(u64) -> bool,
}

/// One search while it's running: what it has found, and whether it needs to go on.
struct Hunt<'a> {
    pattern: &'a Pattern,
    /// Where the pattern's longest fixed run starts, and a searcher for it. `None` when the
    /// pattern is all `??`. Preparing it takes a moment, so it's done once, not once per chunk.
    run: Option<(usize, Finder<'static>)>,
    is_the_one: &'a dyn Fn(u64) -> bool,
    found: Vec<u64>,
    max_matches: usize,
    found_the_one: bool,
}

impl<'a> Hunt<'a> {
    fn new(search: &Search<'a>, max_matches: usize) -> Self {
        let run = search
            .pattern
            .longest_fixed_run()
            .map(|(run_at, bytes)| (run_at, Finder::new(&bytes).into_owned()));
        Self {
            pattern: search.pattern,
            run,
            is_the_one: search.is_the_one,
            found: Vec::new(),
            max_matches,
            found_the_one: false,
        }
    }

    fn is_done(&self) -> bool {
        self.found_the_one || self.found.len() >= self.max_matches
    }

    /// The first spot at or after `from` where the pattern could start: where its fixed run shows
    /// up. A pattern that is all `??` has no run, so every spot is one.
    fn next_candidate(&self, chunk: &[u8], from: usize, match_start_count: usize) -> Option<usize> {
        let Some((run_at, finder)) = &self.run else {
            return Some(from);
        };
        // The run of the last match that counts ends here.
        let search_end = (match_start_count + run_at + finder.needle().len() - 1).min(chunk.len());
        let rest = chunk.get(from + run_at..search_end)?;
        // `rest` starts at `from + run_at`, so moving `from` by the distance puts the pattern's
        // run right on the one we found.
        Some(from + finder.find(rest)?)
    }

    fn record(&mut self, address: u64) {
        self.found.push(address);
        self.found_the_one = (self.is_the_one)(address);
    }
}

/// Searches every readable region below `below_address` for all `searches` in one pass.
///
/// Returns one list per search, in the same order, each in address order. A list ends at the match
/// that is the one, or at `max_matches`. A region that can't be read is skipped.
pub fn find_patterns(
    memory: &impl ProcessMemory,
    searches: &[Search],
    max_matches: usize,
    below_address: u64,
) -> io::Result<Vec<Vec<u64>>> {
    find_patterns_in_chunks(memory, searches, max_matches, below_address, CHUNK_SIZE)
}

/// `find_patterns` with the chunk size chosen by the caller, so tests can use tiny chunks.
fn find_patterns_in_chunks(
    memory: &impl ProcessMemory,
    searches: &[Search],
    max_matches: usize,
    below_address: u64,
    chunk_size: usize,
) -> io::Result<Vec<Vec<u64>>> {
    let mut hunts: Vec<Hunt> = searches
        .iter()
        .map(|search| Hunt::new(search, max_matches))
        .collect();
    // One buffer for every region. It has `longest pattern - 1` extra bytes, see `search_region`.
    let overlap = longest_pattern(searches).saturating_sub(1);
    let mut buffer = vec![0u8; chunk_size + overlap];
    for region in memory.regions()? {
        if every_hunt_is_done(&hunts) {
            break;
        }
        if !region.readable || region.start >= below_address {
            continue;
        }
        let end = region.end.min(below_address);
        search_region(
            memory,
            region.start..end,
            &mut hunts,
            chunk_size,
            &mut buffer,
        );
    }
    Ok(hunts.into_iter().map(|hunt| hunt.found).collect())
}

/// Reads the `addresses` one chunk at a time and records every match.
///
/// Each read fills the `buffer`: `chunk_size` bytes plus `longest pattern - 1` extra bytes, so a
/// match that starts near the end of one chunk is still read whole. Only matches that *start*
/// inside the chunk's own `chunk_size` bytes count; the rest are found by the next chunk, so
/// nothing is found twice.
fn search_region(
    memory: &impl ProcessMemory,
    addresses: Range<u64>,
    hunts: &mut [Hunt],
    chunk_size: usize,
    buffer: &mut [u8],
) {
    let mut chunk_start = addresses.start;
    while chunk_start < addresses.end && !every_hunt_is_done(hunts) {
        let bytes_left = (addresses.end - chunk_start) as usize;
        let chunk_length = bytes_left.min(buffer.len());
        let chunk = &mut buffer[..chunk_length];
        // An unreadable chunk is skipped on its own, the rest of the region still gets searched.
        if memory.read(chunk_start, chunk).is_ok() {
            let match_start_count = chunk.len().min(chunk_size);
            for hunt in hunts.iter_mut() {
                find_in_chunk(hunt, chunk, match_start_count, chunk_start);
            }
        }
        chunk_start += chunk_size as u64;
    }
}

/// Records every match of the hunt's pattern that starts in `chunk[..match_start_count]`,
/// until the hunt is done.
///
/// Instead of trying the whole pattern at every byte, it jumps straight to the next spot holding
/// the pattern's longest fixed run and only checks the whole pattern there. Every other spot would
/// fail on that run anyway, so the matches are exactly the same, just found way faster.
fn find_in_chunk(hunt: &mut Hunt, chunk: &[u8], match_start_count: usize, chunk_start: u64) {
    let mut position = 0;
    while position < match_start_count && !hunt.is_done() {
        let Some(candidate) = hunt.next_candidate(chunk, position, match_start_count) else {
            return; // the run isn't anywhere in the rest of this chunk
        };
        if hunt.pattern.matches_at(chunk, candidate) {
            hunt.record(chunk_start + candidate as u64);
        }
        position = candidate + 1; // matches can overlap, so keep going from the very next byte
    }
}

fn longest_pattern(searches: &[Search]) -> usize {
    searches
        .iter()
        .map(|search| search.pattern.len())
        .max()
        .unwrap_or(0)
}

fn every_hunt_is_done(hunts: &[Hunt]) -> bool {
    hunts.iter().all(Hunt::is_done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Region;
    use crate::process::fake::FakeMemory;
    use std::cell::Cell;

    const BELOW_4_GB: u64 = 1 << 32;

    /// Searches where no match is ever "the one", so every match is wanted.
    fn keep_all<'a>(patterns: &[&'a Pattern]) -> Vec<Search<'a>> {
        patterns
            .iter()
            .map(|&pattern| Search {
                pattern,
                is_the_one: &|_| false,
            })
            .collect()
    }

    #[test]
    fn stops_a_pattern_at_the_one() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0xF8, 0x01, 0xF8, 0x01, 0xF8, 0x01]);
        let pattern = Pattern::parse("F8 01").unwrap();
        let search = Search {
            pattern: &pattern,
            is_the_one: &|address| address == 0x1002,
        };

        let matches = find_patterns(&memory, &[search], 10, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![vec![0x1000, 0x1002]]);
    }

    #[test]
    fn keeps_searching_past_a_match_that_is_not_the_one() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0xF8, 0x01]);
        memory.put(0x2000, &[0xF8, 0x01]);
        let pattern = Pattern::parse("F8 01").unwrap();
        let search = Search {
            pattern: &pattern,
            is_the_one: &|address| address == 0x2000,
        };

        let matches = find_patterns(&memory, &[search], 10, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![vec![0x1000, 0x2000]]);
    }

    /// Counts how many times memory is read.
    struct CountingReads {
        memory: FakeMemory,
        reads: Cell<u32>,
    }

    impl ProcessMemory for CountingReads {
        fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
            self.reads.set(self.reads.get() + 1);
            self.memory.read(address, buffer)
        }
        fn regions(&self) -> io::Result<Vec<Region>> {
            self.memory.regions()
        }
        fn is_alive(&self) -> bool {
            true
        }
    }

    #[test]
    fn stops_reading_once_every_pattern_is_done() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0xF8, 0x01]);
        memory.put(0x2000, &[0xF8, 0x01]);
        let memory = CountingReads {
            memory,
            reads: Cell::new(0),
        };
        let pattern = Pattern::parse("F8 01").unwrap();
        let search = Search {
            pattern: &pattern,
            is_the_one: &|_| true,
        };

        find_patterns(&memory, &[search], 10, BELOW_4_GB).unwrap();

        assert_eq!(memory.reads.get(), 1);
    }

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

        let matches = find_patterns(&memory, &keep_all(&[&pattern]), 10, BELOW_4_GB).unwrap();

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

        let matches =
            find_patterns_in_chunks(&memory, &keep_all(&[&pattern]), 10, BELOW_4_GB, 8).unwrap();

        assert_eq!(matches, vec![vec![0x1006]]);
    }

    #[test]
    fn stops_at_max_matches() {
        let mut memory = FakeMemory::new();
        memory.put(
            0x1000,
            &[0xF8, 0x01, 0xF8, 0x01, 0xF8, 0x01, 0xF8, 0x01, 0xF8, 0x01],
        );
        let pattern = Pattern::parse("F8 01").unwrap();

        let matches = find_patterns(&memory, &keep_all(&[&pattern]), 2, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![vec![0x1000, 0x1002]]);
    }

    #[test]
    fn ignores_regions_above_the_limit() {
        let mut memory = FakeMemory::new();
        memory.put(0x1_0000_0000, &[0xF8, 0x01, 0x74]);
        let pattern = Pattern::parse("F8 01 74").unwrap();

        let matches = find_patterns(&memory, &keep_all(&[&pattern]), 10, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![Vec::<u64>::new()]);
    }

    #[test]
    fn searches_several_patterns_in_one_pass() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0xAA, 0xBB, 0x00, 0xCC, 0xDD]);
        let first = Pattern::parse("CC DD").unwrap();
        let second = Pattern::parse("AA BB").unwrap();

        let matches =
            find_patterns(&memory, &keep_all(&[&first, &second]), 10, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![vec![0x1003], vec![0x1000]]);
    }

    #[test]
    fn longest_fixed_run_gives_where_it_starts_and_its_bytes() {
        let pattern = Pattern::parse("8B ?? 8B D7 39 ?? E8").unwrap();
        assert_eq!(
            pattern.longest_fixed_run(),
            Some((2, vec![0x8B, 0xD7, 0x39]))
        );
    }

    #[test]
    fn longest_fixed_run_takes_the_first_one_on_a_tie() {
        let pattern = Pattern::parse("?? F8 01 ?? 74 04").unwrap();
        assert_eq!(pattern.longest_fixed_run(), Some((1, vec![0xF8, 0x01])));
    }

    #[test]
    fn an_all_wildcard_pattern_has_no_fixed_run() {
        let pattern = Pattern::parse("?? ??").unwrap();
        assert_eq!(pattern.longest_fixed_run(), None);
    }

    #[test]
    fn finds_a_pattern_that_starts_with_a_wildcard_across_a_chunk_boundary() {
        let mut memory = FakeMemory::new();
        let mut bytes = [0u8; 16];
        bytes[6..10].copy_from_slice(&[0xAA, 0xF8, 0x01, 0x74]);
        memory.put(0x1000, &bytes);
        let pattern = Pattern::parse("?? F8 01 74").unwrap();

        let matches =
            find_patterns_in_chunks(&memory, &keep_all(&[&pattern]), 10, BELOW_4_GB, 8).unwrap();

        assert_eq!(matches, vec![vec![0x1006]]);
    }

    #[test]
    fn finds_matches_that_overlap() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0xF8, 0xF8, 0xF8]);
        let pattern = Pattern::parse("F8 F8").unwrap();

        let matches = find_patterns(&memory, &keep_all(&[&pattern]), 10, BELOW_4_GB).unwrap();

        assert_eq!(matches, vec![vec![0x1000, 0x1001]]);
    }

    #[test]
    fn finds_the_same_matches_as_checking_every_byte() {
        let bytes = noisy_bytes(5_000);
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &bytes);
        let patterns = [
            Pattern::parse("F8 ?? 74").unwrap(),
            Pattern::parse("?? 01").unwrap(),
            Pattern::parse("48 83 ?? 04").unwrap(),
        ];
        let pattern_refs: Vec<&Pattern> = patterns.iter().collect();

        let matches =
            find_patterns_in_chunks(&memory, &keep_all(&pattern_refs), 1_000, BELOW_4_GB, 64)
                .unwrap();

        let expected: Vec<Vec<u64>> = patterns
            .iter()
            .map(|pattern| every_byte_matches(&bytes, pattern, 0x1000))
            .collect();
        assert_eq!(matches, expected);
    }

    /// A `FakeMemory` that reports one big region, so there can be a hole in the middle of it.
    struct OneRegion {
        memory: FakeMemory,
        region: Region,
    }

    impl ProcessMemory for OneRegion {
        fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
            self.memory.read(address, buffer)
        }
        fn regions(&self) -> io::Result<Vec<Region>> {
            Ok(vec![self.region.clone()])
        }
        fn is_alive(&self) -> bool {
            true
        }
    }

    #[test]
    fn an_unreadable_chunk_only_skips_that_chunk() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0u8; 11]); // the first chunk of 8, plus the 3 overlap bytes
        // nothing from 0x100B to 0x100F, so reading the second chunk fails
        memory.put(0x1010, &[0x00, 0x00, 0xF8, 0x01, 0x74, 0x04, 0x00, 0x00]);
        let memory = OneRegion {
            memory,
            region: Region {
                start: 0x1000,
                end: 0x1018,
                readable: true,
            },
        };
        let pattern = Pattern::parse("F8 01 74 04").unwrap();

        let matches =
            find_patterns_in_chunks(&memory, &keep_all(&[&pattern]), 10, BELOW_4_GB, 8).unwrap();

        assert_eq!(matches, vec![vec![0x1012]]);
    }

    /// Bytes that look random but are the same every run, with few values so patterns show up often.
    fn noisy_bytes(count: usize) -> Vec<u8> {
        let mut state: u32 = 1;
        let values = [0xF8, 0x74, 0x01, 0x48, 0x83, 0x04, 0x00];
        (0..count)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                values[(state >> 16) as usize % values.len()]
            })
            .collect()
    }

    /// The slow, obvious way: try the pattern at every single byte.
    fn every_byte_matches(bytes: &[u8], pattern: &Pattern, base: u64) -> Vec<u64> {
        (0..bytes.len())
            .filter(|&position| pattern.matches_at(bytes, position))
            .map(|position| base + position as u64)
            .collect()
    }
}
