//! Memory taken straight from the system: for what is large, and for what goes from one thread to another.
//!
//! The allocator of a program keeps what a thread has asked for near that thread, long after somebody gave it back. Measured in December
//! 2026 with that of the viewer (mimalloc 2), 20 threads, an arrival of 2 000 textures: 472 MB more are promised to the program, 616 MB
//! after six arrivals, and 450 to 500 MB of them stay even when every thread drops all that it has. What is taken here goes back for good:
//! what nobody has needed for a while ([`give_back_unused`]), and all of it once nobody works any more ([`give_back`]).
//!
//! It is cut into LANDS: addresses reserved in one go, that cost nothing, and whose pages are asked for when they first serve. A [`Field`]
//! is the lowest piece of a land that is free and large enough: so the pages that are there already serve again, and those of the top of a
//! land only when most of it is taken. [`List`], [`Owned`] and [`Ground`] put values in fields.

mod system;
#[cfg(test)]
mod tests;
mod units;
mod values;

pub use values::{Ground, List, Owned, Plain};

use std::ops::Range;
use std::ptr::NonNull;
use std::sync::{Mutex, MutexGuard, PoisonError};
use units::Units;

/// Fields start and end on multiples of this: a page of most systems, or some of them.
const UNIT: usize = 16 << 10;
/// Pages are asked for by so many units at least: a call for each field would be too many.
const STEP: usize = 64;
/// What goes back to the system in one call, in units: nobody waits longer than that for the lock.
const PORTION: usize = 256;

/// Addresses reserved in one go.
struct Land {
    at: usize,
    units: usize,
    /// What is free, from the lowest up; two of them never touch.
    holes: Vec<Range<usize>>,
    /// Units whose pages are there; and those among them that nobody has had yet: they hold zeros. (Nobody looks at the second one where
    /// there is no page.)
    are_there: Units,
    are_clean: Units,
    /// How many are there and free.
    idle: usize,
}

impl Land {
    fn new(units: usize) -> Option<Land> {
        Some(Land {
            at: system::reserve(units * UNIT)?,
            units,
            holes: vec![Range { start: 0, end: units }],
            are_there: Units::none(units),
            are_clean: Units::none(units),
            idle: 0,
        })
    }

    /// The first units of the lowest hole that has so many, with their pages. `None`: there is no such hole. An error: the system has no
    /// more pages.
    fn take(&mut self, count: usize) -> Option<Result<usize, NoPages>> {
        let hole = self.holes.iter().position(|hole| hole.len() >= count)?;
        let Range { start, end } = self.holes[hole];
        let taken = start..start + count;
        while let Some(missing) = self.are_there.first_run(taken.clone(), false) {
            // (some more, if they are free and not there either)
            let most = end.min(missing.start + STEP).max(missing.end);
            let until = self.are_there.first(missing.end..most, true).unwrap_or(most);
            let new = missing.start..until;
            if !system::commit(self.at + new.start * UNIT, new.len() * UNIT) {
                return Some(Err(NoPages));
            }
            self.are_there.set(new.clone(), true);
            self.idle += new.len();
            self.are_clean.set(new, true);
        }
        self.idle -= count;
        if taken.end == end {
            self.holes.remove(hole);
        } else {
            self.holes[hole].start = taken.end;
        }
        Some(Ok(start))
    }

    /// These units are free again.
    fn free(&mut self, units: Range<usize>) {
        self.idle += self.are_there.count(units.clone());
        let next = self.holes.partition_point(|hole| hole.start < units.start);
        let joins_before = next > 0 && self.holes[next - 1].end == units.start;
        let joins_after = self.holes.get(next).is_some_and(|hole| hole.start == units.end);
        match (joins_before, joins_after) {
            (true, true) => self.holes[next - 1].end = self.holes.remove(next).end,
            (true, false) => self.holes[next - 1].end = units.end,
            (false, true) => self.holes[next].start = units.start,
            (false, false) => self.holes.insert(next, units),
        }
    }

    /// Takes idle units out of everybody's reach until they are freed: their pages may go meanwhile.
    fn withdraw(&mut self, units: Range<usize>) {
        let holds = |hole: &Range<usize>| hole.start <= units.start && units.end <= hole.end;
        let number = self.holes.iter().position(holds).expect("they are free");
        let hole = self.holes[number].clone();
        let left = [hole.start..units.start, units.end..hole.end];
        self.holes.splice(number..=number, left.into_iter().filter(|hole| !hole.is_empty()));
        self.idle -= units.len();
    }

    fn is_empty(&self) -> bool {
        self.holes == [Range { start: 0, end: self.units }]
    }

    /// The addresses go back too. (Nothing of it is taken, and nobody can take any of it any more: it is out of the lands.)
    fn release(self) {
        assert!(self.is_empty(), "somebody has a part of this land");
        // SAFETY: as said, and it is all that one `reserve` gave.
        unsafe { system::release(self.at, self.units * UNIT) }
    }

    /// The highest idle units that lie side by side, `most` at most.
    fn highest_idle(&self, most: usize) -> Option<Range<usize>> {
        let in_hole = |hole: &Range<usize>| Some((hole.start, self.are_there.last(hole.clone(), true)?));
        let (start, last) = self.holes.iter().rev().find_map(in_hole)?;
        let lowest = start.max((last + 1).saturating_sub(most));
        let gap = self.are_there.last(lowest..last, false);
        Some(gap.map_or(lowest, |unit| unit + 1)..last + 1)
    }
}

/// The system has no more pages to give.
struct NoPages;

/// Lands that fields are taken from.
struct Lands(Mutex<Several>);

struct Several {
    lands: Vec<Land>,
    /// The fewest units that were idle at once since that was last asked: nobody has needed so many.
    unused: usize,
}

impl Several {
    fn idle(&self) -> usize {
        self.lands.iter().map(|land| land.idle).sum()
    }
}

/// Those of the program.
static LANDS: Lands = Lands::new();

/// The pages of the program that nobody has needed since this was last asked go back to the system, whoever works meanwhile, for as long as
/// `goes_on` says so: as many as were always idle, the highest ones, for the lowest serve first.
pub fn give_back_unused(goes_on: impl Fn() -> bool) {
    LANDS.give_back_unused(goes_on)
}

/// All the pages that nobody has go back.
pub fn give_back(goes_on: impl Fn() -> bool) {
    LANDS.give_back(goes_on)
}

/// Memory of its owner alone, until it is dropped, on any thread. It holds what the one before left there.
pub struct Field {
    at: NonNull<u8>,
    size: usize,
    lands: &'static Lands,
}

// SAFETY: plain memory, that belongs to whoever has the field.
unsafe impl Send for Field {}
// SAFETY: as above; what is written through the pointer is up to the owner.
unsafe impl Sync for Field {}

impl Field {
    /// `size` bytes, or a little more.
    pub fn new(size: usize) -> Field {
        LANDS.field(size, false)
    }

    /// The same with nothing but zeros. (Pages that nobody touches cost next to nothing.)
    pub fn zeros(size: usize) -> Field {
        LANDS.field(size, true)
    }

    pub fn as_ptr(&self) -> *mut u8 {
        self.at.as_ptr()
    }

    /// Bytes that there are.
    pub fn size(&self) -> usize {
        self.size
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        self.lands.take_back(self.at.as_ptr() as usize, self.size)
    }
}

impl Lands {
    const fn new() -> Lands {
        Lands(Mutex::new(Several {
            lands: Vec::new(),
            unused: 0,
        }))
    }

    /// (Nothing panics while it is held, but for want of memory: what a panic would leave is whole.)
    fn lock(&self) -> MutexGuard<'_, Several> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// See [`Field::new`] and [`Field::zeros`].
    fn field(&'static self, size: usize, zeros: bool) -> Field {
        let units = size.div_ceil(UNIT).max(1);
        let mut all = self.lock();
        let found = all.lands.iter_mut().enumerate();
        let found = found
            .map(|(number, land)| Some((number, land.take(units)?)))
            .find_map(|found| found);
        let (number, taken) = found.unwrap_or_else(|| {
            let land = Land::new(units.max(system::LAND / UNIT));
            let mut land = land.unwrap_or_else(|| no_memory(size));
            let taken = land.take(units).expect("a new land has room for what it was made for");
            all.lands.push(land);
            (all.lands.len() - 1, taken)
        });
        let Ok(start) = taken else {
            drop(all);
            no_memory(size)
        };
        all.unused = all.unused.min(all.idle());
        let land = &mut all.lands[number];
        let at = NonNull::new((land.at + start * UNIT) as *mut u8).expect("no land starts at address 0");
        // what somebody had before
        let mut used = vec![];
        let mut rest = start..start + units;
        while let Some(run) = land.are_clean.first_run(rest.clone(), false).filter(|_| zeros) {
            rest.start = run.end;
            used.push(run);
        }
        land.are_clean.set(start..start + units, false);
        drop(all);
        for run in used {
            // SAFETY: these pages are there, and nobody else has them from now on.
            unsafe { at.add((run.start - start) * UNIT).write_bytes(0, run.len() * UNIT) }
        }
        Field {
            at,
            size: units * UNIT,
            lands: self,
        }
    }

    /// The field at this address goes.
    fn take_back(&self, at: usize, size: usize) {
        let mut all = self.lock();
        let holds = |land: &Land| (land.at..land.at + land.units * UNIT).contains(&at);
        // (always found: a land stays as long as something of it is taken)
        let Some(number) = all.lands.iter().position(holds) else { return };
        let land = &mut all.lands[number];
        let start = (at - land.at) / UNIT;
        land.free(start..start + size / UNIT);
        // one that was made for a single large field serves nobody else
        if land.units * UNIT > system::LAND && land.is_empty() {
            let land = all.lands.swap_remove(number);
            drop(all);
            land.release()
        }
    }

    /// See [`give_back_unused`].
    fn give_back_unused(&self, goes_on: impl Fn() -> bool) {
        let mut all = self.lock();
        let idle = all.idle();
        let unused = std::mem::replace(&mut all.unused, idle);
        drop(all);
        self.shrink(unused, &goes_on)
    }

    /// See [`give_back`].
    fn give_back(&self, goes_on: impl Fn() -> bool) {
        let idle = self.lock().idle();
        self.shrink(idle, &goes_on);
        // lands of which nothing is taken serve no more, but for the first
        while goes_on() {
            let mut all = self.lock();
            let Some(number) = (1..all.lands.len()).rev().find(|&number| all.lands[number].is_empty()) else {
                return;
            };
            let land = all.lands.swap_remove(number);
            drop(all);
            land.release()
        }
    }

    /// So many idle units, the highest ones, go back to the system. Others may take fields meanwhile: they never wait for the system.
    fn shrink(&self, mut count: usize, goes_on: &impl Fn() -> bool) {
        while count > 0 && goes_on() {
            let mut all = self.lock();
            let highest = |(number, land): (usize, &Land)| Some((number, land.highest_idle(count.min(PORTION))?));
            let Some((number, units)) = all.lands.iter().enumerate().rev().find_map(highest) else {
                return;
            };
            // they are taken until they are gone
            all.lands[number].withdraw(units.clone());
            all.unused = all.unused.min(all.idle());
            let at = all.lands[number].at;
            drop(all);
            // SAFETY: nobody has these pages, and nobody can take them before they are free again.
            let are_gone = unsafe { system::decommit(at + units.start * UNIT, units.len() * UNIT) };
            count -= units.len();
            // (it is still there: a part of it was taken)
            if let Some(land) = self.lock().lands.iter_mut().find(|land| land.at == at) {
                land.are_there.set(units.clone(), !are_gone);
                land.free(units);
            }
            if !are_gone {
                return;
            }
        }
    }
}

/// The system has nothing left to give: what the program does when it lacks memory.
#[cold]
fn no_memory(size: usize) -> ! {
    match std::alloc::Layout::from_size_align(size.max(1), UNIT) {
        Ok(layout) => std::alloc::handle_alloc_error(layout),
        Err(_) => panic!("no memory of {size} bytes"),
    }
}
