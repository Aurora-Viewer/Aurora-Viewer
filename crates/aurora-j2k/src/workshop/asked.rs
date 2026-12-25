//! A texture that the workshop was asked for: what it is made from, who waits for it, and when its turn comes.

use super::made::Made;
use super::order::{Order, Want};
use super::shared::Shared;
use super::stock::lock;
use crate::picture::Error;
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::{Arc, Mutex};
use std::thread::{self, Thread};

/// An [`Order`], with all that the workshop has to know of it.
#[derive(Clone)]
pub struct Asked {
    /// The file or the record.
    pub from: Shared,
    pub discard: u32,
    pub want: Want,
    /// See [`Order::earlier`].
    pub earlier: Option<(Shared, usize)>,
    pub to: To,
    /// Its place in the order of all the textures; 0 goes before the others.
    pub number: usize,
    /// It is for the general decoder: the fast path does not take the file, or has tripped over it.
    pub by_general: bool,
    /// It takes more memory than others, or is far larger, and its turn has come, after all the others: it may take as much as a picture
    /// ever may.
    pub is_late: bool,
}

impl Asked {
    pub fn new(order: Order, to: To, number: usize) -> Asked {
        Asked {
            from: Shared::new(order.bytes),
            discard: order.discard,
            want: order.want,
            earlier: order.earlier.map(|(record, bytes)| (Shared::new(record), bytes)),
            to,
            number,
            by_general: false,
            is_late: false,
        }
    }

    /// Somebody looks at it, or waits for it.
    pub fn is_soon(&self) -> bool {
        self.want.soon || matches!(self.to, To::Caller(_))
    }
}

/// Who waits for a texture.
#[derive(Clone)]
pub enum To {
    /// The source, which knows it by this number.
    Source(u64),
    Caller(Arc<Waiter>),
}

/// The caller of [`Workshop::one`](super::Workshop::one), asleep until its texture is there.
pub struct Waiter {
    made: Mutex<Option<Result<Made, Error>>>,
    is_there: AtomicBool,
    thread: Thread,
}

impl Waiter {
    /// The thread that runs this is the one that waits.
    pub fn new() -> Arc<Waiter> {
        Arc::new(Waiter {
            made: Mutex::new(None),
            is_there: AtomicBool::new(false),
            thread: thread::current(),
        })
    }

    pub fn give(&self, made: Result<Made, Error>) {
        *lock(&self.made) = Some(made);
        self.is_there.store(true, Release);
        self.thread.unpark();
    }

    pub fn is_there(&self) -> bool {
        self.is_there.load(Acquire)
    }

    /// Until it is there, more often than not.
    pub fn sleep(&self) {
        thread::park()
    }

    /// What was given.
    pub fn take(&self) -> Result<Made, Error> {
        lock(&self.made).take().expect("it is asked for once, when it is there")
    }
}
