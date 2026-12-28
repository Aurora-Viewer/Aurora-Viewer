//! The decoder for the processors without AVX2 and BMI2, whatever they are: x86-64 ones that shift by a variable count in three operations
//! and have a small first cache, aarch64, others. One chain, with smaller tables than `codes` and short steps that jump out for a match
//! rather than paying for it each time.
//!
//! - `tables`: the tables of a block, from its code lengths; `steps`: the symbol loop;
//! - `header` and `ssse3`: the header of a dynamic block and the tables with the vectors of x86-64, when SSSE3 is found at run time;
//! - this file: a block, and the first bytes of a stream, for `Inflater`.

#[cfg(target_arch = "x86_64")]
mod header;
#[cfg(target_arch = "x86_64")]
mod ssse3;
mod steps;
mod tables;

use super::bits::Window;
use super::output::Output;
use super::{Error, adler, chain, corrupt, lengths, stored_header};
use std::sync::OnceLock;
use steps::{State, Stop};
use tables::{Codes, Shape, Tables};

/// Input left, in bytes, from which a dynamic block gets the larger tables. Measured on mesh sections: they cost what they save on some
/// 5,000 bytes of output. Those of the fixed code are the largest: they are there already.
const LARGE_FROM: usize = 3500;

/// Bytes for the code lengths of a block and what is written after them.
const LENS: usize = 896;
/// The lengths themselves, 286 and 30, and the zeros `Codes::read` finds after them.
const LENGTHS: usize = 352;
const _: () = assert!(LENGTHS >= 316 + 32);

/// The memory of this decoder, kept between streams.
pub(super) struct Decoder {
    tables: Box<Tables>,
    lens: Box<[u8; LENS]>,
    /// SSSE3 is there, and wanted.
    #[cfg(target_arch = "x86_64")]
    ssse3: bool,
    /// `LARGE_FROM`, or what a test wants.
    large_from: usize,
}

/// The tables of the fixed code: made once, for all.
fn fixed() -> &'static Tables {
    static FIXED: OnceLock<Box<Tables>> = OnceLock::new();
    FIXED.get_or_init(Tables::fixed)
}

impl Decoder {
    /// `optional`: use the instructions found at run time.
    pub fn new(optional: bool, large_from: Option<usize>) -> Self {
        #[cfg(not(target_arch = "x86_64"))]
        let _ = optional;
        Decoder {
            tables: Tables::empty(),
            lens: Box::new([0; LENS]),
            #[cfg(target_arch = "x86_64")]
            ssse3: optional && crate::cpu::path() >= crate::cpu::Path::Sse41,
            large_from: large_from.unwrap_or(LARGE_FROM),
        }
    }

    /// Whether the lanes, without AVX2, are faster for a long block: not where the loop is the one written for this processor.
    pub fn leaves_long_blocks(&self) -> bool {
        #[cfg(target_arch = "x86_64")]
        return !self.ssse3;
        #[cfg(not(target_arch = "x86_64"))]
        true
    }

    /// Adler-32.
    pub fn checksum(&self, data: &[u8]) -> u32 {
        #[cfg(target_arch = "x86_64")]
        if self.ssse3 {
            // SAFETY: detected in `new`.
            return unsafe { ssse3::adler32(data) };
        }
        adler::portable(1, 0, data)
    }

    /// A block of the fixed code, after its type.
    pub fn fixed(&self, w: &mut Window, out: &mut Output) -> Result<(), Error> {
        self.symbols(fixed(), w, out)
    }

    /// A dynamic block, after its type. `left`: the input that it may take, in bytes, as well as it can be told.
    pub fn dynamic(&mut self, w: &mut Window, out: &mut Output, left: usize) -> Result<(), Error> {
        self.build(w, if left >= self.large_from { Shape::Large } else { Shape::Small })?;
        self.symbols(&self.tables, w, out)
    }

    /// The symbols of a block.
    fn symbols(&self, tables: &Tables, w: &mut Window, out: &mut Output) -> Result<(), Error> {
        loop {
            let mut s = State {
                input: w.base(),
                pos: w.pos,
                in_stop: w.stop,
                out: out.start(),
                len: out.len,
                out_stop: out.limit(),
            };
            // SAFETY: the window's invariant for the input; `len` bytes were written, and the output has `ROOM` bytes after its limit.
            // SSSE3 was detected in `new`.
            let stop = unsafe {
                #[cfg(target_arch = "x86_64")]
                if self.ssse3 {
                    steps::run::<true>(tables, &mut s)
                } else {
                    steps::run::<false>(tables, &mut s)
                }
                #[cfg(not(target_arch = "x86_64"))]
                steps::run::<false>(tables, &mut s)
            };
            (w.pos, out.len) = (s.pos, s.len);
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

    /// The code lengths of a dynamic block, in `lens`: see `lengths::read`. Then zeros.
    fn lengths(&mut self, w: &mut Window) -> Result<usize, Error> {
        // What another block left: a long run of zeros is not all written. Nothing is read further than this.
        self.lens[..LENGTHS].fill(0);
        let mut plain = |w: &mut Window| lengths::read(w, self.lens.first_chunk_mut().expect("`LENS` is more"));
        #[cfg(target_arch = "x86_64")]
        let literals = if self.ssse3 {
            // SAFETY: detected in `new`.
            unsafe { header::read(w, &mut self.lens) }
        } else {
            plain(w)
        };
        #[cfg(not(target_arch = "x86_64"))]
        let literals = plain(w);
        match literals {
            _ if w.overrun() => Err(Error::Truncated),
            Ok(literals) => Ok(literals),
            Err(why) => Err(Error::Corrupt(why)),
        }
    }

    /// The header and the tables of a dynamic block.
    fn build(&mut self, w: &mut Window, shape: Shape) -> Result<(), Error> {
        let literals = self.lengths(w)?;
        #[cfg(target_arch = "x86_64")]
        if self.ssse3 {
            // SAFETY: detected in `new`.
            return unsafe { ssse3::build(&mut self.tables, &mut self.lens, literals, shape) }.map_err(Error::Corrupt);
        }
        self.tables.build::<false>(&mut self.lens, literals, shape).map_err(Error::Corrupt)
    }

    /// The work of `zlib_prefix`: puts at most `room` bytes in `out`, whose capacity is `room + ROOM`. `true` when the last block has
    /// ended. Symbol by symbol, without tables: only a few symbols are needed.
    pub fn first_bytes(&mut self, w: &mut Window, room: usize, out: &mut Vec<u8>) -> Result<bool, Error> {
        out.reserve(room + super::output::ROOM);
        loop {
            let v = w.peek();
            w.pos += 3;
            if w.overrun() {
                return Ok(false);
            }
            let codes = match v >> 1 & 3 {
                0 => {
                    let Some((start, len)) = stored_header(w)? else { return Ok(false) };
                    let bytes = &w.input()[start..];
                    let n = len.min(bytes.len()).min(room - out.len());
                    out.extend_from_slice(&bytes[..n]);
                    if n < len {
                        return Ok(false);
                    }
                    w.seek(start + len);
                    if v & 1 == 1 {
                        return Ok(true);
                    }
                    continue;
                }
                1 => &fixed().codes,
                2 => {
                    let literals = match self.lengths(w) {
                        Ok(literals) => literals,
                        Err(Error::Truncated) => return Ok(false),
                        Err(e) => return Err(e),
                    };
                    let codes: &mut Codes = &mut self.tables.codes;
                    codes.read::<false>(&mut self.lens, literals).map_err(Error::Corrupt)?;
                    codes
                }
                _ => return Err(Error::Corrupt("invalid block type")),
            };
            loop {
                if w.pos > w.stop && !w.advance() {
                    return Ok(false);
                }
                let len = out.len();
                let mut s = State {
                    input: w.base(),
                    pos: w.pos,
                    in_stop: w.stop,
                    out: out.as_mut_ptr(),
                    len,
                    out_stop: room,
                };
                // SAFETY: the window's invariant for the input; `len <= room` bytes were written, and the capacity is `room + ROOM`.
                let stop = unsafe { steps::symbol(codes, &mut s) };
                w.pos = s.pos;
                if w.overrun() {
                    return Ok(false);
                }
                match stop {
                    // SAFETY: the symbol wrote up to `s.len`.
                    None => unsafe { out.set_len(s.len) },
                    Some(Stop::Block) => break,
                    // Without room, the reference does not look where a match starts.
                    Some(Stop::Corrupt(chain::TOO_FAR)) if len == room => return Ok(false),
                    Some(Stop::Corrupt(why)) => return Err(Error::Corrupt(why)),
                    Some(Stop::Input | Stop::Output) => {}
                }
                if s.len > room {
                    out.truncate(room);
                    return Ok(false);
                }
            }
            if v & 1 == 1 {
                return Ok(true);
            }
        }
    }
}
