//! What comes after all the others: textures that take more memory than others may at the same time, or are far larger, and that nobody
//! looks at.
//!
//! They are made one at a time, step by step: whatever comes meanwhile passes, and whoever makes one may leave in the middle of it.

use super::asked::Asked;
use super::held::Held;
use super::stock::lock;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

#[derive(Default)]
pub struct Queue {
    list: Mutex<List>,
    /// A worker finds something to do there.
    has_more: AtomicBool,
}

#[derive(Default)]
struct List {
    waiting: VecDeque<Asked>,
    /// One is begun. It is here, unless a worker has it in hand.
    is_busy: bool,
    begun: Option<Held>,
}

/// The next thing to do there.
pub enum Step {
    Open(Asked),
    Go(Held),
}

/// A step in the hands of a worker. What is `left` of its texture when this goes is there for the next step; if nothing is, the next
/// texture has its turn.
pub struct Turn<'q> {
    queue: &'q Queue,
    pub left: Option<Held>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let left = self.left.take();
        self.queue.change(|list| {
            list.is_busy = left.is_some();
            list.begun = left;
        });
    }
}

impl Queue {
    /// Does something with the list, and all see whether there is something to do there.
    fn change<T>(&self, change: impl FnOnce(&mut List) -> T) -> T {
        let list = &mut *lock(&self.list);
        let made = change(list);
        self.has_more
            .store(list.begun.is_some() || !list.is_busy && !list.waiting.is_empty(), SeqCst);
        made
    }

    pub fn put(&self, asked: Asked) {
        self.change(|list| list.waiting.push_back(asked))
    }

    /// Its turn is not over: it is the next one.
    pub fn put_first(&self, asked: Asked) {
        self.change(|list| list.waiting.push_front(asked))
    }

    pub fn has_more(&self) -> bool {
        self.has_more.load(SeqCst)
    }

    /// `None`: there is nothing, or another worker has it in hand.
    pub fn next(&self) -> Option<(Step, Turn<'_>)> {
        if !self.has_more() {
            return None;
        }
        let step = self.change(|list| {
            if let Some(site) = list.begun.take() {
                return Some(Step::Go(site));
            }
            if list.is_busy {
                return None;
            }
            let asked = list.waiting.pop_front()?;
            list.is_busy = true;
            Some(Step::Open(asked))
        })?;
        Some((step, Turn { queue: self, left: None }))
    }

    /// Nothing waits to be begun.
    #[cfg(test)]
    pub fn has_begun(&self) -> bool {
        lock(&self.list).waiting.is_empty()
    }

    /// Textures that are not over.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        let list = lock(&self.list);
        list.waiting.len() + usize::from(list.is_busy)
    }
}

#[cfg(test)]
mod tests {
    use super::super::asked::To;
    use super::super::order::Order;
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    fn asked(number: usize) -> Asked {
        Asked::new(Order::new(Arc::new(Vec::new()), 0), To::Source(0), number)
    }

    /// The next step, which opens that texture.
    fn opens(queue: &Queue, number: usize) -> Turn<'_> {
        let Some((Step::Open(asked), turn)) = queue.next() else {
            panic!("texture {number} is not the next one")
        };
        assert_eq!(asked.number, number);
        turn
    }

    #[test]
    fn one_is_made_at_a_time() {
        let stock = Box::leak(Box::new(super::super::stock::Stock::new(std::time::Duration::from_millis(1))));
        let queue = Queue::default();
        assert!(queue.next().is_none());
        for number in [1, 2, 3] {
            queue.put(asked(number));
        }
        let mut turn = opens(&queue, 1);
        assert!(!queue.has_more() && queue.next().is_none(), "somebody has it in hand");
        let held = Held::new(stock);
        turn.left = Some(held.clone());
        drop(turn);
        let Some((Step::Go(again), turn)) = queue.next() else {
            panic!("it is not over")
        };
        assert!(again.is_same(&held));
        assert!(!queue.has_more() && queue.next().is_none(), "somebody has it in hand again");
        // it is to be made once more, in another way
        queue.put_first(asked(1));
        drop(turn);
        drop(opens(&queue, 1));
        drop(opens(&queue, 2));
        drop(opens(&queue, 3));
        assert!(!queue.has_more() && queue.next().is_none());
        assert_eq!(queue.len(), 0);
    }

    /// Of several workers that find something to do there at the same moment, one has it.
    #[test]
    fn one_has_it_in_hand() {
        let queue = Queue::default();
        let (in_hand, made) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (queue, in_hand, made) = (&queue, &in_hand, &made);
                scope.spawn(move || {
                    for number in 0..500 {
                        queue.put(asked(4 * number + thread));
                        while queue.has_more() {
                            let Some((_, turn)) = queue.next() else { continue };
                            assert_eq!(in_hand.fetch_add(1, SeqCst), 0, "two at a time");
                            made.fetch_add(1, SeqCst);
                            in_hand.fetch_sub(1, SeqCst);
                            drop(turn);
                        }
                    }
                });
            }
        });
        assert_eq!((made.into_inner(), queue.len()), (2000, 0));
    }
}
