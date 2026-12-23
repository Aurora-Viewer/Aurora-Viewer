//! Several places of the same block at once, on one core.
//!
//! A decoder started at an arbitrary bit of a block falls on the true symbol boundaries after a few symbols (9 in the median). So the
//! block is cut in as many segments as there are lanes, each lane starts a little before its segment, and all advance in lock-step
//! ([`lock_step`]), writing tokens that do not depend on the output position. Then, lane after lane:
//! - the lane is true from some symbol on (the first one from the block's start, the others by induction);
//! - its tokens are executed up to the first boundary at or after the next segment's start;
//! - when the next lane has its own boundary there, at the same bit, it is true from there on. When it has not, the single chain
//!   goes on from the true position until it lands on a boundary that a lane visited.
//!
//! Nothing here is trusted for the result: a bad guess of the block's size or a lane that did not synchronise only costs time.
use super::bits::{Window, word};
use super::execute::{Exec, Scratch, execute};
use super::glue;
use super::output::Output;
use super::steps::*;
use super::{Cpu, Error, Tuning};

/// Lanes whose state is in registers together, and number of such groups. Each lane is one chain of dependent operations of about 10
/// cycles a step; a group runs 4 steps then hands over to the next one, and the out-of-order window overlaps the groups.
const GROUP: usize = 4;
const GROUPS: usize = 2;
const LANES: usize = GROUP * GROUPS;
/// Steps between two refills.
pub(super) const BATCH: usize = 4;
/// Steps between two looks at the lanes' progress.
const CHUNK: usize = 32;
/// Steps of a lane in one run.
pub(super) const MAX_STEPS: usize = 4096;
/// From a lane's tokens to the next one's. The surplus lets wide reads pass the end, and keeps the lanes off the same cache sets.
pub(super) const STRIDE: usize = MAX_STEPS + 64;
/// From a lane's positions to the next one's.
pub(super) const ROWS: usize = MAX_STEPS / BATCH + 16;
/// The encoder closes a block when its buffer of symbols is full.
const BLOCK_SYMBOLS: u64 = 16384;

/// What the lanes write, by lane: the execution goes through one lane at a time.
#[repr(C, align(64))]
struct Buffers {
    /// One token per step.
    tok: [[u16; STRIDE]; LANES],
    /// Bit position at the start of each batch, from the run's base.
    log: [[u32; ROWS]; LANES],
    scratch: Scratch,
}

/// The lanes and their buffers. One value decodes any number of blocks, one after the other.
#[derive(Default)]
pub(super) struct Lanes {
    pub tables: Tables,
    pub work: Work,
}

/// What the lanes write.
#[derive(Default)]
pub(super) struct Work {
    /// Allocated by the first long block.
    buffers: Option<Box<Buffers>>,
    /// Copy of the end of the input followed by zeros, for the lanes that may read past it.
    pad: Vec<u8>,
}

/// A symbol boundary of a lane.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Bound {
    step: usize,
    /// Bits from the run's base.
    pos: u32,
    /// The lane met an end of block or an invalid code before: `step` is just after it, `pos` means nothing.
    halted: bool,
}

impl Work {
    /// Decodes a block whose first symbol is at the window's position, to its end, which is likely within `most` bytes.
    pub fn block(&mut self, cpu: Cpu, tuning: &Tuning, codes: Start, most: usize, w: &mut Window, out: &mut Output) -> Result<(), Error> {
        let input = w.input();
        let mut pos = w.bit();
        let end = input.len() * 8;
        let bits = codes.costs.bits.max(1) as u64;
        // Bits of a full block by the encoder's own cost model.
        let full = ((BLOCK_SYMBOLS * bits) >> 16) as usize;
        let mut goal = pos + full.min(most.saturating_mul(8));
        loop {
            let left = goal.min(end.saturating_sub(32)).saturating_sub(pos);
            let block;
            if (left as u64) << 16 >= tuning.min_symbols as u64 * bits {
                (pos, block) = self.window(cpu, tuning, input, pos, left, codes, out)?;
            } else {
                // The end of the block should be near. When it is not, some way alone, then the lanes again as for a new block.
                let stop = if left == 0 && pos + full / 8 >= end {
                    usize::MAX
                } else {
                    goal.max(pos) + full / 16 + 64
                };
                (pos, block) = glue::run(input, pos, stop, codes, out)?;
                goal = pos + full;
            }
            if block {
                w.jump(pos);
                return Ok(());
            }
        }
    }

    /// One run of the lanes over the next `left` bits. Returns the true position reached and whether the block ended there.
    fn window(
        &mut self,
        cpu: Cpu,
        tuning: &Tuning,
        input: &[u8],
        pos: usize,
        left: usize,
        codes: Start,
        out: &mut Output,
    ) -> Result<(usize, bool), Error> {
        // SAFETY: arrays of integers, for which zeros are a value; not made on the stack first, they are over 100 KiB.
        let buffers = &mut **self.buffers.get_or_insert_with(|| unsafe { Box::new_zeroed().assume_init() });
        // The plan. Every lane covers `sync + seg` bits: the first is useful from its start, the others after `sync`.
        let per_step = (codes.costs.bits as f32 / codes.costs.steps as f32).max(1.0);
        let sync = ((tuning.sync as u64 * codes.costs.bits as u64) >> 16) as usize + 8;
        let most = tuning.steps.clamp(CHUNK, MAX_STEPS) / CHUNK * CHUNK;
        let longest = (most as f32 * 0.7 * per_step) as usize;
        let seg = (left.saturating_sub(sync) / LANES).clamp(1, longest.saturating_sub(sync).max(1));
        let first = pos / 8;
        let origin = first * 8;
        let cap = (((sync + seg) as f32 / per_step * 1.4) as usize + 64)
            .next_multiple_of(CHUNK)
            .min(most);
        let start: [u32; LANES] = std::array::from_fn(|k| (pos - origin + k * seg) as u32);
        let to: [u32; LANES] = start.map(|s| s + (seg + sync) as u32);
        // Four steps consume at most 56 bits.
        let reach = (start[LANES - 1] as usize + FOUR_STEPS as usize / BATCH * cap) / 8 + 16;
        let base = if first + reach <= input.len() {
            &input[first..first + reach]
        } else {
            self.pad.clear();
            self.pad.extend_from_slice(&input[first..input.len().min(first + reach)]);
            self.pad.resize(reach, 0);
            &self.pad[..]
        };
        let steps = lock_step(base, codes, &start, &to, &mut buffers.tok, &mut buffers.log, cap, cpu);
        let view = View {
            tok: &buffers.tok,
            log: &buffers.log,
            base,
            steps,
            cpu,
        };
        let close: [Bound; LANES] = std::array::from_fn(|k| view.locate(k, to[k]));
        let begin: [Bound; LANES] = std::array::from_fn(|k| {
            if k == 0 {
                Bound {
                    step: 0,
                    pos: start[0],
                    halted: false,
                }
            } else {
                view.locate(k, to[k - 1])
            }
        });
        let end = input.len() * 8 - origin;
        let mut k = 0;
        let mut at = begin[0];
        loop {
            let here = close[k];
            match execute(&view, k, at.step, here.step, &mut buffers.scratch, out)? {
                Exec::Done => {}
                Exec::Block(s) => {
                    let p = view.position(k, s + 1) as usize;
                    return if p > end { Err(Error::Truncated) } else { Ok((origin + p, true)) };
                }
                // Past the end of the input the bits are zeros of ours: the fault is that the input ends.
                Exec::Bad(after, e) => {
                    return Err(if view.position(k, after) as usize > end {
                        Error::Truncated
                    } else {
                        e
                    });
                }
            }
            let mut p = here.pos;
            if p as usize > end {
                return Err(Error::Truncated);
            }
            k += 1;
            if k == LANES {
                return Ok((origin + p as usize, false));
            }
            if !begin[k].halted && begin[k].pos == p {
                at = begin[k];
                continue;
            }
            // No common boundary there: alone until one is found.
            let mut other = begin[k];
            loop {
                // The first boundary of a lane at or after `p`, in this lane or the next ones.
                while other.halted || other.pos < p {
                    if other.halted || other.step >= close[k].step {
                        k += 1;
                        if k == LANES {
                            return Ok((origin + p as usize, false));
                        }
                        other = begin[k];
                    } else {
                        other = view.next(k, other);
                    }
                }
                if other.pos == p {
                    break;
                }
                let (to, block) = glue::run(input, origin + p as usize, origin + other.pos as usize, codes, out)?;
                if block {
                    return Ok((to, true));
                }
                p = (to - origin) as u32;
            }
            at = other;
        }
    }
}

/// Advances all the lanes from bits `start` of `base` until all have reached `to`, or for `cap` steps. Returns the number of steps.
fn lock_step(
    base: &[u8],
    codes: Start,
    start: &[u32; LANES],
    to: &[u32; LANES],
    tok: &mut [[u16; STRIDE]; LANES],
    log: &mut [[u32; ROWS]; LANES],
    cap: usize,
    cpu: Cpu,
) -> usize {
    assert!(cap <= MAX_STEPS && cap.is_multiple_of(CHUNK));
    assert!(
        start
            .iter()
            .all(|s| (*s as usize + FOUR_STEPS as usize / BATCH * cap) / 8 + 16 <= base.len())
    );
    for (row, s) in log.iter_mut().zip(start) {
        row[0] = *s;
    }
    let (tok, log, table) = (tok.as_flattened_mut(), log.as_flattened_mut(), codes.table());
    // SAFETY: the lengths are asserted above, and a lane that starts at bit s has consumed at most 14 bits a step, by whole batches; the
    // tables are borrowed by `codes`; the instructions were detected.
    unsafe {
        match cpu {
            #[cfg(target_arch = "x86_64")]
            Cpu::Avx2 => lock_step_bmi(base, table, to, tok, log, cap),
            Cpu::Portable => lock_step_body(base, table, to, tok, log, cap),
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "bmi1,bmi2,lzcnt")]
unsafe fn lock_step_bmi(base: &[u8], table: u64, to: &[u32; LANES], tok: &mut [u16], log: &mut [u32], cap: usize) -> usize {
    // SAFETY: the caller's.
    unsafe { lock_step_body(base, table, to, tok, log, cap) }
}

/// # Safety
/// `log` holds `ROWS` positions per lane, the first one its start, and `tok` has room for `STRIDE` tokens per lane, `cap` of them at least;
/// `base` can be read 8 bytes from wherever a lane may be after `cap` steps of 14 bits; `table` is `Start::table` of living tables.
#[inline(always)]
unsafe fn lock_step_body(base: &[u8], table: u64, to: &[u32; LANES], tok: &mut [u16], log: &mut [u32], cap: usize) -> usize {
    let mut state = [table; LANES];
    let input = base.as_ptr();
    let tok = tok.as_mut_ptr();
    let log = log.as_mut_ptr();
    let mut t = 0;
    // SAFETY: the caller's; every state after the first one comes from an entry, whose address part is that of a table.
    unsafe {
        while t < cap {
            for batch in (t..t + CHUNK).step_by(BATCH) {
                let log = log.add(batch / BATCH);
                let tok = tok.add(batch);
                for g in 0..GROUPS {
                    let mut w = [0u64; GROUP];
                    let mut e = [0u64; GROUP];
                    for l in 0..GROUP {
                        let p = *log.add((g * GROUP + l) * ROWS);
                        // The bit set on top makes the number of leading zeros the number of bits consumed since.
                        w[l] = u64::from_le(input.add(p as usize >> 3).cast::<u64>().read_unaligned()) >> (p & 7) | 1 << 63;
                        e[l] = state[g * GROUP + l];
                    }
                    for s in 0..BATCH {
                        for l in 0..GROUP {
                            let v = look(e[l], w[l]);
                            *tok.add((g * GROUP + l) * STRIDE + s) = v as u16;
                            w[l] >>= v & 63;
                            e[l] = v >> 16;
                        }
                    }
                    for l in 0..GROUP {
                        // The bit set on top is still there: a batch consumes 56 bits at most.
                        std::hint::assert_unchecked(w[l] != 0);
                        *log.add((g * GROUP + l) * ROWS + 1) = *log.add((g * GROUP + l) * ROWS) + w[l].leading_zeros();
                        state[g * GROUP + l] = e[l];
                    }
                }
            }
            t += CHUNK;
            let now = log.add(t / BATCH);
            if (0..LANES).all(|k| *now.add(k * ROWS) >= to[k]) {
                break;
            }
        }
    }
    t
}

/// The tokens of a finished run.
pub(super) struct View<'a> {
    tok: &'a [[u16; STRIDE]; LANES],
    log: &'a [[u32; ROWS]; LANES],
    base: &'a [u8],
    steps: usize,
    pub cpu: Cpu,
}

impl View<'_> {
    /// Token of lane `k` at `step`; past the last step, one that stops everything.
    #[inline(always)]
    pub fn token(&self, k: usize, step: usize) -> u16 {
        if step < self.steps {
            self.tok[k][step]
        } else {
            T_HALT << 8 | MARK | RARE
        }
    }

    /// Position of lane `k` before `step`.
    #[inline(always)]
    pub fn position(&self, k: usize, step: usize) -> u32 {
        let b = step / BATCH;
        let p = self.log[k][b];
        (b * BATCH..step).fold(p, |p, s| p + (self.tok[k][s] & SHIFT) as u32)
    }

    /// The step after the symbol that starts at `step`, or `None` when it ends the lane (or is not whole).
    fn after(&self, k: usize, mut step: usize) -> Option<usize> {
        const GAP: u16 = T_GAP << 8 | RARE;
        let mut t = self.token(k, step);
        if t & !SHIFT == GAP | MARK {
            step += 1;
            t = self.token(k, step);
        }
        if t & MARK != 0 {
            if t & RARE != 0 {
                if t >> 8 < T_LEN {
                    return None;
                }
                step += 1;
            }
            step += 1;
            t = self.token(k, step);
            if t & !SHIFT == GAP {
                step += 1;
                t = self.token(k, step);
            }
            if t & RARE != 0 {
                if t >> 8 < T_FAR {
                    return None;
                }
                step += 1;
            }
        }
        (step < self.steps).then_some(step + 1)
    }

    /// The first symbol boundary at or after bit `goal`; when the lane did not go that far, its last boundary.
    fn locate(&self, k: usize, goal: u32) -> Bound {
        let (tok, log) = self.lane(k);
        // The last batch that starts before the goal. As predictable as its number of turns: the comparisons choose, they do not jump.
        let (mut b, mut n) = (0, self.steps / BATCH + 1);
        while n > 1 {
            let half = n / 2;
            b = std::hint::select_unpredictable(log[b + half] < goal, b + half, b);
            n -= half;
        }
        let mut step = b * BATCH;
        let mut pos = log[b];
        for i in 0..BATCH {
            // The token must exist and the goal must still be ahead; once false, false for the rest of the batch.
            let on = (step + i < self.steps) & (pos < goal);
            let used = std::hint::select_unpredictable(on, (tok[b * BATCH + i] & SHIFT) as u32, 0);
            pos += used;
            n += on as usize;
        }
        step += n - 1;
        // Most often the two tokens before are literals or ends of symbols, or the last one is a length with its distance ahead.
        if step >= 2 && step < self.steps && tok[step - 2] & RARE == 0 {
            if tok[step - 1] & (MARK | RARE) == 0 {
                return Bound { step, pos, halted: false };
            }
            if (tok[step - 1] | tok[step]) & RARE == 0 {
                return Bound {
                    step: step + 1,
                    pos: pos + (tok[step] & SHIFT) as u32,
                    halted: false,
                };
            }
        }
        self.settle(k, step, pos)
    }

    /// The boundary at or after `step`, in the rare cases: long symbols, halted lanes, ends of the run.
    #[cold]
    fn settle(&self, k: usize, mut step: usize, mut pos: u32) -> Bound {
        if step > 0 && self.token(k, step - 1) & !SHIFT == T_HALT << 8 | MARK | RARE {
            // Halted: from the first such token on, all are the same.
            let (mut lo, mut hi) = (0, step - 1);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if self.token(k, mid) & !SHIFT == T_HALT << 8 | MARK | RARE {
                    hi = mid
                } else {
                    lo = mid + 1
                }
            }
            return Bound {
                step: lo,
                pos: 0,
                halted: true,
            };
        }
        // Only a marked token less than 6 steps before can make this step the middle of a symbol.
        if let Some(m) = (step.saturating_sub(5)..step).rev().find(|&s| self.token(k, s) & MARK != 0) {
            match self.after(k, m) {
                Some(s) if s <= step => {}
                Some(s) => step = s,
                // An end or an invalid code just before, or a symbol cut by the end of the run.
                None if self.token(k, m) & RARE != 0 && self.token(k, m) >> 8 < T_LEN && self.token(k, m) >> 8 != T_GAP => {
                    return Bound {
                        step: m + 1,
                        pos: 0,
                        halted: true,
                    };
                }
                // Cut: back to its first step, which is the prefix when its code is a long one.
                None => step = m - (m > 0 && self.token(k, m - 1) & !SHIFT == T_GAP << 8 | MARK | RARE) as usize,
            }
            pos = self.position(k, step);
        }
        Bound { step, pos, halted: false }
    }

    /// The next symbol boundary of the lane.
    fn next(&self, k: usize, b: Bound) -> Bound {
        match self.after(k, b.step) {
            Some(step) => Bound {
                step,
                pos: b.pos + (b.step..step).map(|s| (self.token(k, s) & SHIFT) as u32).sum::<u32>(),
                halted: false,
            },
            None => Bound { halted: true, ..b },
        }
    }

    /// The bits of the input at `pos` from the run's base: 25 at least, zeros past its end.
    #[inline(always)]
    pub fn bits(&self, pos: u32) -> u32 {
        (word(self.base, pos as usize >> 3) >> (pos & 7)) as u32
    }

    /// The tokens and the positions of lane `k`, with the surplus after its last step. Arrays, whose size spares the checks.
    #[inline(always)]
    pub fn lane(&self, k: usize) -> (&[u16; STRIDE], &[u32; ROWS]) {
        (&self.tok[k], &self.log[k])
    }
}
