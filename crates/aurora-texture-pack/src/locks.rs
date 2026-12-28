//! The locks of a pack, and the rules for whoever takes one.
//!
//! - Two threads never wait for each other: whoever has the table waits for no
//!   other lock, whoever has the queue may still take the table. The tests check
//!   it each time a lock is taken.
//! - A frame never waits for the table: it tries for a moment ([`table_now`]). So
//!   whoever changes the table is quick ([`Quick`]), and does not stand in line
//!   for it: the lock of the standard library lets nobody else read while somebody
//!   waits to write, and what is waited for may be a worker that reads, and that
//!   has lost its processor for seconds.

use crate::priority::Quick;
use std::ops::{Deref, DerefMut};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError, TryLockResult};
use std::time::Duration;

/// Tries at a lock by a thread that does without rather than wait: some dozens
/// of microseconds, as long as the table is held at most. For longer, it is by a
/// thread that was stopped.
pub const TRIES: usize = 1000;

/// A lock in hand.
pub struct Held<G> {
    guard: G,
    /// Of who changes the table. (After the lock: they go in this order.)
    _quick: Option<Quick>,
    #[cfg(test)]
    _table: Option<order::Table>,
}

/// The queue, or the memory kept for the next reads.
pub fn mutex<T>(lock: &Mutex<T>) -> Held<MutexGuard<'_, T>> {
    may_wait();
    Held::new(sound(lock.lock()))
}

pub fn mutex_now<T>(lock: &Mutex<T>) -> Option<Held<MutexGuard<'_, T>>> {
    tried(TRIES, || lock.try_lock()).map(Held::new)
}

/// To look in the table.
pub fn table<T>(lock: &RwLock<T>) -> Held<RwLockReadGuard<'_, T>> {
    may_wait();
    Held::table(sound(lock.read()), None)
}

pub fn table_now<T>(lock: &RwLock<T>, tries: usize) -> Option<Held<RwLockReadGuard<'_, T>>> {
    tried(tries, || lock.try_read()).map(|guard| Held::table(guard, None))
}

/// To change it. `in_line`: when many do, and nobody looks yet.
pub fn table_mut<T>(lock: &RwLock<T>, in_line: bool) -> Held<RwLockWriteGuard<'_, T>> {
    may_wait();
    let quick = Quick::this();
    let guard = loop {
        if in_line {
            break sound(lock.write());
        }
        if let Some(guard) = tried(TRIES, || lock.try_write()) {
            break guard;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    Held::table(guard, Some(quick))
}

pub fn table_mut_now<T>(lock: &RwLock<T>) -> Option<Held<RwLockWriteGuard<'_, T>>> {
    let quick = Quick::this();
    tried(TRIES, || lock.try_write()).map(|guard| Held::table(guard, Some(quick)))
}

/// The data of a lock after a panic elsewhere: plain data, never left half
/// changed in a way that matters.
pub fn sound<T>(lock: Result<T, PoisonError<T>>) -> T {
    lock.unwrap_or_else(PoisonError::into_inner)
}

/// A lock, if it is to be had in so many tries.
fn tried<G>(tries: usize, mut lock: impl FnMut() -> TryLockResult<G>) -> Option<G> {
    for _ in 0..tries {
        match lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(TryLockError::WouldBlock) => std::hint::spin_loop(),
        }
    }
    None
}

impl<G> Held<G> {
    fn new(guard: G) -> Self {
        Held {
            guard,
            _quick: None,
            #[cfg(test)]
            _table: None,
        }
    }

    fn table(guard: G, quick: Option<Quick>) -> Self {
        Held {
            _quick: quick,
            #[cfg(test)]
            _table: Some(order::Table::new()),
            ..Held::new(guard)
        }
    }
}

impl<T> Held<MutexGuard<'_, T>> {
    /// Gives the lock back as long as `still`, looking again each time that
    /// `something` is told; false when `within` was not enough.
    pub fn wait_while(self, something: &Condvar, within: Duration, still: impl FnMut(&mut T) -> bool) -> (Self, bool) {
        let (guard, late) = sound(something.wait_timeout_while(self.guard, within, still));
        (Held { guard, ..self }, !late.timed_out())
    }
}

impl<G: Deref> Deref for Held<G> {
    type Target = G::Target;

    fn deref(&self) -> &G::Target {
        &self.guard
    }
}

impl<G: DerefMut> DerefMut for Held<G> {
    fn deref_mut(&mut self) -> &mut G::Target {
        &mut self.guard
    }
}

/// To be called before a lock that is waited for is taken.
fn may_wait() {
    #[cfg(test)]
    order::check();
}

#[cfg(test)]
mod order {
    use std::cell::Cell;

    thread_local! {
        static TABLES: Cell<usize> = const { Cell::new(0) };
    }

    pub struct Table;

    impl Table {
        pub fn new() -> Table {
            TABLES.set(TABLES.get() + 1);
            Table
        }
    }

    impl Drop for Table {
        fn drop(&mut self) {
            TABLES.set(TABLES.get() - 1);
        }
    }

    pub fn check() {
        assert_eq!(TABLES.get(), 0, "a lock is asked for by a thread that has the table");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[cfg(windows)]
    #[test]
    fn whoever_changes_the_table_is_quick() {
        use crate::priority::tests::{become_, mine};

        /// The priorities while this is held, and once it is given back.
        fn seen<G>(held: Option<G>) -> (i32, i32) {
            assert!(held.is_some());
            let during = mine();
            drop(held);
            (during, mine())
        }
        let (queue, all) = (Mutex::new(()), RwLock::new(()));
        become_(-1);
        let change = [
            seen(Some(table_mut(&all, true))),
            seen(Some(table_mut(&all, false))),
            seen(table_mut_now(&all)),
        ];
        assert_eq!(change, [(1, -1); 3]);
        // the others leave the processors to whom they belong
        let look = [
            seen(Some(mutex(&queue))),
            seen(mutex_now(&queue)),
            seen(Some(table(&all))),
            seen(table_now(&all, TRIES)),
        ];
        assert_eq!(look, [(-1, -1); 4]);
        // one that is not to be had changes nothing, and is not waited for
        let held = (queue.lock(), all.write());
        let (done, seen) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                become_(-1);
                let none = mutex_now(&queue).is_none() && table_now(&all, TRIES).is_none() && table_mut_now(&all).is_none();
                done.send((none, mine()))
            });
            let seen = seen.recv_timeout(crate::tests::LONG);
            drop(held);
            assert_eq!(seen, Ok((true, -1)));
        });
    }

    /// A worker is stopped while it reads the table, and the pack's thread wants
    /// to change it: the frames go on reading.
    #[test]
    fn whoever_waits_to_change_the_table_keeps_nobody_from_reading_it() {
        let all = RwLock::new(0);
        let (begins, begun) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let stopped = table(&all);
            let changes = scope.spawn(|| {
                begins.send(()).unwrap();
                *table_mut(&all, false) = 1;
            });
            begun.recv_timeout(crate::tests::LONG).unwrap();
            let begin = Instant::now();
            while begin.elapsed() < Duration::from_millis(100) {
                assert!(table_now(&all, 1).is_some());
            }
            assert!(!changes.is_finished());
            drop(stopped);
        });
        assert_eq!(*table(&all), 1);
    }
}
