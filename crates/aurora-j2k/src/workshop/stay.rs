//! Who is in the workshop, and who may leave it.

use std::sync::atomic::{AtomicUsize, Ordering::*};

/// Counts one more, for as long as it lives.
pub struct Counted<'a>(&'a AtomicUsize);

impl<'a> Counted<'a> {
    pub fn new(count: &'a AtomicUsize) -> Counted<'a> {
        count.fetch_add(1, AcqRel);
        Counted(count)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, AcqRel);
    }
}

/// A worker that ends what is on the board before it leaves. Those that are asked for elsewhere, and leave at once, count on it: so one
/// stays for as long as there is something to do.
pub struct Stay<'a> {
    all: &'a AtomicUsize,
    is_here: bool,
}

impl<'a> Stay<'a> {
    pub fn new(all: &'a AtomicUsize) -> Stay<'a> {
        all.fetch_add(1, SeqCst);
        Stay { all, is_here: true }
    }

    /// It leaves whatever there is to do, if another one stays. True: it does.
    pub fn goes(&mut self) -> bool {
        let mut count = self.all.load(SeqCst);
        while count > 1 && self.is_here {
            match self.all.compare_exchange_weak(count, count - 1, SeqCst, SeqCst) {
                Ok(_) => self.is_here = false,
                Err(now) => count = now,
            }
        }
        !self.is_here
    }

    /// It has found nothing to do, and leaves if that is still so once it does not count any more: somebody may have gone meanwhile that
    /// counted on it. True: it does.
    pub fn ends(&mut self, is_nothing_left: impl FnOnce() -> bool) -> bool {
        self.all.fetch_sub(1, SeqCst);
        self.is_here = !is_nothing_left();
        if self.is_here {
            self.all.fetch_add(1, SeqCst);
        }
        !self.is_here
    }
}

impl Drop for Stay<'_> {
    fn drop(&mut self) {
        if self.is_here {
            self.all.fetch_sub(1, SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_one_stays_as_long_as_there_is_something_to_do() {
        let all = AtomicUsize::new(0);
        let (mut one, mut other) = (Stay::new(&all), Stay::new(&all));
        assert!(one.goes(), "another one stays");
        assert!(!other.goes(), "nobody else stays");
        assert!(!other.ends(|| false), "there is something to do");
        assert_eq!(all.load(Relaxed), 1);
        assert!(other.ends(|| true));
        drop((one, other));
        assert_eq!(all.into_inner(), 0);
    }

    /// Whoever leaves in the middle of something, a panic of the source for one, is not counted any more.
    #[test]
    fn whoever_is_gone_does_not_count() {
        let all = AtomicUsize::new(0);
        drop((Stay::new(&all), Counted::new(&all)));
        assert_eq!(all.into_inner(), 0);
    }
}
