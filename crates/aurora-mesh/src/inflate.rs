//! A zlib (RFC 1950) and DEFLATE (RFC 1951) decompressor made for mesh sections: streams of a few hundred bytes to a few megabytes, whose
//! whole input is in memory.
//!
//! Two decoders share the container, the headers and the output. What is left of the input chooses, block by block:
//! - a short block goes through **one chain** (`chain`) whose steps decode one literal, two, or a whole match without a branch (`codes`);
//! - a long one through **eight lanes** (`lanes`) that start at guessed places of the block and fall on the true symbols after a few of
//!   them, with tables of their own (`steps`); their tokens then become bytes (`execute`), and `glue` joins two lanes that did not meet.
//!
//! These two are made for AVX2 and BMI2. `narrow` is another decoder, of one chain, for the processors that lack them: it takes all the
//! blocks where it has a loop of its own for the processor, and the short ones elsewhere.
//!
//! Around them: `bits`, the input; `lengths`, the header of a dynamic block; `canon`, the codes both kinds of tables are built from;
//! `output` and `copy`; `adler`, the checksum; `prefix`, the first bytes of a stream; `avx2`, what `canon` and `codes` do with vectors.
//!
//! Everything that uses instructions found at run time has a portable twin that gives the same bytes. Positions are counted in bits in a
//! `usize`: 64-bit systems only.

#[cfg(not(target_pointer_width = "64"))]
compile_error!("bit positions need a 64-bit usize");

mod adler;
#[cfg(target_arch = "x86_64")]
mod avx2;
mod bits;
mod canon;
mod chain;
mod codes;
mod copy;
mod execute;
mod glue;
mod lanes;
mod lengths;
mod narrow;
mod output;
mod prefix;
mod steps;

#[cfg(target_arch = "x86_64")]
use crate::cpu::{Path, path};
pub use adler::adler32;
use bits::{Tail, Window};
use chain::{State, Stop};
use codes::{Codes, FIXED, Plan};
use lanes::Lanes;
use output::Output;
use steps::{Start, Tables};

/// Why a stream was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No input at all.
    Empty,
    /// The input ends before the stream does.
    Truncated,
    /// More output than allowed.
    TooLarge,
    /// Not a valid stream.
    Corrupt(&'static str),
}

/// What `Inflater::zlib_prefix` found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefix {
    /// Bytes written.
    pub len: usize,
    /// The stream ended within the input and the output given, checksum included.
    pub finished: bool,
}

/// How the work is shared out. For the tests and the measures: the values change times, never results.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    /// Only what every processor of the architecture has.
    pub portable: bool,
    /// The decoder of the processors without AVX2, whatever this one has.
    pub narrow: bool,
    /// Input left from which it makes its larger tables, instead of its own limit.
    pub large_from: Option<usize>,
    /// Input left, in bytes, from which the lanes decode a dynamic block; `None` for what suits the processor.
    pub lanes_from: Option<usize>,
    /// Expected symbols under which the glue ends a block rather than one more run of the lanes.
    pub min_symbols: u32,
    /// Symbols given to a lane to synchronise.
    pub sync: u32,
    /// Most steps of a lane in one run.
    pub steps: usize,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            portable: false,
            narrow: false,
            large_from: None,
            lanes_from: None,
            min_symbols: 600,
            sync: 38,
            steps: lanes::MAX_STEPS,
        }
    }
}

/// The instructions the hot code may use.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cpu {
    Portable,
    /// Those of [`Path::Avx2`].
    #[cfg(target_arch = "x86_64")]
    Avx2,
}

impl Cpu {
    fn detect() -> Self {
        #[cfg(target_arch = "x86_64")]
        if path() == Path::Avx2 {
            return Cpu::Avx2;
        }
        Cpu::Portable
    }
}

/// A decompressor, to keep between streams: it holds the tables' and the lanes' memory.
pub struct Inflater {
    codes: Box<Codes>,
    lanes: Lanes,
    /// For the processors without AVX2.
    narrow: Option<narrow::Decoder>,
    tail: Box<Tail>,
    /// The output of `zlib_prefix`, with the room the copies need after it.
    prefix: Vec<u8>,
    cpu: Cpu,
    tuning: Tuning,
    lanes_from: usize,
}

impl Default for Inflater {
    fn default() -> Self {
        Self::new()
    }
}

impl Inflater {
    pub fn new() -> Self {
        Self::tuned(Tuning::default())
    }

    #[doc(hidden)]
    pub fn tuned(tuning: Tuning) -> Self {
        let cpu = if tuning.portable { Cpu::Portable } else { Cpu::detect() };
        // `portable` alone is for the tests of the twins of the other two decoders: in the product, `narrow` takes the place of the single
        // chain.
        let narrow =
            (tuning.narrow || !tuning.portable && cpu == Cpu::Portable).then(|| narrow::Decoder::new(!tuning.portable, tuning.large_from));
        Self {
            codes: Box::new(Codes::empty()),
            lanes: Lanes::default(),
            tail: Box::new(Tail::new()),
            prefix: Vec::new(),
            cpu,
            tuning,
            lanes_from: tuning.lanes_from.unwrap_or(match &narrow {
                None => lanes_from(cpu),
                // Measured on mesh sections, in plain Rust.
                Some(narrow) if narrow.leaves_long_blocks() => 1000,
                Some(_) => usize::MAX,
            }),
            narrow,
        }
    }

    /// Decompresses a zlib stream of at most `max_out` bytes. `out` is cleared, then filled; it is empty after an error. Bytes after the
    /// stream are ignored.
    pub fn zlib(&mut self, input: &[u8], max_out: usize, out: &mut Vec<u8>) -> Result<(), Error> {
        out.clear();
        let done = self.whole(input, max_out, out);
        if done.is_err() {
            out.clear();
        }
        done
    }

    fn whole(&mut self, input: &[u8], max_out: usize, v: &mut Vec<u8>) -> Result<(), Error> {
        header(input)?;
        let mut w = Window::new(input, 2, &mut self.tail);
        // Most sections grow less than four times.
        let mut out = Output::new(v, max_out, input.len().saturating_mul(4));
        let done = blocks(
            self.cpu,
            (&self.tuning, self.lanes_from),
            &mut self.narrow,
            &mut self.codes,
            &mut self.lanes,
            &mut w,
            &mut out,
        );
        let (end, past) = (w.byte(), w.overrun());
        let large = out.len > max_out;
        out.finish();
        match done {
            // Bits read past the end of the input are zeros of ours, which may have made the last bytes of this output.
            Err(e @ (Error::Truncated | Error::TooLarge)) if large && (past || e == Error::Truncated) => {
                v.clear();
                let start = self.zlib_start(input, max_out.saturating_add(1), v)?;
                return Err(if start.len > max_out { Error::TooLarge } else { Error::Truncated });
            }
            _ if large => return Err(Error::TooLarge),
            _ => done?,
        }
        match self.checksum_ends(input, end, v) {
            None => Err(Error::Truncated),
            Some(false) => Err(Error::Corrupt("checksum")),
            Some(true) => Ok(()),
        }
    }

    /// Decompresses the beginning of a zlib stream: `input` may be only its first bytes, and `out` is filled as far as both allow. Only
    /// the output wanted is worked out, but what follows it is read up to the next symbol that has something to write: an error there
    /// counts, and the stream may be found finished with `out` exactly full.
    pub fn zlib_prefix(&mut self, input: &[u8], out: &mut [u8]) -> Result<Prefix, Error> {
        let mut v = std::mem::take(&mut self.prefix);
        v.clear();
        let start = self.zlib_start(input, out.len(), &mut v);
        if start.is_ok() {
            out[..v.len()].copy_from_slice(&v);
        }
        self.prefix = v;
        start
    }

    /// `zlib_prefix` of at most `room` bytes, at the end of an empty `out`.
    fn zlib_start(&mut self, input: &[u8], room: usize, out: &mut Vec<u8>) -> Result<Prefix, Error> {
        match header(input) {
            Err(Error::Truncated) => return Ok(Prefix { len: 0, finished: false }),
            checked => checked?,
        }
        let mut w = Window::new(input, 2, &mut self.tail);
        let ended = match &mut self.narrow {
            Some(narrow) if w.history() == 32768 => narrow.first_bytes(&mut w, room, out),
            _ => prefix::first_bytes(self.cpu, &mut self.codes, &mut w, room, out),
        }?;
        let end = w.byte();
        let finished = match ended {
            false => false,
            true => match self.checksum_ends(input, end, out) {
                Some(false) => return Err(Error::Corrupt("checksum")),
                there => there.is_some(),
            },
        };
        Ok(Prefix { len: out.len(), finished })
    }
}

impl Inflater {
    /// Whether the four bytes at `at` are the checksum of `out`; `None` if the input ends before them.
    fn checksum_ends(&self, input: &[u8], at: usize, out: &[u8]) -> Option<bool> {
        let sum = input.get(at..)?.first_chunk::<4>()?;
        let found = match &self.narrow {
            Some(narrow) => narrow.checksum(out),
            None => adler::sum(out, self.cpu != Cpu::Portable),
        };
        Some(found == u32::from_be_bytes(*sum))
    }
}

impl Cpu {
    /// The symbol loop of the single chain, in a function of its own: it needs all the registers.
    ///
    /// # Safety
    /// As `chain::run`.
    unsafe fn run(self, s: &mut State) -> Stop {
        match self {
            // SAFETY: the instructions were detected; the rest is the caller's promise.
            #[cfg(target_arch = "x86_64")]
            Cpu::Avx2 => unsafe { chain::run_avx2(s) },
            // SAFETY: the caller's promise.
            Cpu::Portable => unsafe { chain::run(s) },
        }
    }

    /// The header of a dynamic block: see `lengths::read`.
    fn lengths(self, w: &mut Window, lens: &mut [u8; 512]) -> Result<usize, Error> {
        let literals = match self {
            // SAFETY: the instructions were detected.
            #[cfg(target_arch = "x86_64")]
            Cpu::Avx2 => unsafe { lengths_avx2(w, lens) },
            Cpu::Portable => lengths::read(w, lens),
        };
        let literals = literals.map_err(|why| corrupt(w, why))?;
        if w.overrun() { Err(Error::Truncated) } else { Ok(literals) }
    }

    /// The tables of the single chain for these code lengths.
    fn codes(self, codes: &mut Codes, lens: &[u8; 512], literals: usize, plan: Plan) -> Result<(), Error> {
        match self {
            // SAFETY: the instructions were detected.
            #[cfg(target_arch = "x86_64")]
            Cpu::Avx2 => unsafe { codes_avx2(codes, lens, literals, plan) },
            Cpu::Portable => codes_portable(codes, lens, literals, plan),
        }
        .map_err(Error::Corrupt)
    }

    /// The tables of the lanes for these code lengths.
    fn steps<'a>(self, tables: &'a mut Tables, lens: &[u8; 512], literals: usize) -> Result<Start<'a>, Error> {
        match self {
            // SAFETY: the instructions were detected.
            #[cfg(target_arch = "x86_64")]
            Cpu::Avx2 => unsafe { steps_avx2(tables, lens, literals) },
            Cpu::Portable => steps_portable(tables, lens, literals),
        }
        .map_err(Error::Corrupt)
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn lengths_avx2(w: &mut Window, lens: &mut [u8; 512]) -> Result<usize, &'static str> {
    lengths::read(w, lens)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn codes_avx2(codes: &mut Codes, lens: &[u8; 512], literals: usize, plan: Plan) -> Result<(), &'static str> {
    codes.build::<true>(lens, literals, plan)
}
#[inline(never)]
fn codes_portable(codes: &mut Codes, lens: &[u8; 512], literals: usize, plan: Plan) -> Result<(), &'static str> {
    codes.build::<false>(lens, literals, plan)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn steps_avx2<'a>(tables: &'a mut Tables, lens: &[u8; 512], literals: usize) -> Result<Start<'a>, &'static str> {
    tables.build::<true>(lens, literals)
}
#[inline(never)]
fn steps_portable<'a>(tables: &'a mut Tables, lens: &[u8; 512], literals: usize) -> Result<Start<'a>, &'static str> {
    tables.build::<false>(lens, literals)
}

/// Input left, in bytes, from which the lanes are the faster way for a dynamic block (measured on mesh sections, LODs and skins).
fn lanes_from(cpu: Cpu) -> usize {
    match cpu {
        #[cfg(target_arch = "x86_64")]
        Cpu::Avx2 => 1000,
        Cpu::Portable => 400,
    }
}

/// How to build the single chain's tables, from the input left in bytes, which is at most the block's: a short block does not repay a large
/// table. The limits were measured on mesh sections; without AVX2, second literals cost more to find than they save.
fn plan(cpu: Cpu, left: usize) -> Plan {
    match cpu {
        #[cfg(target_arch = "x86_64")]
        Cpu::Avx2 => Plan {
            bits: if left < 200 {
                9
            } else if left < 1000 {
                10
            } else if left < 4000 {
                11
            } else {
                12
            },
            pairs: left >= 200,
        },
        Cpu::Portable => Plan {
            bits: if left < 200 { 9 } else { 10 },
            pairs: false,
        },
    }
}

/// Checks the two bytes of the zlib header.
fn header(input: &[u8]) -> Result<(), Error> {
    let &[cmf, flg, ref rest @ ..] = input else {
        return Err(if input.is_empty() { Error::Empty } else { Error::Truncated });
    };
    if !(cmf as u32 * 256 + flg as u32).is_multiple_of(31) {
        Err(Error::Corrupt("zlib header check"))
    } else if cmf & 15 != 8 || cmf >> 4 > 7 {
        Err(Error::Corrupt("compression method or window size"))
    } else if flg & 32 == 0 {
        Ok(())
    } else if rest.len() < 4 {
        // The reference asks for the dictionary once it has read its name.
        Err(Error::Truncated)
    } else {
        Err(Error::Corrupt("preset dictionary"))
    }
}

/// The error of a malformed element: if some of its bits are past the end of the input, the input was only too short.
fn corrupt(w: &Window, why: &'static str) -> Error {
    if w.overrun() { Error::Truncated } else { Error::Corrupt(why) }
}

/// Decodes the DEFLATE blocks, to the end of the last one.
fn blocks(
    cpu: Cpu,
    (tuning, lanes_from): (&Tuning, usize),
    narrow: &mut Option<narrow::Decoder>,
    codes: &mut Codes,
    lanes: &mut Lanes,
    w: &mut Window,
    out: &mut Output,
) -> Result<(), Error> {
    // Input that the next dynamic block may take. An encoder ends a block when its buffer is full: only the last one is short. After a
    // short one the next should be too, and what a large block repays would be lost at each of them, as a stream made for that would have
    // it.
    // A smaller advertised history also constrains references to bytes
    // written in previous blocks. Keep these uncommon streams on the
    // checked symbol chain, including fixed blocks and the prefix probe.
    let restricted = w.history() < 32768;
    let mut most = usize::MAX;
    loop {
        let v = w.peek();
        w.pos += 3;
        match (v >> 1 & 3, &mut *narrow) {
            (0, _) => stored(w, out)?,
            (1, Some(narrow)) if !restricted => narrow.fixed(w, out)?,
            (1, _) => one_chain(cpu, &FIXED, w, out)?,
            (2, Some(narrow)) if !restricted && w.left().min(most) < lanes_from => {
                let before = w.left();
                narrow.dynamic(w, out, before.min(most))?;
                most = 2 * (before - w.left().min(before)) + 100;
            }
            (2, _) => {
                let mut lens = [0; 512];
                let literals = cpu.lengths(w, &mut lens)?;
                let before = w.left();
                let left = before.min(most);
                // (the narrow decoder has left this block to them already)
                if !restricted && (narrow.is_some() || left >= lanes_from) {
                    let start = cpu.steps(&mut lanes.tables, &lens, literals)?;
                    lanes.work.block(cpu, tuning, start, left, w, out)?;
                } else {
                    cpu.codes(codes, &lens, literals, plan(cpu, left))?;
                    one_chain(cpu, codes, w, out)?;
                }
                most = 2 * (before - w.left().min(before)) + 100;
            }
            _ => return Err(corrupt(w, "invalid block type")),
        }
        if w.overrun() {
            return Err(Error::Truncated);
        }
        if out.len > out.max {
            return Err(Error::TooLarge);
        }
        if v & 1 == 1 {
            return Ok(());
        }
    }
}

/// The symbols of a block by the single chain.
fn one_chain(cpu: Cpu, codes: &Codes, w: &mut Window, out: &mut Output) -> Result<(), Error> {
    loop {
        let mut s = State {
            codes,
            input: w.base(),
            pos: w.pos,
            in_stop: w.stop,
            out_stop: out.limit(),
            history: w.history(),
            out: out.start(),
            at: out.len,
        };
        // SAFETY: the window's invariant for the input; `at` bytes were written, and the output has `ROOM` bytes after its limit.
        let stop = unsafe { cpu.run(&mut s) };
        (w.pos, out.len) = (s.pos, s.at);
        match stop {
            Stop::Block => return Ok(()),
            _ if out.len > out.max => return Err(Error::TooLarge),
            Stop::Input if w.advance() => {}
            Stop::Input => return Err(Error::Truncated),
            Stop::Output => out.grow(),
            Stop::Corrupt(why) => return Err(corrupt(w, why)),
        }
    }
}

/// A stored block: its length twice (plain, then inverted) at the next byte, then its bytes.
#[cold]
fn stored(w: &mut Window, out: &mut Output) -> Result<(), Error> {
    let (start, len) = stored_header(w)?.ok_or(Error::Truncated)?;
    let there = &w.input()[start..];
    out.stored(&there[..len.min(there.len())]);
    if len > there.len() {
        return Err(if out.len > out.max { Error::TooLarge } else { Error::Truncated });
    }
    w.seek(start + len);
    Ok(())
}

/// Where the bytes of a stored block start in the input, and how many they are; `None` if the input ends before.
fn stored_header(w: &Window) -> Result<Option<(usize, usize)>, Error> {
    let start = w.byte();
    let Some(&[a, b, c, d]) = w.input().get(start..).and_then(|x| x.first_chunk()) else {
        return Ok(None);
    };
    let (len, check) = (u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]));
    if len == !check {
        Ok(Some((start + 4, len as usize)))
    } else {
        Err(Error::Corrupt("stored block length"))
    }
}
