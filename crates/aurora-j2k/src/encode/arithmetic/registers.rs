//! A block in a plain register: what a decision does to its interval and to the state of its context.
//!
//! The length of the interval is in the highest 16 bits of the register, and its start in the lowest 16. Between the two are the bits that
//! have left the start since they were last taken out: there is room for 31, and for a carry.

use super::{CodeString, CoderState, Decisions, NOTHING, STATES, UNIFORM};

/// The contexts of a block, by their number, which is six bits of a decision.
pub type Contexts = [u64; 64];

/// What a context is in memory: a number that a whole register is compared with, `register < context` telling whether the interval is
/// shorter than `2 qe`. (That is why it is a little under `2 qe` in the place of the length: what is under the length in a register is
/// less than `2^48 - 2^32`.) So its lowest 16 bits are free, and tell where the rows of the state are in [`ROWS`], in numbers of 8 bytes.
const fn context(state: usize, likely: usize) -> u64 {
    let row = 2 * (2 * state + likely);
    ((2 * STATES[state].qe as u64) << 48).wrapping_sub(1 << 16) | (row * size_of::<Row>() / 8) as u64
}

/// What a decision does, for the state of its context, the more likely value, and its own value. Of the two numbers of each field, the
/// second one is for an interval shorter than `2 qe`.
#[derive(Clone, Copy)]
#[repr(C, align(64))]
pub struct Row {
    /// The part of the interval that the value has: these bits of the register, and this added to them.
    pub kept: [u64; 2],
    pub added: [u64; 2],
    /// The context from now on, if that part has to grow back.
    pub next: [u64; 2],
}

/// Row `4 s + 2 l + v`: state `s`, more likely value `l`, value `v`.
pub static ROWS: [Row; 4 * STATES.len()] = {
    let nothing = Row {
        kept: [0; 2],
        added: [0; 2],
        next: [0; 2],
    };
    let mut rows = [nothing; 4 * STATES.len()];
    let mut i = 0;
    while i < rows.len() {
        let (state, likely, value) = (i / 4, i / 2 % 2, i % 2);
        let row = STATES[state];
        let qe = row.qe as u64;
        let mut shorter = 0;
        while shorter < 2 {
            // The likely value has the upper part, but when that is the smaller one. The lower part is `qe` long, the upper one the rest.
            let lower = qe > 0 && (shorter == 1) != (likely != value);
            rows[i].kept[shorter] = if lower { u64::MAX >> 16 } else { u64::MAX };
            rows[i].added[shorter] = if lower { qe << 48 } else { qe.wrapping_sub(qe << 48) };
            rows[i].next[shorter] = if likely == value {
                context(row.next_likely as usize, likely)
            } else {
                context(row.next_unlikely as usize, likely ^ row.switch as usize)
            };
            shorter += 1;
        }
        i += 1;
    }
    rows
};

/// The contexts of a lane before its first block: none of them ever changes, unless [`start`] gives it a state that does.
pub const STILL: Contexts = {
    let mut contexts = [context(NOTHING as usize, 0); 64];
    contexts[UNIFORM as usize] = context(UNIFORM as usize, 0);
    contexts
};

/// Gives a lane that had [`STILL`] once the contexts of a block whose coder stands at `state`, and gives its register.
pub fn start(state: &CoderState, contexts: &mut Contexts) -> u64 {
    for (to, &from) in contexts.iter_mut().zip(&state.contexts) {
        *to = context(usize::from(from & 63), usize::from(from >> 6));
    }
    u64::from(state.range) << 48 | u64::from(state.low)
}

/// The opposite of [`start`].
pub fn state(register: u64, contexts: &Contexts) -> CoderState {
    let (low, range) = interval(register);
    let contexts = std::array::from_fn(|number| {
        let row = usize::from(contexts[number] as u16) * 8 / size_of::<Row>();
        ((row / 4) | ((row / 2 % 2) << 6)) as u8
    });
    CoderState { contexts, low, range }
}

/// Where the interval starts, and its length.
pub fn interval(register: u64) -> (u16, u16) {
    (register as u16, (register >> 48) as u16)
}

/// Codes a decision, and tells how many bits leave the interval: 15 at most.
#[inline(always)]
pub fn step(register: &mut u64, contexts: &mut Contexts, decision: u8) -> u32 {
    let context = &mut contexts[usize::from(decision & 63)];
    let shorter = usize::from(*register < *context);
    let row = &ROWS[usize::from(*context as u16) * 8 / size_of::<Row>() + usize::from(decision >> 7)];
    let part = (*register & row.kept[shorter]).wrapping_add(row.added[shorter]);
    let shift = part.leading_zeros();
    // a context learns nothing when the interval does not have to grow back
    *context = std::hint::select_unpredictable(shift > 0, row.next[shorter], *context);
    *register = part << shift;
    shift
}

/// Takes the bits out that have left the interval. The highest one may be a carry.
#[inline(always)]
pub fn take_out(register: &mut u64) -> u64 {
    let bits = *register >> 16 & u64::from(u32::MAX);
    *register &= KEPT;
    bits
}

/// The interval alone.
pub const KEPT: u64 = 0xFFFF_0000_0000_FFFF;

/// Codes the passes of a block, alone: for one that had more bits at once than the register of a lane has room for. Here there is room for
/// any number of them.
#[cold]
pub fn alone(decisions: &Decisions, state: &CoderState, string: &mut CodeString) -> CoderState {
    let mut contexts = STILL;
    let mut register = start(state, &mut contexts);
    let mut from = 0;
    for &end in &decisions.ends {
        for two in decisions.all[from..end as usize].chunks(2) {
            let shifts = two.iter().map(|&decision| step(&mut register, &mut contexts, decision)).sum();
            string.add(take_out(&mut register), shifts);
        }
        from = end as usize;
        let (low, range) = interval(register);
        string.end_pass(string.shifts(), low, range);
    }
    self::state(register, &contexts)
}
