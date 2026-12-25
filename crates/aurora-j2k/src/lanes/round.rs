//! A round: a light step and a full one of each unit, with their tile changes woven between the stages.
//!
//! A step waits half of its time: the window of a sample comes from its place, its context from the window, its state from the context. A
//! tile change is some hundred operations, most of them scalar, that no step under way waits for. So the two units go on together, and what
//! the one waits for is covered by the stages of the other and by the tile changes of both: 17 % less time than one thing after the other
//! (December 2026, one block in flight a lane).
//!
//! No rule gives the best order. This one was searched for: a model of a big core was given the instructions of twenty real rounds, and
//! tried thousands of orders that change no result; the best were then timed on real blocks. In all of these, a window and its context go
//! ahead of the last stages of the other unit, and the tile changes are spread over the gaps of a step. Against the best order found by
//! hand: x0.98 of the time on big cores, x0.97 on small ones, x0.99 with two threads on a core (2026-12-23). Orders that look as good are
//! up to 3 % worse: time any change of this one.
//!
//! There are always as many changes a round and unit: when fewer lanes are done with their tile, lanes that serve nobody make up the
//! number, so that nothing branches on how many they are. A lane that comes one too many waits for the next round.

use super::look::Look;
use super::registers::{Kind, Register, inlined};
use super::schedule::{Batch, Schedule};
use super::step::{FULL, LIGHT, Step};
use super::unit::{Unit, lanes_of, spare};
use super::visit::Tables;

/// Tile changes of a unit in a round: 3 for 16 lanes, 4 for 32. (With one less, one more or two more, the same blocks took longer: lanes
/// waited, or changes were for nobody.)
const fn changes(lanes: usize) -> usize {
    2 + lanes / 16
}
const MOST_CHANGES: usize = 4;

/// Rounds between two looks at which units have enough blocks: a microsecond or two.
const STRETCH: usize = 8;
/// Rounds between two fillings of the codes. After four, seven lanes in a thousand rounds have run short of bits, and are filled one by one
/// (`Unit::fill_short_ones`); after eight, it would be one a round.
const FILLING: usize = 4;
const _: () = assert!(STRETCH.is_multiple_of(FILLING));

/// The two units, and what their tile changes look up.
pub struct Units<K: Kind> {
    pub significance: Unit<K>,
    pub cleanup: Unit<K>,
    known: Known<K>,
}

/// What both units look up, and that never changes.
#[repr(C, align(64))]
pub struct Known<K: Kind> {
    look: Look<K>,
    pub tables: Tables,
}

impl<K: Kind> Units<K> {
    /// # Safety
    /// This processor is a `K`.
    pub unsafe fn new() -> Box<Units<K>> {
        // SAFETY: asked of the caller.
        let (significance, cleanup, look) = unsafe { (Unit::new(), Unit::new(), Look::new()) };
        Box::new(Units {
            significance,
            cleanup,
            known: Known {
                look,
                tables: const { Tables::new(K::LANES) },
            },
        })
    }

    pub fn of(&mut self, cleanup: bool) -> (&mut Unit<K>, &Known<K>) {
        (if cleanup { &mut self.cleanup } else { &mut self.significance }, &self.known)
    }
}

/// What a unit has under way in the middle of a round.
struct UnderWay<K: Kind, const CLEANUP: bool> {
    step: Step<K>,
    /// The lanes that change their tile in this round.
    changing: [usize; MOST_CHANGES],
    /// Those of them that have found no other tile near theirs.
    over: u32,
}

/// The stages of a step, and those of the tile changes, for the unit that is given: always the one that `self` was made for.
///
/// # Safety
/// For those that ask for it: the blocks of the lanes are where they were when they got them, and nobody else holds them; what is
/// known is that of the unit.
impl<K: Kind, const CLEANUP: bool> UnderWay<K, CLEANUP> {
    const CHANGES: usize = changes(K::LANES);
    const ENOUGH: () = assert!(Self::CHANGES <= spare(K::LANES) && Self::CHANGES <= MOST_CHANGES);

    /// For a unit that begins some rounds.
    #[inline(always)]
    fn new() -> Self {
        const { Self::ENOUGH }
        UnderWay {
            // SAFETY: a unit has the registers of a `K`.
            step: unsafe { Step::new() },
            changing: [K::LANES; MOST_CHANGES],
            over: 0,
        }
    }

    #[inline(always)]
    fn window<const SIGNS: bool>(&mut self, unit: &Unit<K>, known: &Known<K>) {
        self.step.window::<CLEANUP, SIGNS>(unit, &known.look)
    }
    #[inline(always)]
    fn context<const SIGNS: bool>(&mut self, unit: &Unit<K>, known: &Known<K>) {
        self.step.context::<CLEANUP, SIGNS>(unit, &known.look)
    }
    #[inline(always)]
    fn entry<const SIGNS: bool>(&mut self, unit: &Unit<K>, known: &Known<K>) {
        self.step.entry::<CLEANUP, SIGNS>(unit, &known.look)
    }
    #[inline(always)]
    fn decide(&mut self, unit: &mut Unit<K>, known: &Known<K>) {
        self.step.decide(unit, &known.look)
    }
    #[inline(always)]
    unsafe fn settle<const SIGNS: bool>(&mut self, unit: &mut Unit<K>, known: &Known<K>) {
        self.step.settle::<CLEANUP, SIGNS>(unit, &known.look);
        if unit.short(&known.look) {
            // SAFETY: asked of the caller.
            unsafe { unit.fill_short_ones() }
        }
    }
    /// A step from one end to the other.
    #[inline(always)]
    unsafe fn step<const SIGNS: bool>(&mut self, unit: &mut Unit<K>, known: &Known<K>) {
        self.window::<SIGNS>(unit, known);
        self.context::<SIGNS>(unit, known);
        self.entry::<SIGNS>(unit, known);
        self.decide(unit, known);
        // SAFETY: asked of the caller.
        unsafe { self.settle::<SIGNS>(unit, known) }
    }

    /// Which lanes change their tile.
    #[inline(always)]
    fn choose(&mut self, unit: &Unit<K>, known: &Known<K>) {
        let mut idle = u64::from(unit.idle()) | known.tables.nobody;
        for lane in &mut self.changing[..Self::CHANGES] {
            *lane = idle.trailing_zeros() as usize;
            idle &= idle - 1;
        }
    }
    /// Lane `N` of these leaves its tile, if there is one.
    #[inline(always)]
    unsafe fn leave<const N: usize>(&mut self, unit: &mut Unit<K>, known: &Known<K>) {
        if N < Self::CHANGES {
            let lane = self.changing[N];
            // SAFETY: asked of the caller. The lane has a block, or serves nobody.
            if !unsafe { unit.leave_tile::<CLEANUP>(&known.tables, lane) } {
                // (those that serve nobody always have a next one)
                self.over |= 1 << lane;
            }
        }
    }
    /// It goes to its next tile.
    #[inline(always)]
    unsafe fn go<const N: usize>(&mut self, unit: &mut Unit<K>, known: &Known<K>) {
        if N < Self::CHANGES {
            // SAFETY: asked of the caller; the lane has left its tile.
            unsafe { unit.arrive::<CLEANUP>(&known.tables, self.changing[N]) }
        }
    }
}

/// Keeps the frame of the function that it is compiled into at a multiple of the size of a register, and so the registers that it puts
/// aside there. The compiler finds out that it needs some when it is too late to ask for that: with 32 bytes, the frame has then the 16 of
/// any other, and in half of the calls every other register lies across two lines of the cache (x0.99 on big cores, nothing on small ones;
/// 2026-12-23).
///
/// # Safety
/// This processor is a `K`.
#[inline(always)]
unsafe fn align_frame<K: Kind>() {
    // SAFETY: asked of the caller.
    std::hint::black_box(&unsafe { <K::Lanes>::zero() });
}

/// Rounds of the two units, half a round apart: while one changes its tiles, the other computes.
///
/// # Safety
/// The cells of the batch are as `Lanes::feed` asks.
pub unsafe fn both<K: Kind>(units: &mut Units<K>, schedule: &mut Schedule<K>, batch: &mut Batch) {
    // SAFETY: the units have the registers of a `K`; the rest is asked of the caller.
    unsafe {
        K::with(
            #[inline(always)]
            move || rounds_of_both(units, schedule, batch),
        )
    }
}
/// # Safety
/// That of [`both`].
#[inline(always)]
unsafe fn rounds_of_both<K: Kind>(units: &mut Units<K>, schedule: &mut Schedule<K>, batch: &mut Batch) {
    // SAFETY: the units have the registers of a `K`.
    unsafe { align_frame::<K>() }
    // (each changes its tile once a round at most)
    units.significance.paths.rest(K::LANES, STRETCH);
    units.cleanup.paths.rest(K::LANES, STRETCH);
    let mut significance = UnderWay::<K, false>::new();
    let mut cleanup = UnderWay::<K, true>::new();
    // SAFETY: asked of the caller; the blocks are those of `schedule`, which touches none that a lane has. A lane that is given a block in
    // the middle of a step has nothing to decide in it. The step that is under way at the end has changed nothing yet, and is dropped.
    unsafe {
        cleanup.window::<FULL>(&units.cleanup, &units.known);
        cleanup.context::<FULL>(&units.cleanup, &units.known);
        for round in 1..=STRETCH {
            if batch.news {
                schedule.fill_lanes(units, batch);
            }
            significance.window::<LIGHT>(&units.significance, &units.known);
            significance.context::<LIGHT>(&units.significance, &units.known);
            cleanup.entry::<FULL>(&units.cleanup, &units.known);
            cleanup.decide(&mut units.cleanup, &units.known);
            cleanup.settle::<FULL>(&mut units.cleanup, &units.known);
            if round % FILLING == 0 {
                units.cleanup.fill(&units.known.look);
            }
            cleanup.choose(&units.cleanup, &units.known);
            significance.entry::<LIGHT>(&units.significance, &units.known);
            significance.decide(&mut units.significance, &units.known);
            cleanup.leave::<0>(&mut units.cleanup, &units.known);
            cleanup.leave::<1>(&mut units.cleanup, &units.known);
            significance.settle::<LIGHT>(&mut units.significance, &units.known);
            significance.window::<FULL>(&units.significance, &units.known);
            cleanup.leave::<2>(&mut units.cleanup, &units.known);
            significance.context::<FULL>(&units.significance, &units.known);
            cleanup.leave::<3>(&mut units.cleanup, &units.known);
            significance.entry::<FULL>(&units.significance, &units.known);
            cleanup.go::<0>(&mut units.cleanup, &units.known);
            cleanup.go::<1>(&mut units.cleanup, &units.known);
            cleanup.go::<2>(&mut units.cleanup, &units.known);
            cleanup.go::<3>(&mut units.cleanup, &units.known);
            if cleanup.over != 0 {
                schedule.passes_over::<true>(units, std::mem::take(&mut cleanup.over), batch);
            }
            significance.decide(&mut units.significance, &units.known);
            significance.settle::<FULL>(&mut units.significance, &units.known);
            if round % FILLING == 0 {
                units.significance.fill(&units.known.look);
            }
            significance.choose(&units.significance, &units.known);
            cleanup.window::<LIGHT>(&units.cleanup, &units.known);
            cleanup.context::<LIGHT>(&units.cleanup, &units.known);
            cleanup.entry::<LIGHT>(&units.cleanup, &units.known);
            significance.leave::<0>(&mut units.significance, &units.known);
            significance.leave::<1>(&mut units.significance, &units.known);
            significance.leave::<2>(&mut units.significance, &units.known);
            significance.leave::<3>(&mut units.significance, &units.known);
            significance.go::<0>(&mut units.significance, &units.known);
            cleanup.decide(&mut units.cleanup, &units.known);
            cleanup.settle::<LIGHT>(&mut units.cleanup, &units.known);
            significance.go::<1>(&mut units.significance, &units.known);
            significance.go::<2>(&mut units.significance, &units.known);
            significance.go::<3>(&mut units.significance, &units.known);
            if significance.over != 0 {
                schedule.passes_over::<false>(units, std::mem::take(&mut significance.over), batch);
            }
            cleanup.window::<FULL>(&units.cleanup, &units.known);
            cleanup.context::<FULL>(&units.cleanup, &units.known);
        }
    }
}

/// Rounds of one unit alone. Its tile changes go into its own full step, which the lanes concerned miss.
///
/// # Safety
/// That of [`both`].
pub unsafe fn one<K: Kind, const CLEANUP: bool>(units: &mut Units<K>, schedule: &mut Schedule<K>, batch: &mut Batch) {
    // SAFETY: the units have the registers of a `K`; the rest is asked of the caller.
    unsafe {
        K::with(
            #[inline(always)]
            move || rounds_of_one::<K, CLEANUP>(units, schedule, batch),
        )
    }
}
/// # Safety
/// That of [`both`].
#[inline(always)]
unsafe fn rounds_of_one<K: Kind, const CLEANUP: bool>(units: &mut Units<K>, schedule: &mut Schedule<K>, batch: &mut Batch) {
    // SAFETY: the units have the registers of a `K`.
    unsafe { align_frame::<K>() }
    units.of(CLEANUP).0.paths.rest(K::LANES, STRETCH);
    let mut under_way = UnderWay::<K, CLEANUP>::new();
    for round in 1..=STRETCH {
        // SAFETY: that of `both`.
        unsafe {
            if batch.news {
                schedule.fill_lanes(units, batch);
            }
            let (unit, known) = units.of(CLEANUP);
            under_way.step::<LIGHT>(unit, known);
            under_way.window::<FULL>(unit, known);
            under_way.choose(unit, known);
            under_way.context::<FULL>(unit, known);
            under_way.leave::<0>(unit, known);
            under_way.leave::<1>(unit, known);
            under_way.leave::<2>(unit, known);
            under_way.leave::<3>(unit, known);
            under_way.go::<0>(unit, known);
            under_way.go::<1>(unit, known);
            under_way.go::<2>(unit, known);
            under_way.go::<3>(unit, known);
            under_way.entry::<FULL>(unit, known);
            under_way.decide(unit, known);
            under_way.settle::<FULL>(unit, known);
            if round % FILLING == 0 {
                unit.fill(&known.look);
            }
            if under_way.over != 0 {
                schedule.passes_over::<CLEANUP>(units, std::mem::take(&mut under_way.over), batch);
            }
        }
    }
}

/// The lanes of a unit decide what is left of their tiles, and no more, and leave them.
///
/// # Safety
/// That of [`both`].
#[inline(never)]
pub unsafe fn halt<K: Kind, const CLEANUP: bool>(units: &mut Units<K>) {
    let (unit, known) = units.of(CLEANUP);
    let work = inlined(
        #[inline(always)]
        move || {
            let mut under_way = UnderWay::<K, CLEANUP>::new();
            let mut round = 0;
            // SAFETY: asked of the caller. A lane that has nothing left in its tile decides nothing more.
            unsafe {
                while unit.idle() != unit.live {
                    under_way.step::<LIGHT>(unit, known);
                    under_way.step::<FULL>(unit, known);
                    round += 1;
                    if round % FILLING == 0 {
                        unit.fill(&known.look);
                    }
                }
                for lane in lanes_of(unit.live) {
                    unit.put_back::<CLEANUP>(&known.tables, lane);
                }
            }
        },
    );
    // SAFETY: the unit has the registers of a `K`.
    unsafe { K::with(work) }
}
