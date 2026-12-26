//! From the tokens of a lane to the output.
//!
//! Two passes over a lane's steps. The first one is the same straight code for all the tokens, 32 at a time: the literals packed, the
//! bits consumed inside each batch summed, the marked steps listed. The second one goes from mark to mark: a run of literals, already
//! packed, then a match, both with wide copies whose length is rarely looked at.
use super::copy::{copy_match, copy_short};
use super::glue::{BAD_CODE, BAD_DIST, TOO_FAR};
use super::lanes::{BATCH, MAX_STEPS, View};
use super::output::Output;
use super::steps::*;
use super::{Cpu, Error};

const _: () = assert!(MAX_STEPS.is_power_of_two());

/// Tokens handled at once by the first pass.
const ROW: usize = 32;

/// What the first pass prepares, by step.
#[repr(C, align(64))]
pub(super) struct Scratch {
    /// The marked steps in order. A row writes 8 entries at a time wherever it stands, hence the surplus.
    list: [u16; MAX_STEPS + 2 * ROW],
    /// Bits consumed by the batch of the step, up to and including it.
    sums: [u16; MAX_STEPS + 2 * ROW],
    /// The payloads.
    bytes: [u8; MAX_STEPS + 2 * ROW],
}

/// How the execution of some steps ended.
pub(super) enum Exec {
    /// Every token up to the asked step.
    Done,
    /// The end-of-block token is at this step.
    Block(usize),
    /// The stream is wrong, as known once this number of steps is read.
    Bad(usize, Error),
}

enum Rare {
    /// The prefix of a long code.
    Skip,
    Match {
        len: usize,
        dist: usize,
        next: usize,
    },
    Block,
    Bad(usize, Error),
}

/// Executes the tokens of lane `k` in steps `from..to`, both symbol boundaries of the true stream. Its only `Err` is a full output, what
/// the stream itself has wrong is an [`Exec::Bad`].
pub(super) fn execute(view: &View, k: usize, from: usize, to: usize, scratch: &mut Scratch, out: &mut Output) -> Result<Exec, Error> {
    match view.cpu {
        // SAFETY: the instructions were detected.
        #[cfg(target_arch = "x86_64")]
        Cpu::Avx2 => unsafe { avx2(view, k, from, to, scratch, out) },
        Cpu::Portable => body::<Plain>(view, k, from, to, scratch, out),
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1,bmi2,popcnt")]
fn avx2(view: &View, k: usize, from: usize, to: usize, scratch: &mut Scratch, out: &mut Output) -> Result<Exec, Error> {
    body::<Avx2>(view, k, from, to, scratch, out)
}

/// Positions of the bits set in a byte, the first ones first.
static ONES: [[u8; 8]; 256] = {
    let mut t = [[0; 8]; 256];
    let mut m = 0;
    while m < 256 {
        let (mut i, mut n) = (0, 0);
        while i < 8 {
            if m >> i & 1 == 1 {
                t[m][n] = i as u8;
                n += 1;
            }
            i += 1;
        }
        m += 1;
    }
    t
};

/// The first pass. Returns the number of marks.
#[inline(always)]
fn prepare<W: Wide>(tok: &[u16], from: usize, to: usize, s: &mut Scratch) -> usize {
    // Rows at multiples of `ROW`, aligned like the buffers; the sums need no more than whole batches.
    let mut at = from / ROW * ROW;
    let mut keep = !0u32 << (from - at);
    let mut n = 0;
    while at < to {
        let (row, sums, bytes) = (&tok[at..at + ROW], &mut s.sums[at..at + ROW], &mut s.bytes[at..at + ROW]);
        // SAFETY: `ROW` elements each; `Avx2` is only used under its detection.
        let mut m = unsafe { W::row(row.as_ptr(), sums.as_mut_ptr(), bytes.as_mut_ptr()) } & keep;
        keep = !0;
        if to - at < ROW {
            m &= (1 << (to - at)) - 1;
        }
        for q in 0..ROW / 8 {
            let ones = (m >> (8 * q) & 255) as usize;
            // SAFETY: `n` is at most the steps passed since `from`, `at + 8 * q`, itself below `MAX_STEPS + ROW - 7`.
            unsafe { W::list(&ONES[ones], (at + 8 * q) as u16, s.list.as_mut_ptr().add(n)) };
            n += W::count(ones);
        }
        at += ROW;
    }
    n
}

#[inline(always)]
fn body<W: Wide>(view: &View, k: usize, from: usize, to: usize, s: &mut Scratch, out: &mut Output) -> Result<Exec, Error> {
    if from >= to {
        return Ok(Exec::Done);
    }
    let (tok, log) = view.lane(k);
    assert!(to <= MAX_STEPS);
    let n = prepare::<W>(tok, from, to, s);
    // A match gives at most 258 bytes, everything else one byte per step.
    if out.len > out.max {
        return Err(Error::TooLarge);
    }
    out.room(to - from + 258 * n);
    let start = out.start();
    let mut o = out.len;
    let mut cur = from;
    let ended = 'all: {
        for &m in &s.list[..n] {
            // Below `MAX_STEPS`, a power of two: said this way, no index below needs a check.
            let m = m as usize & (MAX_STEPS - 1);
            let Some(run) = m.checked_sub(cur) else {
                // A step before the last match's end. It cannot be: the tokens of a lane follow each other as the tables' states do. Not
                // left to the copies below to rely on.
                break 'all Exec::Bad(cur, BAD_CODE);
            };
            // SAFETY: `room` covers every literal and every match of these steps, and the spill of the wide copies. `bytes` goes `ROW`
            // further than the last step.
            unsafe { W::literals(s.bytes.as_ptr().add(cur), start.add(o), run) };
            o += run;
            let (t0, t1) = (tok[m], tok[m + 1]);
            let (len, dist);
            if (t0 | t1) & RARE == 0 {
                len = (t0 >> 8) as usize + 3;
                let d = &DISTS[(t1 >> 8) as usize];
                // The extra bits are the last ones of the step.
                let p = (log[(m + 1) / BATCH] + s.sums[m + 1] as u32).wrapping_sub(d.extra);
                dist = (d.base + (view.bits(p) & d.mask)) as usize;
                cur = m + 2;
            } else {
                match rare(view, k, m) {
                    Rare::Skip => {
                        cur = m + 1;
                        continue;
                    }
                    Rare::Match { len: l, dist: d, next } => (len, dist, cur) = (l, d, next),
                    Rare::Block => break 'all Exec::Block(m),
                    Rare::Bad(after, e) => break 'all Exec::Bad(after, e),
                }
            }
            if dist > o {
                break 'all Exec::Bad(cur, TOO_FAR);
            }
            // SAFETY: `0 < dist <= o`, room as above.
            unsafe {
                if len <= 16 && dist >= len {
                    copy_short(start, o, dist)
                } else {
                    W::long(start, o, dist, len)
                }
            };
            o += len;
        }
        let run = to.saturating_sub(cur);
        // SAFETY: as in the loop.
        unsafe { W::literals(s.bytes.as_ptr().add(cur), start.add(o), run) };
        o += run;
        Exec::Done
    };
    out.len = o;
    Ok(ended)
}

/// The marked token at step `s` when it or the next one is rare.
#[cold]
#[inline(never)]
fn rare(view: &View, k: usize, mut s: usize) -> Rare {
    let t = view.token(k, s);
    let mut len = (t >> 8) as usize + 3;
    s += 1;
    if t & RARE != 0 {
        match t >> 8 {
            T_GAP => return Rare::Skip,
            T_END => return Rare::Block,
            T_BAD | T_HALT => return Rare::Bad(s, BAD_CODE),
            sym => {
                len = length((sym - T_LEN) as usize).0 as usize + (view.token(k, s) >> 8) as usize;
                s += 1;
            }
        }
    }
    let mut t = view.token(k, s);
    if t & !SHIFT == T_GAP << 8 | RARE {
        s += 1;
        t = view.token(k, s);
    }
    let mut sym = (t >> 8) as usize;
    if t & RARE != 0 {
        if sym < T_FAR as usize {
            return Rare::Bad(s + 1, BAD_DIST);
        }
        sym -= T_FAR as usize;
        s += 1;
    }
    let d = &DISTS[sym & 255];
    let p = view.position(k, s + 1).wrapping_sub(d.extra);
    Rare::Match {
        len,
        dist: (d.base + (view.bits(p) & d.mask)) as usize,
        next: s + 1,
    }
}

/// The wide operations.
///
/// # Safety
/// All: the implementation's instructions exist here.
trait Wide {
    /// `ROW` tokens: writes `ROW` sums and `ROW` payloads, returns one bit per token, set when it is marked.
    unsafe fn row(tok: *const u16, sums: *mut u16, bytes: *mut u8) -> u32;
    /// Writes 8 entries: `base` + each of `ones`.
    unsafe fn list(ones: &[u8; 8], base: u16, to: *mut u16);
    /// The number of bits set in a byte.
    fn count(byte: usize) -> usize;
    /// Copies `n` bytes, may read and write 32 more.
    #[inline(always)]
    unsafe fn literals(from: *const u8, to: *mut u8, n: usize) {
        // SAFETY: the caller's.
        unsafe {
            to.cast::<[u8; 32]>().write(from.cast::<[u8; 32]>().read());
            let mut i = 32;
            while i < n {
                to.add(i).cast::<[u8; 32]>().write(from.add(i).cast::<[u8; 32]>().read());
                i += 32;
            }
        }
    }
    /// Any match, with the contract of [`copy_match`].
    unsafe fn long(start: *mut u8, n: usize, dist: usize, len: usize);
}

struct Plain;
impl Wide for Plain {
    #[inline(always)]
    unsafe fn row(tok: *const u16, sums: *mut u16, bytes: *mut u8) -> u32 {
        // SAFETY: the caller has `ROW` elements in each.
        let (tok, sums, bytes) = unsafe {
            (
                &*tok.cast::<[u16; ROW]>(),
                &mut *sums.cast::<[u16; ROW]>(),
                &mut *bytes.cast::<[u8; ROW]>(),
            )
        };
        for (b, t) in bytes.iter_mut().zip(tok) {
            *b = (t >> 8) as u8;
        }
        // The four tokens of a batch in one word.
        const _: () = assert!(BATCH == 4);
        const ONES: u64 = 0x0001_0001_0001_0001;
        let mut m = 0;
        for (i, (s, t)) in sums
            .as_chunks_mut::<BATCH>()
            .0
            .iter_mut()
            .zip(tok.as_chunks::<BATCH>().0)
            .enumerate()
        {
            let word = t[0] as u64 | (t[1] as u64) << 16 | (t[2] as u64) << 32 | (t[3] as u64) << 48;
            // A product by ones adds to each field all the fields under it.
            let sum = (word & (SHIFT as u64 * ONES)).wrapping_mul(ONES);
            *s = [sum as u16, (sum >> 16) as u16, (sum >> 32) as u16, (sum >> 48) as u16];
            // Another product brings the four marks to the top four bits.
            let marks = (word >> 7 & ONES).wrapping_mul(1 << 60 | 1 << 45 | 1 << 30 | 1 << 15) >> 60;
            m |= (marks as u32) << (BATCH * i);
        }
        m
    }
    #[inline(always)]
    fn count(byte: usize) -> usize {
        // Without an instruction for it, the count is longer than this load.
        const COUNTS: [u8; 256] = {
            let mut t = [0; 256];
            let mut i = 0;
            while i < 256 {
                t[i] = (i as u32).count_ones() as u8;
                i += 1;
            }
            t
        };
        COUNTS[byte & 255] as usize
    }
    #[inline(always)]
    unsafe fn list(ones: &[u8; 8], base: u16, to: *mut u16) {
        // SAFETY: the caller has 8 places there.
        unsafe { to.cast::<[u16; 8]>().write(ones.map(|i| i as u16 + base)) }
    }
    #[inline(always)]
    unsafe fn long(start: *mut u8, n: usize, dist: usize, len: usize) {
        // SAFETY: the caller's.
        unsafe { copy_match(start, n, dist, len) }
    }
}

#[cfg(target_arch = "x86_64")]
use x86::Avx2;
#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::*;
    use std::arch::x86_64::*;

    /// Shuffles that repeat the last `dist` bytes of a 16-byte vector.
    #[repr(align(16))]
    struct Repeat([[u8; 16]; 16]);
    static REPEAT: Repeat = Repeat({
        let mut t = [[0; 16]; 16];
        let mut d = 1;
        while d < 16 {
            let mut i = 0;
            while i < 16 {
                t[d][i] = (16 - d + i % d) as u8;
                i += 1;
            }
            d += 1;
        }
        t
    });

    // No closure around the intrinsics below: it would not have the caller's target features, and each of them would be a call.
    pub(super) struct Avx2;
    impl Wide for Avx2 {
        #[inline(always)]
        unsafe fn row(tok: *const u16, sums: *mut u16, bytes: *mut u8) -> u32 {
            // SAFETY: the caller has `ROW` elements in each, and AVX2.
            unsafe {
                let t = [_mm256_loadu_si256(tok.cast()), _mm256_loadu_si256(tok.add(16).cast())];
                for (i, t) in t.iter().enumerate() {
                    let v = _mm256_and_si256(*t, _mm256_set1_epi16(SHIFT as i16));
                    let v = _mm256_add_epi16(v, _mm256_slli_epi64::<16>(v));
                    let v = _mm256_add_epi16(v, _mm256_slli_epi64::<32>(v));
                    _mm256_storeu_si256(sums.add(16 * i).cast(), v);
                }
                // The packs work by halves of 128 bits, the permutation puts the quarters back in order.
                let high = _mm256_packus_epi16(_mm256_srli_epi16::<8>(t[0]), _mm256_srli_epi16::<8>(t[1]));
                _mm256_storeu_si256(bytes.cast(), _mm256_permute4x64_epi64::<0xd8>(high));
                let marks = _mm256_packs_epi16(_mm256_slli_epi16::<8>(t[0]), _mm256_slli_epi16::<8>(t[1]));
                _mm256_movemask_epi8(_mm256_permute4x64_epi64::<0xd8>(marks)) as u32
            }
        }
        #[inline(always)]
        fn count(byte: usize) -> usize {
            byte.count_ones() as usize
        }
        #[inline(always)]
        unsafe fn list(ones: &[u8; 8], base: u16, to: *mut u16) {
            // SAFETY: the caller has 8 places there.
            unsafe {
                let row = _mm_cvtepu8_epi16(_mm_loadl_epi64(ones.as_ptr().cast()));
                _mm_storeu_si128(to.cast(), _mm_add_epi16(row, _mm_set1_epi16(base as i16)));
            }
        }
        #[inline(always)]
        unsafe fn long(start: *mut u8, n: usize, dist: usize, len: usize) {
            // SAFETY: as in `copy_match`; the read is of the 16 last bytes written.
            unsafe {
                if dist >= 16 || n < 16 {
                    return copy_match(start, n, dist, len);
                }
                let to = start.add(n);
                let v = _mm_shuffle_epi8(_mm_loadu_si128(to.sub(16).cast()), _mm_load_si128(REPEAT.0[dist].as_ptr().cast()));
                // Whole periods at a time.
                let step = 16 - 16 % dist;
                let mut i = 0;
                while i < len {
                    _mm_storeu_si128(to.add(i).cast(), v);
                    i += step;
                }
            }
        }
    }
}
