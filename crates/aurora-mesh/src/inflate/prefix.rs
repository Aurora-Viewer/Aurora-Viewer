//! The first bytes of a stream, symbol by symbol, with small tables: only a few symbols are needed.
use super::bits::Window;
use super::chain::{self, State, Stop};
use super::codes::{Codes, FIXED, Plan};
use super::output::ROOM;
use super::{Cpu, Error, stored_header};

/// The work of `zlib_prefix`: puts at most `room` bytes in `out`, whose capacity is `room + ROOM`. `true` when the last block has ended.
pub(super) fn first_bytes(cpu: Cpu, codes: &mut Codes, w: &mut Window, room: usize, out: &mut Vec<u8>) -> Result<bool, Error> {
    out.reserve(room + ROOM);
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
            1 => &FIXED,
            2 => {
                let mut lens = [0; 512];
                let built = cpu
                    .lengths(w, &mut lens)
                    .and_then(|n| cpu.codes(codes, &lens, n, Plan { bits: 9, pairs: false }));
                match built {
                    Ok(()) => &*codes,
                    Err(Error::Truncated) => return Ok(false),
                    Err(e) => return Err(e),
                }
            }
            _ => return Err(Error::Corrupt("invalid block type")),
        };
        loop {
            let at = out.len();
            let mut s = State {
                codes,
                input: w.base(),
                pos: w.pos,
                in_stop: w.stop,
                out: out.as_mut_ptr(),
                at,
                out_stop: room,
                history: w.history(),
            };
            // SAFETY: the window's invariant for the input; `at <= room` bytes were written, and the capacity is `room + ROOM`.
            let stop = unsafe { chain::one(&mut s, chain::slow_portable) };
            let end = s.at;
            w.pos = s.pos;
            if w.overrun() {
                return Ok(false);
            }
            match stop {
                // SAFETY: the symbol wrote up to `end`.
                None => unsafe { out.set_len(end) },
                Some(Stop::Block) => break,
                // Without room, the reference does not look where a match starts.
                Some(Stop::Corrupt(chain::TOO_FAR)) if at == room => return Ok(false),
                Some(Stop::Corrupt(why)) => return Err(Error::Corrupt(why)),
                // The window moves to the padded copy.
                Some(Stop::Input | Stop::Output) => {
                    if !w.advance() {
                        return Ok(false);
                    }
                }
            }
            if end > room {
                out.truncate(room);
                return Ok(false);
            }
        }
        if v & 1 == 1 {
            return Ok(true);
        }
    }
}
