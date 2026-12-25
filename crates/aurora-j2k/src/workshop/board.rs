//! The textures that all workers share, the most urgent first.
//!
//! Its lock is held to look through a few textures, never during any work. What a worker asks between two blocks is in the [`Signals`].

use super::held::Held;
use super::machines::Load;
use super::signals::Signals;
use super::site::Site;
use super::stock::lock;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Board {
    /// Those that are not over.
    textures: Mutex<Vec<Held>>,
    pub signals: Arc<Signals>,
}

/// A texture that has blocks to start: its place in the order of all of them, and what the workers had spent on others when it was opened.
pub type Waits = (usize, u64);

/// What there is to start there.
pub struct Look {
    /// The texture whose next block should start first; and the least urgent one that has some.
    pub first: Option<Held>,
    pub last: Option<Held>,
    /// The most urgent one that has some.
    pub oldest: Option<Waits>,
    /// What comes to each worker.
    pub share: Load,
}

impl Board {
    /// `workers`: how many there are.
    pub fn look(&self, workers: usize) -> Look {
        let textures = lock(&self.textures);
        let (mut first, mut soonest, mut last, mut oldest) = (None, i64::MAX, None, None);
        let (mut load, mut workers) = (Load::default(), workers.max(1));
        for site in textures.iter() {
            // (those that were called for it may not be there yet)
            workers = workers.max(site.crew);
            let own = site.load();
            if own.blocks == 0 {
                continue;
            }
            load += own;
            let hour = site.hour();
            if hour < soonest {
                (first, soonest) = (Some(site), hour);
            }
            last = Some(site);
            oldest = oldest.or_else(|| Some(site.waits()));
        }
        Look {
            first: first.cloned(),
            last: last.cloned(),
            oldest,
            share: load.each(workers),
        }
    }

    pub fn put_up(&self, site: Held) {
        let mut textures = lock(&self.textures);
        let place = textures.partition_point(|other| other.asked().number <= site.asked().number);
        textures.insert(place, site);
    }

    pub fn take_down(&self, site: &Held) {
        let mut textures = lock(&self.textures);
        let place = textures.iter().position(|other| other.is_same(site));
        let gone = place.map(|place| textures.remove(place));
        // (its memory is seen to without the lock)
        drop(textures);
        drop(gone);
    }

    /// The most urgent one that is like that.
    pub fn find(&self, is_wanted: impl Fn(&Site) -> bool) -> Option<Held> {
        lock(&self.textures).iter().find(|site| is_wanted(site)).cloned()
    }

    /// Pieces there that nobody has taken, ready or not.
    pub fn coming(&self) -> usize {
        lock(&self.textures).iter().map(|site| site.coming()).sum()
    }

    /// Somebody would find something to do there now.
    pub fn has_work(&self) -> bool {
        lock(&self.textures).iter().any(|site| site.has_blocks() || site.has_pieces())
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        lock(&self.textures).len()
    }
}

#[cfg(test)]
mod tests {
    use super::super::asked::{Asked, To};
    use super::super::hand::Tools;
    use super::super::site::Bounds;
    use super::super::stock::STOCK;
    use super::super::tests::{file, order};
    use super::*;

    /// The texture that the source has given as number `number`, on its way to the board. They all have the same blocks.
    fn opened(board: &Board, number: usize, crew: usize) -> Held {
        let asked = Asked::new(order(&file(1, [200, 300], 3, false)), To::Source(0), number);
        let mut held = Held::new(&STOCK);
        let site = held.alone().expect("nobody else has it");
        assert!(site.open(&asked, Bounds::USUAL, &mut Tools::new(&STOCK)).is_ok());
        site.crew = crew;
        site.share(&board.signals, false, 7);
        held
    }

    fn start_all(site: &Site) {
        while site.take().is_some() {}
    }

    /// The hours tell which block starts first, the places which texture is the most urgent.
    #[test]
    fn what_there_is_to_start() {
        let board = Board::default();
        let [second, first, third] = [(2, 1), (1, 9), (3, 1)].map(|(number, crew)| opened(&board, number, crew));
        for site in [&second, &third, &first] {
            board.put_up(site.clone());
        }
        let is = |found: &Option<Held>, site: &Held| found.as_ref().is_some_and(|found| found.is_same(site));
        let sum = |sites: &[&Held]| {
            let mut sum = Load::default();
            sites.iter().for_each(|site| sum += site.load());
            sum
        };
        let look = board.look(4);
        assert!(is(&look.first, &second) && is(&look.last, &third));
        assert_eq!(look.oldest, Some(first.waits()));
        assert_eq!(
            look.share,
            sum(&[&first, &second, &third]).each(9),
            "nine were called for the first one"
        );
        assert_eq!(board.look(12).share, sum(&[&first, &second, &third]).each(12));
        // one after the other has nothing left to start
        start_all(&second);
        start_all(&first);
        let look = board.look(4);
        assert!(is(&look.first, &third) && is(&look.last, &third) && look.oldest == Some(third.waits()));
        assert_eq!(look.share, third.load().each(9));
        assert!(board.has_work() && is(&board.find(|site| site.has_blocks()), &third));
        assert_eq!(board.coming(), first.coming() + second.coming() + third.coming());
        start_all(&third);
        let look = board.look(4);
        assert!(look.first.is_none() && look.last.is_none() && look.oldest.is_none() && look.share == Load::default());
        assert!(!board.has_work());
        for (left, site) in [(2, &first), (1, &third), (0, &second)] {
            board.take_down(site);
            assert_eq!(board.len(), left);
        }
    }
}
