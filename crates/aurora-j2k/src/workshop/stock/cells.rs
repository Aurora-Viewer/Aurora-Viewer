//! The cells of the blocks that are being decoded, or that wait for their strips.
//!
//! They are common: a block is decoded by one worker, and the last strip that reads it may be made by another. A worker has some of its
//! own, so that a cell goes from hand to hand without a lock most of the time.

use super::lock;
use crate::block::Cell;
use crate::memory::Field;
use std::ptr::NonNull;
use std::sync::Mutex;

/// Cells that a worker keeps for itself, and how many move at once from or to the common ones.
const OWN: usize = 48;
const MOVE: usize = 16;
/// Cells in a lot: a bit of a word each.
const LOT: usize = 64;

/// A cell that nobody else knows.
struct Free(NonNull<Cell>);

// SAFETY: plain memory of whoever has it.
unsafe impl Send for Free {}

/// Cells that lie side by side, and which of them are free.
pub struct Lot {
    field: Field,
    free: u64,
}

impl Lot {
    fn new() -> Lot {
        Lot {
            field: Field::new(LOT * size_of::<Cell>()),
            free: !0,
        }
    }

    fn start(&self) -> usize {
        self.field.as_ptr() as usize
    }

    fn holds(&self, cell: usize) -> bool {
        cell.wrapping_sub(self.start()) < LOT * size_of::<Cell>()
    }

    /// The lowest free one.
    fn take(&mut self) -> Option<Free> {
        let number = self.free.trailing_zeros() as usize;
        self.free &= self.free.checked_sub(1)?;
        // SAFETY: the field has room for `LOT` of them, on addresses that suit them: it starts where a page does.
        NonNull::new(unsafe { self.field.as_ptr().cast::<Cell>().add(number) }).map(Free)
    }

    fn give(&mut self, cell: usize) {
        self.free |= 1 << ((cell - self.start()) / size_of::<Cell>())
    }
}

/// All the cells: those that are free, and those that somebody has. The lowest free one is the next one taken: so what a few textures need
/// lies together, and the lots above are free, whatever an arrival has mixed up.
pub struct Lots {
    /// The lowest address first.
    all: Vec<Lot>,
    /// No lot before this one has a free cell.
    first: usize,
    /// How many cells are free; and how few were at once since [`Lots::unused`] was last asked.
    free: usize,
    unused: usize,
}

impl Lots {
    pub const fn new() -> Lots {
        Lots {
            all: Vec::new(),
            first: 0,
            free: 0,
            unused: 0,
        }
    }

    fn take(&mut self, count: usize, to: &mut Vec<Free>) {
        while self.free < count {
            let lot = Lot::new();
            let place = self.all.partition_point(|other| other.start() < lot.start());
            self.all.insert(place, lot);
            self.first = self.first.min(place);
            self.free += LOT;
        }
        let mut left = count;
        while left > 0 {
            match self.all[self.first].take() {
                Some(cell) => {
                    to.push(cell);
                    left -= 1;
                }
                None => self.first += 1,
            }
        }
        self.free -= count;
        self.unused = self.unused.min(self.free);
    }

    fn give(&mut self, cells: impl Iterator<Item = Free>) {
        let mut place = 0;
        for cell in cells {
            let cell = cell.0.as_ptr() as usize;
            // (its neighbours come with it, more often than not)
            if !self.all.get(place).is_some_and(|lot| lot.holds(cell)) {
                place = self.all.partition_point(|lot| lot.start() <= cell) - 1;
            }
            self.all[place].give(cell);
            self.first = self.first.min(place);
            self.free += 1;
        }
    }

    /// Whole lots that nobody has needed since this was last asked, for whoever drops them once the lock is open again.
    pub fn unused(&mut self) -> Vec<Lot> {
        self.shrink(self.unused)
    }

    /// All lots of which no cell is taken.
    pub fn idle(&mut self) -> Vec<Lot> {
        self.shrink(self.free)
    }

    /// Lots that are free, the highest ones, `most` cells in all at most.
    fn shrink(&mut self, mut most: usize) -> Vec<Lot> {
        let mut gone = vec![];
        for place in (0..self.all.len()).rev() {
            if most < LOT {
                break;
            }
            if self.all[place].free == !0 {
                gone.push(self.all.remove(place));
                most -= LOT;
                self.free -= LOT;
            }
        }
        (self.first, self.unused) = (0, self.free);
        gone
    }

    #[cfg(test)]
    pub fn count_free(&self) -> usize {
        self.free
    }
}

/// Those of a worker, for as long as it works.
pub struct Cells {
    own: Vec<Free>,
    common: &'static Mutex<Lots>,
}

impl Cells {
    pub const fn new(common: &'static Mutex<Lots>) -> Cells {
        Cells { own: Vec::new(), common }
    }

    /// A cell, whatever it holds. It comes back by `give`, to any thread.
    pub fn take(&mut self) -> *mut Cell {
        loop {
            if let Some(cell) = self.own.pop() {
                return cell.0.as_ptr();
            }
            lock(self.common).take(MOVE, &mut self.own);
        }
    }

    /// # Safety
    /// `cell` comes from a `take` of the same common ones, comes back once, and nobody touches it any more.
    pub unsafe fn give(&mut self, cell: *mut Cell) {
        self.own.extend(NonNull::new(cell).map(Free));
        // the oldest ones: they are cold
        if self.own.len() > OWN + MOVE {
            self.put_back(MOVE)
        }
    }

    /// The first ones go to the common stock.
    fn put_back(&mut self, count: usize) {
        lock(self.common).give(self.own.drain(..count))
    }

    /// All of them do: this thread has nothing more to do.
    pub fn leave(&mut self) {
        if !self.own.is_empty() {
            self.put_back(self.own.len())
        }
    }

    /// Somebody has needed one.
    #[cfg(test)]
    pub fn use_one(&mut self) {
        let cell = self.take();
        // SAFETY: from there, and once.
        unsafe { self.give(cell) }
    }
}

impl Drop for Cells {
    fn drop(&mut self) {
        self.leave()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::witness::blocks::Dice;

    fn some_lots() -> &'static Mutex<Lots> {
        Box::leak(Box::new(Mutex::new(Lots::new())))
    }

    /// Whoever has a cell has it alone, wherever it comes back.
    #[test]
    fn a_cell_belongs_to_one_at_a_time() {
        let common = some_lots();
        let away = Mutex::new(vec![]);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let away = &away;
                scope.spawn(move || {
                    let mut dice = Dice::new(thread as u64);
                    let mut cells = Cells::new(common);
                    let mut held = vec![];
                    for _ in 0..4000 {
                        if held.len() < 200 && dice.below(100) < 52 {
                            let cell = cells.take();
                            // SAFETY: ours until it is given back.
                            unsafe { (*cell).0[7] = thread }
                            held.push(cell as usize);
                        } else if let Some(cell) = (!held.is_empty()).then(|| held.swap_remove(dice.below(held.len()))) {
                            let cell = cell as *mut Cell;
                            // SAFETY: as above.
                            assert_eq!(unsafe { (*cell).0[7] }, thread);
                            // SAFETY: it comes from there, and goes once.
                            unsafe { cells.give(cell) }
                        }
                        if dice.one_in(500) {
                            drop(lock(common).unused())
                        }
                    }
                    lock(away).extend(held);
                });
            }
        });
        let away = away.into_inner().expect("nobody has panicked");
        let lots = lock(common);
        let free: u32 = lots.all.iter().map(|lot| lot.free.count_ones()).sum();
        assert_eq!(lots.free, free as usize, "it has lost count");
        assert_eq!(lots.free + away.len(), LOT * lots.all.len());
        drop(lots);
        // on another thread than the one that took them
        let mut cells = Cells::new(common);
        for cell in away {
            // SAFETY: they come from there, and nobody else has them any more.
            unsafe { cells.give(cell as *mut Cell) }
        }
        drop(cells);
        let mut lots = lock(common);
        drop(lots.idle());
        assert_eq!((lots.free, lots.all.len()), (0, 0));
    }

    /// One cell of each lot is taken: the others go on serving, and the lots go once it comes back.
    #[test]
    fn what_a_few_need_lies_together() {
        let common = some_lots();
        let mut cells = Cells::new(common);
        let mut all: Vec<usize> = (0..10 * LOT).map(|_| cells.take() as usize).collect();
        all.sort_unstable();
        let kept: Vec<usize> = all.iter().copied().step_by(LOT).collect();
        for cell in all.into_iter().filter(|cell| !kept.contains(cell)) {
            // SAFETY: from there, and once.
            unsafe { cells.give(cell as *mut Cell) }
        }
        cells.leave();
        assert_eq!(lock(common).all.len(), 10);
        assert!(lock(common).idle().is_empty());
        for cell in &kept[1..] {
            // SAFETY: as above.
            unsafe { cells.give(*cell as *mut Cell) }
        }
        cells.leave();
        assert_eq!(lock(common).idle().len(), 9);
        // the next ones come from the lot that is there, so many at once
        let more: Vec<usize> = (0..LOT - MOVE).map(|_| cells.take() as usize).collect();
        assert_eq!(lock(common).all.len(), 1);
        for cell in more.into_iter().chain([kept[0]]) {
            // SAFETY: as above.
            unsafe { cells.give(cell as *mut Cell) }
        }
        cells.leave();
        // most of them were needed since, then one: the lot stays until nobody has
        assert!(lock(common).unused().is_empty());
        cells.use_one();
        cells.leave();
        assert!(lock(common).unused().is_empty());
        assert_eq!(lock(common).unused().len(), 1);
        assert_eq!(lock(common).count_free(), 0);
    }
}
