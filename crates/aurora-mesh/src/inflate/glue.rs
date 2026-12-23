//! One chain over the lanes' tables, straight to the output: the ends of the blocks, and the glue between two lanes that did not meet.
//!
//! The chain is bound by its latency: index, table, shift, for each symbol. So the window is reloaded from the position aside of that
//! path: the next symbol is always looked up in the bits left in the old window, while the new one is on its way.
use super::bits::word;
use super::copy::{copy_match, copy_short};
use super::output::Output;
use super::steps::*;
use super::{Error, chain};

pub(super) const BAD_CODE: Error = Error::Corrupt(chain::NO_SYMBOL);
pub(super) const BAD_DIST: Error = Error::Corrupt(chain::NO_DISTANCE);
pub(super) const TOO_FAR: Error = Error::Corrupt(chain::TOO_FAR);

/// Decodes whole symbols from bit `pos` until a symbol boundary at or after `stop` (the first one or one of the next two), or the end of
/// the block. Returns the position reached and whether it is after the end-of-block code.
pub(super) fn run(input: &[u8], mut pos: usize, stop: usize, codes: Start, out: &mut Output) -> Result<(usize, bool), Error> {
    let end = input.len() * 8;
    // An invalid code that needs bits past the end of the input is a truncation, like the valid ones. The unused half of a code of one
    // bit has no length of its own.
    let invalid = |pos: usize, e: u64, error| {
        if pos + (e & 63 == 0) as usize > end {
            Error::Truncated
        } else {
            error
        }
    };
    // At least 57 bits.
    let window = |pos: usize| word(input, pos >> 3) >> (pos & 7);
    let litlen = |w: u64| codes.litlen(w);
    const BATCH: usize = 1024;
    let mut w = window(pos);
    let mut e = litlen(w);
    loop {
        // A turn of the inner loop produces 3 literals or 2 and a match, at most.
        if out.len > out.max {
            return Err(Error::TooLarge);
        }
        out.room(BATCH + 3 + 258);
        let start = out.start();
        let mut n = out.len;
        let full = n + BATCH;
        macro_rules! push {
            ($e:expr) => {
                // SAFETY: `n < full` at the top of the turn and `room` covers what a turn writes.
                unsafe { *start.add(n) = ($e >> 8) as u8 };
                n += 1;
            };
        }
        // At the top: `w` is the window at `pos` and `e` the entry of the symbol there, not consumed yet.
        let ended = loop {
            if pos >= stop {
                break Ok(Some(false));
            }
            if n >= full {
                break Ok(None);
            }
            if e as u16 & MARK == 0 {
                push!(e);
                w >>= e & 63;
                pos += e as usize & 63;
                e = litlen(w);
                if e as u16 & MARK == 0 {
                    push!(e);
                    w >>= e & 63;
                    pos += e as usize & 63;
                    e = litlen(w);
                    if e as u16 & MARK == 0 {
                        push!(e);
                        w >>= e & 63;
                        pos += e as usize & 63;
                        // 30 bits are gone, 10 more are looked at.
                        e = litlen(w);
                        w = window(pos);
                        continue;
                    }
                }
            }
            w >>= e & 63;
            pos += e as usize & 63;
            let mut len = (e >> 8 & 0xff) as usize + 3;
            if e as u16 & RARE != 0 {
                if (e >> 8) as u8 as u16 == T_GAP {
                    // SAFETY: the addresses come from the entries of `codes`, borrowed from `Tables`.
                    e = unsafe { codes.follow(e, w) };
                    w >>= e & 63;
                    pos += e as usize & 63;
                    if e as u16 & MARK == 0 {
                        push!(e);
                        w = window(pos);
                        e = litlen(w);
                        continue;
                    }
                    len = (e >> 8 & 0xff) as usize + 3;
                }
                if e as u16 & RARE != 0 {
                    match e as u16 >> 8 {
                        T_END => break if pos > end { Err(Error::Truncated) } else { Ok(Some(true)) },
                        T_BAD => break Err(invalid(pos, e, BAD_CODE)),
                        sym => {
                            // SAFETY: as above.
                            e = unsafe { codes.follow(e, w) };
                            len = length((sym - T_LEN) as usize).0 as usize + (e >> 8 & 0xff) as usize;
                            w >>= e & 63;
                            pos += e as usize & 63;
                        }
                    }
                }
            }
            // At most 10 + 10 + 10 + 10 + 5 bits are gone, 10 more are looked at.
            // SAFETY: as above.
            let mut d = unsafe { codes.follow(e, w) };
            w = window(pos);
            let mut sym = d >> 8 & 0xff;
            let mut used = d as u32 & 63;
            if d as u16 & RARE != 0 {
                if sym as u16 == T_GAP {
                    w >>= used;
                    pos += used as usize;
                    // SAFETY: as above.
                    d = unsafe { codes.follow(d, w) };
                    sym = d >> 8 & 0xff;
                    used = d as u32 & 63;
                }
                if d as u16 & RARE != 0 {
                    if sym as u16 == T_BAD {
                        break Err(invalid(pos + used as usize, d, BAD_DIST));
                    }
                    // The step stopped before the extra bits.
                    sym -= T_FAR as u64;
                    used += dist_extra(sym as u32);
                }
            }
            // The extra bits are the last consumed ones. At most 10 + 10 + 13 are, so the next symbol is still in the window.
            let d = &DISTS[sym as usize & 255];
            let dist = (d.base + ((w >> (used - d.extra)) as u32 & d.mask)) as usize;
            w >>= used;
            pos += used as usize;
            if pos > end {
                break Err(Error::Truncated);
            }
            if dist > n {
                break Err(TOO_FAR);
            }
            e = litlen(w);
            w = window(pos);
            // SAFETY: `0 < dist <= n`; room for `len` and the spill, see above.
            unsafe {
                if len <= 16 && dist >= len {
                    copy_short(start, n, dist)
                } else {
                    copy_match(start, n, dist, len)
                }
            };
            n += len;
        };
        out.len = n;
        match ended? {
            // Literals read past the end of the input were made of padding.
            _ if pos > end => return Err(Error::Truncated),
            Some(block) => return Ok((pos, block)),
            None => {}
        }
    }
}
