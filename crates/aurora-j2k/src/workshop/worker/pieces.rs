//! What a worker does besides blocks: the pieces of the textures, and to give away those that are over.

use super::super::asked::{Asked, To};
use super::super::behind::Step;
use super::super::core_kind::CoreKind;
use super::super::held::Held;
use super::super::made::Made;
use super::super::site::Site;
use super::Worker;
use super::opening::{BYTE, WORTH};
use crate::picture::Error;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering::*;

impl Worker<'_> {
    /// Makes the pieces of that texture that are ready, and gives it away if that ends it. False: none was ready.
    pub(super) fn make_ready(&mut self, site: &Held) -> bool {
        // (all the strips of a texture from its record are ready at once: one at a time, if blocks wait in the machine meanwhile)
        let is_one_enough = site.is_from_record() && site.is_shared() && self.in_machine.has_blocks();
        let mut last = None;
        loop {
            let near = last.and_then(|number| site.claim_near(number));
            let next = near.or_else(|| if is_one_enough && last.is_some() { None } else { site.claim() });
            let Some(number) = next else { break };
            last = next;
            if site.make(number, self.tools) {
                self.end(site);
            }
            if site.is_shared() && self.is_called_away() {
                break;
            }
        }
        last.is_some()
    }

    /// Makes pieces of a texture on the board, or of the one that this worker is there for. False: none is ready.
    pub fn help(&mut self) -> bool {
        let site = if self.is_for_one {
            self.wanted.clone()
        } else if self.shop.board.signals.ready() > 0 {
            self.shop.board.find(Site::has_pieces)
        } else {
            None
        };
        site.is_some_and(|site| self.make_ready(&site))
    }

    /// The same for a worker that has blocks in its machine. It leaves them to those who have nothing to do; and on a large core to the
    /// small ones, as long as there are enough of these for them: a strip takes them hardly longer than it, a block twice the time.
    pub(super) fn help_between_blocks(&mut self) {
        let ready = self.shop.board.signals.ready();
        let may_others =
            || self.shop.looking.load(Relaxed) > 0 || self.core == CoreKind::Large && ready <= self.shop.on_small_cores.load(Relaxed);
        if ready > 0 && !self.is_for_one && !may_others() {
            self.help();
        }
    }

    /// A step of what comes after all the others, for a worker that has found nothing else to do: the headers of a texture, or a piece of
    /// it, or a block. (A file for the general decoder is one step until its pixels are there.) False: there is none, or another worker has
    /// it in hand.
    pub fn make_late(&mut self) -> bool {
        if self.is_called_away() {
            return false;
        }
        let shop = self.shop;
        let Some((step, mut turn)) = shop.behind.next() else {
            return false;
        };
        let site = match step {
            Step::Open(asked) => self.open(asked),
            Step::Go(site) => {
                if let Some(number) = site.claim() {
                    if site.make(number, self.tools) {
                        self.end(&site);
                    }
                } else if let Some(block) = site.take() {
                    self.decode_now(&site, block);
                }
                Some(site)
            }
        };
        turn.left = site.filter(|site| !site.is_over());
        true
    }

    /// A texture is over, and it is up to this worker to say so. One that the fast path has tripped over is made again, by the general
    /// decoder.
    pub(super) fn end(&mut self, site: &Held) {
        if site.is_shared() {
            self.shop.board.take_down(site);
        }
        let asked = site.asked();
        if !site.is_broken() {
            return self.tell(asked.to.clone(), Ok(Made::new(site.clone())));
        }
        self.shop.shelf.forget(site);
        if site.is_by_general() {
            return self.tell(asked.to.clone(), Err(Error::Damaged("a piece of the decoder panicked")));
        }
        let again = Asked {
            by_general: true,
            ..asked.clone()
        };
        if again.is_late {
            // (its turn is not over: it is the next one)
            self.shop.behind.put_first(again)
        } else {
            self.open(again);
        }
    }

    pub(super) fn tell(&self, to: To, made: Result<Made, Error>) {
        match to {
            // (a panic of the source ends there)
            To::Source(key) => _ = catch_unwind(AssertUnwindSafe(|| self.source.over(key, made))),
            To::Caller(waiter) => waiter.give(made),
        }
    }

    /// Somebody has nothing to do any more: there may be enough for him on the board.
    pub(super) fn call_more(&self) {
        let idle = self.crowd.idle();
        if idle == 0 {
            return;
        }
        // Blocks take most of the time; and a piece that is ready is worth it, unless somebody inside looks for one.
        let ready = self.shop.board.signals.ready() + usize::from(self.shop.behind.has_more());
        let pieces = ready.saturating_sub(self.shop.looking.load(Relaxed));
        self.crowd.invite(idle.min(self.look().share.bytes * BYTE / WORTH + pieces));
    }
}
