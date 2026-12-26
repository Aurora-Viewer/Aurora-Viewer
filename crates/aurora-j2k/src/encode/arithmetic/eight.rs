//! Eight blocks in step, each in a plain register.
//!
//! The end of a pass changes nothing here, so a lane goes through all those of its block without a stop. The lanes are looked at after a
//! batch of decisions only; what the passes that have ended in it have left is found afterwards, in what the registers were after each
//! group. Most of the time then goes into the step itself, which is thirteen instructions a lane with [`avx2`].

#[cfg(target_arch = "x86_64")]
mod avx2;

use super::super::instructions::Instructions;
use super::registers::{self, Contexts, alone, step, take_out};
use super::{CodeString, CoderState, Decisions, NOTHING, SMALL_GROUP, Source};

const LANES: usize = 8;

/// How many groups a batch has at most, a multiple of four: as many as leave room for the tables in the first cache.
const BATCH: usize = 32;

/// How many decisions there must be after those of a batch: it may read some more, up to a multiple of four groups.
const MARGIN: usize = 3 * SMALL_GROUP;

/// What a lane without a block codes.
static NOTHINGS: [u8; BATCH * SMALL_GROUP] = [NOTHING; BATCH * SMALL_GROUP];

/// The lanes, as the coding of a batch finds and leaves them.
#[repr(C, align(64))]
struct Registers {
    contexts: [Contexts; LANES],
    now: [u64; LANES],
    /// The registers before the batch, and after each of its groups; the bits that have left during a group are still there.
    after: [[u64; LANES]; BATCH + 1],
    /// And how many bits have left since the batch began.
    shifts: [[u16; LANES]; BATCH + 1],
    #[cfg(target_arch = "x86_64")]
    memory: avx2::Memory,
}

/// A block that another coder has left before its end.
pub struct UnderWay {
    pub block: u32,
    pub decisions: Decisions,
    pub string: CodeString,
    pub state: CoderState,
    /// Decisions that are coded, and passes that are over.
    pub at: u32,
    pub pass: usize,
}

/// Where a lane is in its block.
#[derive(Clone, Copy)]
struct Lane {
    block: u32,
    /// Groups that are coded.
    at: u32,
    /// The pass that ends next.
    pass: usize,
}

/// The lanes, with the decisions and the string of each.
pub struct EightLanes {
    lanes: [Option<Lane>; LANES],
    decisions: [Decisions; LANES],
    strings: [CodeString; LANES],
    registers: Box<Registers>,
}

impl Default for EightLanes {
    fn default() -> Self {
        // (any register does whose interval is one: a lane without a block does not change it)
        let register = 0x8000 << 48;
        EightLanes {
            lanes: [None; LANES],
            decisions: std::array::from_fn(|_| Decisions::default()),
            strings: std::array::from_fn(|_| CodeString::default()),
            registers: Box::new(Registers {
                contexts: [registers::STILL; LANES],
                now: [register; LANES],
                after: [[register; LANES]; BATCH + 1],
                shifts: [[0; LANES]; BATCH + 1],
                #[cfg(target_arch = "x86_64")]
                memory: avx2::Memory::new(),
            }),
        }
    }
}

impl EightLanes {
    /// Codes the blocks that are under way, the last one first, and then those of `source`.
    pub fn run(&mut self, instructions: Instructions, mut under_way: Vec<UnderWay>, source: &mut impl Source) {
        let mut more = true;
        loop {
            for k in 0..LANES {
                if more && self.lanes[k].is_none() {
                    more = self.take(k, &mut under_way, source);
                }
            }
            if self.lanes.iter().all(Option::is_none) {
                return;
            }
            self.batch(instructions, source);
        }
    }

    /// Whether any lane has had a block.
    #[cfg(all(test, target_arch = "x86_64"))]
    pub fn have_worked(&self) -> bool {
        self.decisions.iter().any(|decisions| decisions.passes() > 0)
    }

    /// Gives a lane its next block. `false` when there is none.
    fn take(&mut self, k: usize, under_way: &mut Vec<UnderWay>, source: &mut impl Source) -> bool {
        let (lane, state) = if let Some(block) = under_way.pop() {
            (self.decisions[k], self.strings[k]) = (block.decisions, block.string);
            let lane = Lane {
                block: block.block,
                at: block.at / SMALL_GROUP as u32,
                pass: block.pass,
            };
            (lane, block.state)
        } else {
            self.decisions[k].clear(SMALL_GROUP);
            let Some(block) = source.next(&mut self.decisions[k]) else {
                return false;
            };
            (Lane { block, at: 0, pass: 0 }, source.resume(block, &mut self.strings[k]))
        };
        self.decisions[k].all.extend_from_slice(&[NOTHING; MARGIN]);
        self.lanes[k] = Some(lane);
        self.registers.now[k] = registers::start(&state, &mut self.registers.contexts[k]);
        true
    }

    /// Codes as many groups of all lanes as a batch has, or as the first lane to end its block still has.
    fn batch(&mut self, instructions: Instructions, source: &mut impl Source) {
        let mut count = BATCH;
        let mut lists: [&[u8]; LANES] = [&NOTHINGS; LANES];
        for (list, (lane, decisions)) in lists.iter_mut().zip(self.lanes.iter().zip(&self.decisions)) {
            if let Some(lane) = lane {
                *list = &decisions.all[lane.at as usize * SMALL_GROUP..];
                count = count.min((list.len() - MARGIN) / SMALL_GROUP);
            }
        }
        let before = self.strings.each_ref().map(CodeString::shifts);
        self.registers.after[0] = self.registers.now;
        let lost = match instructions {
            Instructions::Portable => code(&mut self.registers, &lists, count, &mut self.strings),
            #[cfg(target_arch = "x86_64")]
            Instructions::Avx2(proof) => avx2::code(proof, &mut self.registers, &lists, count, &mut self.strings),
        };
        for k in 0..LANES {
            let Some(lane) = &mut self.lanes[k] else { continue };
            let (decisions, string) = (&self.decisions[k], &mut self.strings[k]);
            if lost >> k & 1 == 1 {
                let state = source.resume(lane.block, string);
                let state = alone(decisions, &state, string);
                source.done(lane.block, string, state);
                self.lanes[k] = None;
                continue;
            }
            let from = lane.at;
            lane.at += count as u32;
            while let Some(end) = decisions.ends.get(lane.pass).map(|end| end / SMALL_GROUP as u32)
                && end <= lane.at
            {
                let row = (end - from) as usize;
                let (low, range) = registers::interval(self.registers.after[row][k]);
                string.end_pass(before[k] + u32::from(self.registers.shifts[row][k]), low, range);
                lane.pass += 1;
            }
            if lane.pass == decisions.passes() {
                let state = registers::state(self.registers.now[k], &self.registers.contexts[k]);
                source.done(lane.block, string, state);
                self.lanes[k] = None;
            }
        }
    }
}

/// Codes `count` groups of each lane. Gives the set of the lanes that had more bits at once than a register has room for, bit `k` for lane
/// `k`: their strings are wrong.
fn code(lanes: &mut Registers, lists: &[&[u8]; LANES], count: usize, strings: &mut [CodeString; LANES]) -> u32 {
    let mut registers = lanes.now;
    let mut lost = 0;
    for group in 0..count {
        let lists = lists.map(|list| &list[group * SMALL_GROUP..][..SMALL_GROUP]);
        let mut shifts = [0; LANES];
        for i in 0..SMALL_GROUP {
            let lanes = registers.iter_mut().zip(&mut lanes.contexts).zip(lists).zip(&mut shifts);
            for (((register, contexts), list), shifts) in lanes {
                *shifts += step(register, contexts, list[i]);
            }
        }
        lanes.after[group + 1] = registers;
        for k in 0..LANES {
            lanes.shifts[group + 1][k] = lanes.shifts[group][k] + shifts[k] as u16;
            strings[k].add(take_out(&mut registers[k]), shifts[k].min(31));
            lost |= u32::from(shifts[k] > 31) << k;
        }
    }
    lanes.now = registers;
    lost
}
