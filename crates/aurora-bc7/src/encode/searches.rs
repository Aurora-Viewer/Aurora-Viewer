//! The blocks that need more than one line: when each of them goes to its kernel, and what the answers mean for the verdict.

use super::{
    LEVELS, Run,
    queues::{Next, Queue, Waiting},
    tally::NONE,
};
use crate::{
    forms::{Form, OFF},
    processor::Kernels,
    texels::BATCH,
};

/// How many blocks are worth the kernels that few of them need: sixteen go side by side there.
const ENOUGH: usize = 48;
/// How many go together when a level is being judged.
const FEW: usize = 16;

/// The blocks of a queue as the kernels take them.
struct Batch {
    from: [*const u8; BATCH],
    loss: [u32; BATCH],
    to: [*mut u8; BATCH],
}
impl Batch {
    /// The first `count`, one at least. The lanes without a block read the last one, and write to `aside`.
    #[inline(always)]
    fn of(queue: &Queue, count: usize, aside: &mut [u8; 16]) -> Self {
        let aside = aside.as_mut_ptr();
        Batch {
            from: std::array::from_fn(|i| queue.texels[i.min(count - 1)].as_ptr()),
            loss: std::array::from_fn(|i| queue.blocks[i].loss),
            to: std::array::from_fn(|i| if i < count { queue.blocks[i].to } else { aside }),
        }
    }
}

/// # Safety
///
/// So for all of them: as [`super::run`]. What waits in a queue is a copy; what `Waiting` points at is what `run` was given, or
/// the strip while it is being read.
impl<W: Kernels> Run<'_, W> {
    /// Whether a block can wait: its level may be refused.
    #[inline(always)]
    fn waits(&self, block: &Waiting) -> bool {
        self.can_wait && block.band != NONE && self.tally.at_risk(self.bands[usize::from(block.band)].level)
    }

    /// A block for the kernel `with_alpha`, its rows `stride` bytes apart.
    #[inline(always)]
    pub(super) unsafe fn ask(&mut self, block: Waiting, stride: usize) {
        if block.level == NONE && self.waits(&block) {
            self.queues.later.push(block);
            return;
        }
        // SAFETY: by contract.
        unsafe {
            if self.queues.with_alpha.len == BATCH {
                self.with_alpha();
            }
            self.tally.ask(block.level);
            self.queues.with_alpha.add(block.from, stride, block);
        }
    }

    /// A block to be looked at again, which is at `from` for now.
    #[inline(always)]
    pub(super) unsafe fn ask_again(&mut self, block: Waiting, from: *const u8, stride: usize) {
        // what does not count for the verdict can always wait: it is work for nothing if the texture is refused
        if block.level == NONE && self.can_wait && block.band != NONE {
            self.queues.later.push(block);
            return;
        }
        if self.waits(&block) {
            self.queues.in_doubt.push(block);
            return;
        }
        // SAFETY: by contract.
        unsafe {
            if block.next == Next::Opaque {
                if self.queues.opaque.len == BATCH {
                    self.opaque();
                }
                self.queues.opaque.add(from, stride, block);
            } else {
                if self.queues.with_alpha_again.len == BATCH {
                    self.with_alpha_again();
                }
                self.queues.with_alpha_again.add(from, stride, block);
            }
        }
    }

    /// A block that was put off, on its way again.
    #[inline(always)]
    pub(super) unsafe fn back(&mut self, block: Waiting) {
        let stride = 4 * self.bands[usize::from(block.band)].width;
        // SAFETY: by contract.
        unsafe {
            if block.next == Next::WithAlpha {
                self.ask(block, stride);
            } else {
                self.ask_again(block, block.from, stride);
            }
        }
    }

    /// Everything that waits for a search.
    pub(super) unsafe fn every_search(&mut self) {
        // SAFETY: by contract.
        unsafe {
            self.with_alpha();
            self.with_alpha_again();
            self.opaque();
            self.opaque_again();
        }
    }

    /// Judges the worst of the blocks in doubt, once there are enough of them.
    #[inline(always)]
    pub(super) unsafe fn look(&mut self) {
        if let Some(block) = self.queues.in_doubt.first()
            && self.queues.in_doubt.len() >= self.look_at
        {
            // SAFETY: by contract.
            unsafe { self.judge(block.level, false) };
        }
    }

    /// The blocks in doubt of a level, the worst first: all of them, or as long as most of them turn out to be off for good. Stops
    /// when the level is refused.
    #[inline(never)]
    pub(super) unsafe fn judge(&mut self, level: u8, all: bool) {
        self.queues.in_doubt.sort_unstable_by_key(|block| std::cmp::Reverse(block.error()));
        let level = usize::from(level) % LEVELS;
        // SAFETY: by contract.
        unsafe {
            self.with_alpha_again();
            self.opaque();
            self.opaque_again();
            (self.can_wait, self.judging) = (false, true);
            // no more at a time than it takes to refuse the level; all the lanes once most blocks turn out to be saved
            let more = self.tally.may_be_off[level].saturating_sub(self.tally.off[level]) as usize + 1;
            let mut together = if 3 * more < 2 * FEW {
                more + more / 2 + 1
            } else {
                more.next_multiple_of(FEW).min(BATCH)
            };
            let mut done = 0;
            while done < self.queues.in_doubt.len() && !self.tally.refused {
                let first = done;
                let off_before = self.off_so_far(level);
                while done < self.queues.in_doubt.len() && done < first + together {
                    self.back(self.queues.in_doubt[done]);
                    done += 1;
                }
                self.with_alpha_again();
                self.opaque();
                // the longest search, when it may be the last one
                if !all || self.off_so_far(level) > self.tally.may_be_off[level] {
                    self.opaque_again();
                }
                let off = self.off_so_far(level);
                if 2 * off.saturating_sub(off_before) < (done - first) as u32 {
                    if !all {
                        break;
                    }
                    together = BATCH;
                }
            }
            self.opaque_again();
            (self.can_wait, self.judging) = (true, false);
            self.queues.in_doubt.drain(..done);
            self.look_at = 2 * (self.queues.in_doubt.len() + done) + BATCH;
        }
    }

    /// The blocks of a level that are off, those that wait for the longest search included.
    #[inline(always)]
    fn off_so_far(&self, level: usize) -> u32 {
        self.tally.off[level] + self.queues.opaque_again.len as u32
    }

    #[inline(never)]
    pub(super) unsafe fn one_colour(&mut self) {
        let count = std::mem::take(&mut self.queues.one_colour.len);
        if count > 0 {
            let mut aside = [0; 16];
            let batch = Batch::of(&self.queues.one_colour, count, &mut aside);
            // SAFETY: by contract.
            unsafe { W::one_colour(&batch.from, &batch.to, count) };
        }
    }

    #[inline(never)]
    pub(super) unsafe fn with_alpha(&mut self) {
        let count = std::mem::take(&mut self.queues.with_alpha.len);
        if count == 0 {
            return;
        }
        let mut aside = [0; 16];
        let mut batch = Batch::of(&self.queues.with_alpha, count, &mut aside);
        // SAFETY: by contract.
        unsafe {
            let mut forms = [Form::TOGETHER; BATCH];
            let poor = W::with_alpha(&batch.from, &mut batch.loss, &batch.to, count, &mut forms);
            // (all of them first: it is known then whether the others can wait)
            for (block, loss) in self.queues.with_alpha.blocks[..count].iter().zip(&batch.loss) {
                self.tally.answer(block.level, loss & OFF != 0);
            }
            for i in (0..count).filter(|i| poor >> i & 1 == 1) {
                let (block, loss) = (self.queues.with_alpha.blocks[i], batch.loss[i]);
                let block = Waiting {
                    loss,
                    // (one that is not off can only get better: it does not count any more)
                    level: if loss & OFF != 0 { block.level } else { NONE },
                    next: Next::WithAlphaAgain,
                    form: forms[i].code() as u8,
                    ..block
                };
                self.ask_again(block, batch.from[i], 16);
            }
            self.look();
            if self.queues.with_alpha_again.len >= ENOUGH {
                self.with_alpha_again();
            }
        }
    }

    #[inline(never)]
    pub(super) unsafe fn opaque(&mut self) {
        let count = std::mem::take(&mut self.queues.opaque.len);
        if count == 0 {
            return;
        }
        let mut aside = [0; 16];
        let mut batch = Batch::of(&self.queues.opaque, count, &mut aside);
        // SAFETY: by contract.
        unsafe {
            let off = W::opaque(&batch.from, &mut batch.loss, &batch.to, count);
            for i in 0..count {
                let block = self.queues.opaque.blocks[i];
                if off >> i & 1 == 0 {
                    self.tally.settle(block.level, false);
                    continue;
                }
                if self.queues.opaque_again.len == BATCH {
                    self.opaque_again();
                }
                let loss = batch.loss[i];
                self.queues.opaque_again.add(batch.from[i], 16, Waiting { loss, ..block });
            }
            if self.queues.opaque_again.len >= ENOUGH {
                self.opaque_again();
            }
        }
    }

    #[inline(never)]
    pub(super) unsafe fn with_alpha_again(&mut self) {
        // SAFETY: by contract.
        unsafe { self.again::<true>() }
    }

    #[inline(never)]
    pub(super) unsafe fn opaque_again(&mut self) {
        // SAFETY: by contract.
        unsafe { self.again::<false>() }
    }

    /// The queue `with_alpha_again`, or `opaque_again`: few blocks at a time when a level is being judged, and no more once it is
    /// refused.
    #[inline(always)]
    unsafe fn again<const ALPHA: bool>(&mut self) {
        // (this queue alone, here and below: the caller still reads blocks of another)
        let queue = if ALPHA {
            &mut self.queues.with_alpha_again
        } else {
            &mut self.queues.opaque_again
        };
        let count = std::mem::take(&mut queue.len);
        if count == 0 {
            return;
        }
        let mut aside = [0; 16];
        let batch = Batch::of(queue, count, &mut aside);
        let together = if self.judging { FEW } else { BATCH };
        for first in (0..count).step_by(together) {
            if self.tally.refused {
                return;
            }
            let these = first..count.min(first + together);
            let (from, to) = (&batch.from[these.clone()], &batch.to[these.clone()]);
            let mut loss = [0; BATCH];
            loss[..these.len()].copy_from_slice(&batch.loss[these.clone()]);
            // SAFETY: by contract.
            let off = unsafe {
                if ALPHA {
                    let mut forms = [Form::TOGETHER; BATCH];
                    for (form, block) in forms.iter_mut().zip(&self.queues.with_alpha_again.blocks[these.clone()]) {
                        *form = Form::from_code(block.form.into());
                    }
                    W::with_alpha_again(from, &loss, &forms, to)
                } else {
                    W::opaque_again(from, &loss, to)
                }
            };
            for (i, at) in these.enumerate() {
                let queue = if ALPHA {
                    &self.queues.with_alpha_again
                } else {
                    &self.queues.opaque_again
                };
                self.tally.settle(queue.blocks[at].level, off >> i & 1 == 1);
            }
        }
    }
}
