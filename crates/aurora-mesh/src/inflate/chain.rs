//! The symbol loop: one step per symbol, the same for a literal and for a usual match.
//!
//! What limits a Huffman decoder is the dependency from one symbol to the next (index, load, shift) and the mispredicted branches.
//!
//! * A step has no branch on what the table's entry is, one literal, two, or a whole match: all are "copy `more + 1` bytes from an
//!   address, then write one byte that counts or not", a literal's address being its own cell. The only branches are for the slow entries
//!   and for the matches that overlap themselves, rare enough to be predicted.
//! * Fetching the input is out of the dependency chain. Three views of the bits at the current position are kept, each a step older than
//!   the next one: `now` (at least 13 valid bits, enough for the index), `near` (at least 35, enough for a step's extra bits) and `far`
//!   (57, just loaded). A step shifts `near` into the next `now` and `far` into the next `near`; the load of the next `far`, 8 cycles or
//!   so behind the position, is never waited for. The chain is then an AND, a load and a shift: about 8 cycles for one or two symbols.

use super::bits::{PASS, early, load};
use super::canon::LENGTHS;
use super::codes::{ALONE, Codes, END, INLINE, INVALID, LONG, PAIR, STEP_MAX};
use super::copy;
use super::output::ROOM;

/// Steps between two looks at the limits.
const STEPS: usize = 4;
// Up to three steps, then a slow one (48 bits, 258 bytes), stay within what the limits leave: a load is 8 bytes, a copy goes less than
// 128 bytes too far.
const _: () = {
    let bits = (STEPS - 1) * STEP_MAX as usize + 48;
    assert!(bits.div_ceil(8) + 8 <= PASS && (STEPS - 1) * (INLINE + 1) + 258 + 128 <= ROOM);
};

/// Why the loop stopped. The position is then on a symbol's start, except for `Block` and `Corrupt` (after the end-of-block or invalid
/// code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stop {
    /// End-of-block code read.
    Block,
    /// The input position has passed `in_stop`.
    Input,
    /// The output position has passed `out_stop`.
    Output,
    Corrupt(&'static str),
}

pub(super) const NO_SYMBOL: &str = "invalid literal or length code";
pub(super) const NO_DISTANCE: &str = "invalid distance code";
pub(super) const TOO_FAR: &str = "distance before the start of the output";

/// What the loop reads and writes. The positions are up to date only between passes.
pub(super) struct State<'a> {
    pub codes: &'a Codes,
    pub input: *const u8,
    /// Bit position at `input`.
    pub pos: usize,
    pub in_stop: usize,
    pub out: *mut u8,
    /// Bytes written at `out`.
    pub at: usize,
    pub out_stop: usize,
    pub history: usize,
}

/// Decodes symbols until the end of the block or a limit.
///
/// # Safety
/// - `PASS` bytes are readable at `input` from the byte of any bit position up to `in_stop`;
/// - the first `at` bytes at `out` are initialised, and `out_stop + ROOM` bytes are writable there.
#[inline(never)]
pub(super) unsafe fn run(s: &mut State) -> Stop {
    // SAFETY: the caller's.
    unsafe { body(s, slow_portable) }
}

/// `run` with the shifts and the vectors of the processors that have AVX2 and BMI2.
///
/// # Safety
/// As `run`; AVX2, BMI1 and BMI2 are there.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1,bmi2")]
#[inline(never)]
pub(super) unsafe fn run_avx2(s: &mut State) -> Stop {
    // SAFETY: the caller's.
    unsafe { body(s, slow_avx2) }
}

/// The loop. `slow`: [`slow`], compiled for the same processor.
///
/// # Safety
/// As `run`; the processor has what `slow` needs.
#[inline(always)]
unsafe fn body(s: &mut State, slow: unsafe fn(&mut State, usize) -> Option<Stop>) -> Stop {
    let codes = s.codes;
    let (cells, used, first) = (codes.cells.as_ptr(), codes.used.as_ptr(), codes.first.as_ptr());
    let mask = codes.mask as u64;
    let (input, out, in_stop, out_stop) = (s.input, s.out, s.in_stop, s.out_stop);
    // The first symbol of the output: the loop would take a literal there for a match before the start.
    if s.at == 0
        // SAFETY: `run`'s promises.
        && let Some(stop) = unsafe { one(s, slow) }
    {
        return stop;
    }
    loop {
        let (mut p, mut o) = (s.pos, s.at);
        if p > in_stop {
            return Stop::Input;
        }
        // SAFETY: `p <= in_stop`.
        let mut far = unsafe { load(input, p) };
        let (mut near, mut now) = (far, far);
        let entry = 'pass: loop {
            if p > in_stop {
                (s.pos, s.at) = (p, o);
                return Stop::Input;
            }
            if o > out_stop {
                (s.pos, s.at) = (p, o);
                return Stop::Output;
            }
            for _ in 0..STEPS {
                let i = (now & mask) as usize;
                // SAFETY: the index is masked to the table's size.
                let (cell, used, first) = unsafe { (*cells.add(i), *used.add(i) as u32 & 63, *first.add(i) as u32) };
                let bits = near & ((1 << used) - 1);
                now = early(near >> used);
                near = early(far >> used);
                p += used as usize;
                // SAFETY: a pass starts at `in_stop` at most and a step uses 22 bits at most.
                far = early(unsafe { load(input, p) });
                let more = (cell >> 8 & 63) as usize;
                // The distance - 1; 0 for a literal.
                let back = (cell >> 16) as usize + (bits >> (cell & 63)) as usize;
                let back = std::hint::select_unpredictable(more == 0, 0, back);
                if back < more || back >= o.min(s.history) {
                    break 'pass i;
                }
                // SAFETY: a literal is read in its cell (the table has room after its last cell); a match starts at `back < o` before the
                // end, so in the output. 32 bytes are readable and writable there (`ROOM`). The bits of a second code are an index
                // (`Codes::first`).
                unsafe {
                    let literal = cells.add(i).cast::<u8>().add(if cfg!(target_endian = "little") { 2 } else { 1 });
                    let from = std::hint::select_unpredictable(more == 0, literal, out.add(o).sub(back + 1).cast_const());
                    copy::block::<32>(from, out.add(o));
                    o += more + 1;
                    *out.add(o) = (*cells.add((bits >> (first & 63)) as usize) >> 16) as u8;
                }
                o += (first >> 6) as usize;
            }
        };
        (s.pos, s.at) = (p, o);
        // SAFETY: the caller's promises, `ROOM` counting for one slow step.
        if let Some(stop) = unsafe { slow(s, entry) } {
            return stop;
        }
    }
}

/// Decodes one symbol.
///
/// # Safety
/// As `run`; the CPU has what `slow` needs.
#[inline(always)]
pub(super) unsafe fn one(s: &mut State, slow: unsafe fn(&mut State, usize) -> Option<Stop>) -> Option<Stop> {
    if s.pos > s.in_stop {
        return Some(Stop::Input);
    }
    // SAFETY: `pos <= in_stop`; `run`'s promises.
    unsafe {
        let entry = load(s.input, s.pos) as usize & s.codes.mask;
        s.pos += s.codes.used[entry] as usize;
        slow(s, entry)
    }
}

/// `slow`, out of the way of the loop.
///
/// # Safety
/// As `slow`.
#[cold]
#[inline(never)]
pub(super) unsafe fn slow_portable(s: &mut State, entry: usize) -> Option<Stop> {
    // SAFETY: the caller's promise.
    unsafe { slow(s, entry) }
}

/// `slow` with the loop's instructions: without them, SSE code would run with the upper halves of the vector registers in use.
///
/// # Safety
/// As `slow`; AVX2, BMI1 and BMI2 are there.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1,bmi2")]
#[cold]
#[inline(never)]
unsafe fn slow_avx2(s: &mut State, entry: usize) -> Option<Stop> {
    // SAFETY: the caller's promise.
    unsafe { slow(s, entry) }
}

/// The steps the loop does not do itself. The position is after the bits of the table's entry.
///
/// # Safety
/// As `run`, with room for one match after the output position.
#[inline(always)]
unsafe fn slow(s: &mut State, entry: usize) -> Option<Stop> {
    let (codes, out) = (s.codes, s.out);
    let (cell, used, first) = (codes.cells[entry], codes.used[entry] as usize & 63, codes.first[entry]);
    s.pos -= used;
    // SAFETY: the pass started at `in_stop` at most.
    let bits = unsafe { load(s.input, s.pos) };
    if used > 0 {
        let more = (cell >> 8 & 63) as usize;
        if more == 0 {
            // A literal at the very start of the output; the second one is left for the next step.
            // SAFETY: room after `at`.
            unsafe { *out.add(s.at) = (cell >> 16) as u8 };
            s.at += 1;
            s.pos += if first == ALONE { used } else { (first - PAIR) as usize };
            return None;
        }
        // A match that overlaps itself, or too far.
        s.pos += used;
        let back = (cell >> 16) as usize + ((bits & ((1 << used) - 1)) >> (cell & 63)) as usize;
        return s.repeat(back, more + 1);
    }

    let (mut kind, mut n) = (cell >> 16, cell & 63);
    if kind == LONG {
        let Some((symbol, len)) = codes.main_order.find(bits, codes.bits) else {
            s.pos += 1;
            return Some(Stop::Corrupt(NO_SYMBOL));
        };
        n = len;
        if symbol < 256 {
            // SAFETY: room after `at`.
            unsafe { *out.add(s.at) = symbol as u8 };
            s.at += 1;
            s.pos += n as usize;
            return None;
        }
        kind = if symbol == 256 { END } else { symbol - 257 };
    }
    if kind >= 29 {
        s.pos += n as usize;
        return Some(if kind == END { Stop::Block } else { Stop::Corrupt(NO_SYMBOL) });
    }

    // Length symbol, extra bits, distance symbol, extra bits: at most 15 + 5 + 15 + 13 = 48 of the 57 bits.
    let (base, extra) = LENGTHS[kind as usize];
    let len = base as usize + (bits >> n) as usize % (1 << extra);
    let n = n + extra as u32;
    let bits = bits >> n;
    s.pos += n as usize;
    let mut d = codes.dist[bits as usize & codes.dist_mask];
    if d & 63 == 0 {
        let found = if d >> 16 == INVALID {
            None
        } else {
            codes.dist_order.find(bits, codes.dist_bits)
        };
        let Some((symbol, len)) = found else {
            s.pos += if std::ptr::eq(codes, &super::codes::FIXED) { 5 } else { 1 };
            return Some(Stop::Corrupt(NO_DISTANCE));
        };
        d = super::codes::dist_cell(symbol, len);
    }
    s.pos += (d & 63) as usize;
    let back = (d >> 16) as usize + ((bits & ((1 << (d & 63)) - 1)) >> (d >> 8 & 63)) as usize;
    s.repeat(back, len)
}

impl State<'_> {
    /// A match of `len` bytes at distance `back + 1`.
    #[inline(always)]
    fn repeat(&mut self, back: usize, len: usize) -> Option<Stop> {
        if back >= self.at.min(self.history) {
            return Some(Stop::Corrupt(TOO_FAR));
        }
        // SAFETY: `back < at`, and `ROOM` holds the longest match and 64 bytes after the pass's other steps.
        unsafe { copy::copy_match(self.out, self.at, back + 1, len) };
        self.at += len;
        None
    }
}
