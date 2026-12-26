//! Blocks that have left the lanes of a worker before their end, and that wait for a free hand.

use super::held::Held;
use super::stock::lock;
use crate::lanes::Begun;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::*};

pub struct Loose {
    pub site: Held,
    pub block: u32,
    pub begun: Begun,
}

#[derive(Default)]
pub struct Shelf {
    blocks: Mutex<Vec<Loose>>,
    count: AtomicUsize,
    /// The most that there were at once: for the tests.
    #[cfg(test)]
    pub most: AtomicUsize,
}

impl Shelf {
    /// (Nothing of a texture that has failed.)
    pub fn put(&self, loose: Loose) {
        let mut blocks = lock(&self.blocks);
        if loose.site.is_broken() {
            return;
        }
        blocks.push(loose);
        self.count.store(blocks.len(), SeqCst);
        #[cfg(test)]
        self.most.fetch_max(blocks.len(), Relaxed);
    }

    /// That texture has failed: its blocks go, and none comes after this. (Whoever waits for one texture leaves with it, and looks for
    /// nothing else here: they would stay until somebody comes again.)
    pub fn forget(&self, site: &Held) {
        let mut blocks = lock(&self.blocks);
        let gone: Vec<Loose> = blocks.extract_if(.., |loose| loose.site.is_same(site)).collect();
        self.count.store(blocks.len(), SeqCst);
        // (a texture that goes takes other locks)
        drop(blocks);
        drop(gone);
    }

    pub fn count(&self) -> usize {
        self.count.load(SeqCst)
    }

    /// There is a block to take, of that texture if one is given.
    pub fn has_one_of(&self, site: Option<&Held>) -> bool {
        self.count() > 0 && site.is_none_or(|site| lock(&self.blocks).iter().any(|loose| loose.site.is_same(site)))
    }

    /// The longest block, of that texture alone if one is given: it has the most left to do, more often than not.
    pub fn pick(&self, site: Option<&Held>) -> Option<Loose> {
        if self.count() == 0 {
            return None;
        }
        let mut blocks = lock(&self.blocks);
        let may_go = |loose: &Loose| site.is_none_or(|site| site.is_same(&loose.site));
        let of_length = |(_, loose): &(usize, &Loose)| loose.site.length_of(loose.block);
        let (place, _) = blocks.iter().enumerate().filter(|(_, loose)| may_go(loose)).max_by_key(of_length)?;
        let loose = blocks.swap_remove(place);
        self.count.store(blocks.len(), SeqCst);
        Some(loose)
    }
}
