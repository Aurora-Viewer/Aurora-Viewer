//! A step of a unit: one decision in each of its lanes.
//!
//! No branch depends on a decision. What a lane does next is worked out from what it finds; one that has nothing to decide takes a decision
//! whose less likely symbol has the probability zero, and that changes nothing.
//!
//! The states of a lane do not lie together: there is a register for each CONTEXT, with a byte for each lane. The number of the context
//! that a lane is in, a byte too, is compared with those that the step may meet; the masks pick the states on the way in, and what changes
//! in them on the way out. So all that depends on a context or on a state is done on bytes, all lanes in an operation, and every table is a
//! byte shuffle (`tables`): nothing is read from memory lane by lane.
//!
//! A step has five stages: [`Step::window`], `context`, `entry`, `decide`, `settle`, in that order. What another unit does, and tile
//! changes, go between them (`round`), for two reasons that hold together:
//! - what a step has worked out for a lane that has nothing to decide changes nothing in it: such a lane may be given another tile or
//!   another block at any time, even with a step under way;
//! - nothing at all has changed before `decide`: a step under way may be dropped until then.
//!
//! There are LIGHT steps and FULL ones. A sign, once in ten decisions, costs as much as all the rest: its context comes from two more
//! windows, and it is the only thing that changes the tile. So only full steps take signs. A lane whose sample has just become significant
//! waits for one, and one step out of two is full.

use super::look::Look;
use super::registers::{Kind, Register, inlined};
use super::tables::{AROUND, COLUMN, CONTEXTS, CROSS, SIGN};
use super::unit::{Unit, masks_of, words_of};
use super::way::{Around, Way};

/// What the next decision of a clean-up lane is about: a sample, or a column of four whose neighbours are all insignificant; the first bit
/// of the place of a sample in such a column, the second one; the sign of a sample.
pub const SAMPLE: u8 = 0;
pub const HIGH_BIT: u8 = 1;
pub const LOW_BIT: u8 = 2;
pub const SIGN_DUE: u8 = 3;

/// The kinds of step, for the parameter `SIGNS`: whether it takes those that are due.
pub const LIGHT: bool = false;
pub const FULL: bool = true;

/// What the stages of a step hand to one another.
pub struct Step<K: Kind> {
    around: Around<K>,
    /// The number of its context, bit 7 being set for a sign that is told the other way round. Whether the decision is about a whole
    /// column, or about a sign.
    context: K::Lanes,
    column: K::Lanes,
    sign: K::Lanes,
    /// The lanes that are in each context.
    lanes_in: [K::Lanes; CONTEXTS],
    /// The state, and what its tables have to say on the one that comes after each symbol (`Way::change`).
    state: K::Lanes,
    likely: K::Lanes,
    unlikely: K::Lanes,
    /// Qe, in bits 15 to 30.
    qe: [K::Lanes; 4],
    /// Bit 31: the symbol is the less likely one. By how many places the interval is shifted, as `Register::raise` tells it.
    is_unlikely: [K::Lanes; 4],
    raised: [K::Lanes; 4],
}

/// Whether a step may meet context `k`.
const fn meets(cleanup: bool, signs: bool, k: usize) -> bool {
    match k {
        0 | COLUMN => cleanup,
        SIGN.. => signs,
        _ => true,
    }
}

/// For each context `N` that the step may meet. (The compiler leaves a loop as it is, with its test: 4 % on the whole decoder.)
macro_rules! for_contexts {
    ($cleanup:ident, $signs:ident, $n:ident => $body:block) => {
        for_contexts!($cleanup, $signs, $n => $body, 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14)
    };
    ($cleanup:ident, $signs:ident, $n:ident => $body:block, $($number:literal)*) => {
        $({
            const $n: usize = $number;
            if meets($cleanup, $signs, $n) $body
        })*
    };
}
const _: () = assert!(CONTEXTS == 15);

/// The four bits of a byte that a shuffle can look up, the low ones and the high ones.
#[inline(always)]
pub fn nibbles<K: Kind>(look: &Look<K>, bytes: K::Lanes) -> [K::Lanes; 2] {
    let four = look.byte::<15>();
    [bytes & four, bytes.down_16::<4>() & four]
}

impl<K: Kind> Step<K> {
    /// (Compiled into its caller like the rest: alone it would write by halves the registers that are then read whole, which took 3 % of
    /// all the time.)
    ///
    /// # Safety
    /// This processor is a `K`.
    #[inline(always)]
    pub unsafe fn new() -> Step<K> {
        // SAFETY: asked of the caller.
        let zero = unsafe { <K::Lanes>::zero() };
        Step {
            around: Around {
                sample: [zero; 4],
                place: <K::Way>::nowhere(zero),
                window: <K::Way>::no_windows(zero),
                negative: <K::Way>::no_windows(zero),
            },
            context: zero,
            column: zero,
            sign: zero,
            lanes_in: [zero; CONTEXTS],
            state: zero,
            likely: zero,
            unlikely: zero,
            qe: [zero; 4],
            is_unlikely: [zero; 4],
            raised: [zero; 4],
        }
    }

    /// The next sample of each lane, and what is around it.
    #[inline(always)]
    pub fn window<const CLEANUP: bool, const SIGNS: bool>(&mut self, unit: &Unit<K>, look: &Look<K>) {
        // SAFETY: the unit has registers.
        let zero = unsafe { <K::Lanes>::zero() };
        for g in 0..4 {
            let todo = unit.todo[g];
            self.around.sample[g] = todo & zero.sub_32(todo);
        }
        <K::Way>::look_around::<CLEANUP, SIGNS>(unit, look, &mut self.around);
    }

    /// The number of its context.
    #[inline(always)]
    pub fn context<const CLEANUP: bool, const SIGNS: bool>(&mut self, unit: &Unit<K>, look: &Look<K>) {
        let neighbours = <K::Way>::neighbours::<CLEANUP, AROUND, { AROUND as u16 }>(&self.around.window, look);
        let halves = nibbles(look, neighbours);
        let mut context = <K::Way>::context(neighbours, halves, &unit.class, look);
        let mut sign = unit.sign_due_bytes;
        if CLEANUP {
            // SAFETY: the unit has registers.
            let zero = unsafe { <K::Lanes>::zero() };
            let some = <K::Way>::occupied(&self.around.window, look);
            let places = <K::Way>::places(&self.around.place);
            let not_first_row = places & look.byte::<3>();
            self.column = (some | not_first_row).is_8(zero);
            let none = <K::Way>::without_sample(places, look) | look.away[usize::from(SIGNS)].pick(unit.phase);
            context = context | none | self.column & look.byte::<{ COLUMN as u8 }>();
            if SIGNS {
                sign = unit.phase.is_8(look.byte::<SIGN_DUE>());
            }
        }
        if SIGNS {
            let negative = <K::Way>::neighbours::<CLEANUP, CROSS, { CROSS as u16 }>(&self.around.negative, look);
            let of_sign = <K::Way>::context_of_sign(halves, negative, look);
            // (the numbers of the signs are above all others)
            context = context.max_8(of_sign & sign);
            self.sign = sign;
        }
        if !CLEANUP && !SIGNS {
            // a lane that waits for a sign is in no context: it decides nothing
            context = context | unit.sign_due_bytes;
        }
        self.context = context;
    }

    /// The state of the context, and what it stands for.
    #[inline(always)]
    pub fn entry<const CLEANUP: bool, const SIGNS: bool>(&mut self, unit: &Unit<K>, look: &Look<K>) {
        // SAFETY: the unit has registers.
        let zero = unsafe { <K::Lanes>::zero() };
        let context = self.context_alone::<SIGNS>(look);
        let uniform = if CLEANUP { look.uniform_state.pick(unit.phase) } else { zero };
        if <K::Way>::BY_BITS {
            self.state = self.state_by_bits::<CLEANUP, SIGNS>(unit, look, uniform);
        } else {
            // four sums side by side: a chain of fifteen `or` would take as many cycles
            let mut sums = [uniform, zero, zero, zero];
            for_contexts!(CLEANUP, SIGNS, N => {
                self.lanes_in[N] = context.is_8(look.byte::<{ N as u8 }>());
                sums[N % 4] = sums[N % 4] | self.lanes_in[N] & unit.states[N];
            });
            self.state = (sums[0] | sums[1]) | (sums[2] | sums[3]);
        }
        if let Some(known) = <K::Way>::of_state(self.state, look) {
            ([self.likely, self.unlikely], self.qe) = known;
            return;
        }
        let number = self.state & look.byte::<63>();
        // (bit 7 is set in the second one from 16 on, and in the third one below 32)
        let (below, above) = (number.add_8(look.byte::<112>()), number.sub_8(look.byte::<32>()));
        let half_qe = inlined(
            #[inline(always)]
            |tables: &[K::Lanes; 3]| tables[0].look_up(number) ^ tables[1].look_up(below) ^ tables[2].look_up(above),
        );
        let (low, high) = (half_qe(&look.states.half_qe[0]), half_qe(&look.states.half_qe[1]));
        self.likely = look.states.likely.look_up(below);
        self.unlikely = look.states.unlikely[0].look_up(below) ^ look.states.unlikely[1].look_up(above);
        // Qe is odd: its half goes to the upper 16 bits, and its last bit to bit 15, but in the lanes that have nothing to decide
        let odd = look.byte::<128>().where_some_8(number);
        let (upper_low, upper_high) = (low.zip_low_8(high), low.zip_high_8(high));
        let (odd_low, odd_high) = (zero.zip_low_8(odd), zero.zip_high_8(odd));
        self.qe = [
            odd_low.zip_low_16(upper_low),
            odd_low.zip_high_16(upper_low),
            odd_high.zip_low_16(upper_high),
            odd_high.zip_high_16(upper_high),
        ];
    }

    /// The numbers of the contexts, without what bit 7 tells of a sign.
    #[inline(always)]
    fn context_alone<const SIGNS: bool>(&self, look: &Look<K>) -> K::Lanes {
        if SIGNS { self.context & look.byte::<127>() } else { self.context }
    }

    /// The state of the context of each lane, chosen among all of them by a bit of its number after the other ([`Way::BY_BITS`]). The number
    /// 15 is for the lanes without a context: `uniform` has their state.
    #[inline(always)]
    fn state_by_bits<const CLEANUP: bool, const SIGNS: bool>(&self, unit: &Unit<K>, look: &Look<K>, uniform: K::Lanes) -> K::Lanes {
        // (the state of the context 0 in a significance pass: its lanes have no sample)
        // SAFETY: the unit has registers.
        let zero = unsafe { <K::Lanes>::zero() };
        // Nothing, for the numbers that no lane has
        let state = inlined(
            #[inline(always)]
            |k: usize| match k {
                0 if !CLEANUP => Some(zero),
                15 => (CLEANUP || !SIGNS).then_some(uniform),
                _ => meets(CLEANUP, SIGNS, k).then(|| unit.states[k]),
            },
        );
        let choice = inlined(
            #[inline(always)]
            |bit: K::Lanes, without: Option<K::Lanes>, with: Option<K::Lanes>| match (without, with) {
                (Some(without), Some(with)) => Some(without.or_where(self.context.has_8(bit), with)),
                (one, other) => one.or(other),
            },
        );
        let two = inlined(
            #[inline(always)]
            |k: usize| choice(look.byte::<1>(), state(2 * k), state(2 * k + 1)),
        );
        let four = inlined(
            #[inline(always)]
            |k: usize| choice(look.byte::<2>(), two(2 * k), two(2 * k + 1)),
        );
        let eight = inlined(
            #[inline(always)]
            |k: usize| choice(look.byte::<4>(), four(2 * k), four(2 * k + 1)),
        );
        choice(look.byte::<8>(), eight(0), eight(1)).unwrap_or(uniform)
    }

    /// The decision itself: which part of the interval has the code.
    #[inline(always)]
    pub fn decide(&mut self, unit: &mut Unit<K>, look: &Look<K>) {
        for g in 0..4 {
            let (qe, below, above) = (self.qe[g], unit.below[g], unit.above[g]);
            // The lower part is Qe wide. In it, `past` is negative, which is huge without a sign, and above it `short` is: each distance is
            // the least of two
            let past = below.sub_32(qe);
            let short = qe.sub_32(below);
            let upper = above.add_32(past);
            // the two symbols change places when the upper part is the smaller one
            self.is_unlikely[g] = past ^ upper.sub_32(qe);
            [unit.below[g], unit.above[g], self.raised[g]] = below.min_32(past).raise(above.min_32(short), &look.own);
        }
    }

    /// All that the decision changes: the state of its context, the tile, what comes next. The caller then looks at [`Unit::short`].
    #[inline(always)]
    pub fn settle<const CLEANUP: bool, const SIGNS: bool>(&self, unit: &mut Unit<K>, look: &Look<K>) {
        let is_unlikely = <K::Lanes>::tops_of_words(self.is_unlikely);
        let shift = <K::Lanes>::raised_by(self.raised, &look.own);
        unit.used = unit.used.add_8(shift);
        // no state changes without a shift
        let change = <K::Way>::change([self.likely, self.unlikely], is_unlikely, look).where_some_8(shift);
        if <K::Way>::BY_BITS {
            let (context, after) = (self.context_alone::<SIGNS>(look), self.state.add_8(change));
            for_contexts!(CLEANUP, SIGNS, N => {
                unit.states[N] = unit.states[N].or_where(context.is_8(look.byte::<{ N as u8 }>()), after);
            });
        } else {
            for_contexts!(CLEANUP, SIGNS, N => {
                unit.states[N] = unit.states[N].add_8(self.lanes_in[N] & change);
            });
        }
        // the symbol, all ones for a 1
        let symbol = self.state ^ is_unlikely;
        let symbol = if SIGNS { symbol ^ self.context } else { symbol };
        // SAFETY: the unit has registers.
        let symbol = unsafe { <K::Lanes>::zero() }.is_above_8(symbol);
        if CLEANUP {
            self.next_phase::<SIGNS>(unit, look, symbol);
        } else if !SIGNS {
            // (those that waited for a sign still do, and keep their sample)
            unit.sign_due_bytes = unit.sign_due_bytes | symbol;
            unit.sign_due = masks_of(look, unit.sign_due_bytes);
            for g in 0..4 {
                unit.todo[g] = unit.todo[g] ^ self.around.sample[g].without(unit.sign_due[g]);
            }
        }
        if SIGNS {
            self.take_signs::<CLEANUP>(unit, look, symbol);
        }
    }

    /// Clean-up: what the next decision is about, and the samples that are done.
    #[inline(always)]
    fn next_phase<const SIGNS: bool>(&self, unit: &mut Unit<K>, look: &Look<K>, symbol: K::Lanes) {
        let index = unit.phase | symbol & look.byte::<4>() | self.column & look.byte::<8>();
        let next = &look.next[usize::from(SIGNS)];
        unit.phase = next.phase.pick(index);
        let done = <K::Way>::from_sample(words_of(look, next.done.pick(index)), &self.around);
        for g in 0..4 {
            unit.todo[g] = unit.todo[g].without(done[g]);
        }
    }

    /// Full steps: the samples whose sign has come are significant in their tile. In a significance pass, the neighbours that the scan has
    /// yet to reach are then for the pass; and the lanes that had a sample may have found one, which waits for its sign.
    #[inline(always)]
    fn take_signs<const CLEANUP: bool>(&self, unit: &mut Unit<K>, look: &Look<K>, symbol: K::Lanes) {
        if CLEANUP {
            <K::Way>::add(unit, look, &self.around.place, self.sign, symbol);
            return;
        }
        let signs = unit.sign_due_bytes;
        let ones = masks_of(look, symbol);
        unit.sign_due_bytes = symbol.without(signs);
        <K::Way>::add(unit, look, &self.around.place, signs, symbol);
        let after = look.after.look_up(<K::Way>::places(&self.around.place)) & signs;
        let after = <K::Way>::from_sample(words_of(look, after), &self.around);
        for g in 0..4 {
            let after = after[g].without(unit.barred[g]);
            let found = ones[g].without(unit.sign_due[g]);
            let left = unit.todo[g] ^ self.around.sample[g].without(found);
            unit.todo[g] = left | after;
            unit.visited[g] = unit.visited[g] | after;
            unit.sign_due[g] = found;
        }
    }
}
