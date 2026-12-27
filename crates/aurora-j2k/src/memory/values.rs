//! Values in fields: what a `Box` and a `Vec` are for the allocator of the program.

use super::Field;
use crate::block::Cell;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::Arc;

/// Values start on multiples of this at least: no two of them on a cache line, nor on one that is fetched with its neighbour.
const APART: usize = 128;
/// Every field starts on a multiple of this, whatever the system.
const PAGE: usize = 4096;

/// Memory for the values that live together, those of a machine: one after the other in a field.
pub struct Ground {
    field: Arc<Field>,
    next: usize,
}

impl Ground {
    /// With room for `size` bytes. What does not fit any more gets a field of its own.
    pub fn new(size: usize) -> Ground {
        Ground {
            field: Arc::new(Field::new(size)),
            next: 0,
        }
    }

    /// The bytes that so many values of that kind take.
    pub const fn room<T>(count: usize) -> usize {
        let apart = if align_of::<T>() > APART { align_of::<T>() } else { APART };
        count * size_of::<T>().next_multiple_of(apart)
    }

    pub fn put<T>(&mut self, value: T) -> Owned<T> {
        const { assert!(align_of::<T>() <= PAGE) }
        let size = Ground::room::<T>(1);
        let mut at = self.next.next_multiple_of(align_of::<T>().max(APART));
        if at + size > self.field.size() {
            self.field = Arc::new(Field::new(size.max(self.field.size())));
            at = 0;
        }
        self.next = at + size;
        debug_assert!(self.next <= self.field.size(), "a value past the end of its field");
        // SAFETY: the field has so many bytes from there on, that nobody else gets.
        let at = unsafe { NonNull::new_unchecked(self.field.as_ptr().add(at).cast::<T>()) };
        // SAFETY: room for a value, that holds none yet.
        unsafe { at.write(value) }
        Owned {
            at,
            _field: self.field.clone(),
            _value: PhantomData,
        }
    }
}

/// A value there, that belongs to whoever has this. The field goes back once nothing is left in it.
pub struct Owned<T> {
    at: NonNull<T>,
    _field: Arc<Field>,
    _value: PhantomData<T>,
}

// SAFETY: it owns its value, as a `Box` does.
unsafe impl<T: Send> Send for Owned<T> {}
// SAFETY: as above.
unsafe impl<T: Sync> Sync for Owned<T> {}

impl<T> Deref for Owned<T> {
    type Target = T;

    #[inline(always)]
    fn deref(&self) -> &T {
        // SAFETY: a value is there until the drop, and the field lives as long as this.
        unsafe { self.at.as_ref() }
    }
}

impl<T> DerefMut for Owned<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above, and nobody else has it.
        unsafe { self.at.as_mut() }
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: the value is there, and nobody sees it any more.
        unsafe { self.at.drop_in_place() }
    }
}

/// A value for which zeros are valid, and whose drop does nothing.
///
/// # Safety
/// It is as said.
pub unsafe trait Plain {}

macro_rules! plain {
    ($($kind:ty),*) => {
        $(
            // SAFETY: numbers.
            unsafe impl Plain for $kind {}
        )*
    };
}

plain! { u8, u16, u32, u64, i16, i32, (u32, u32), Cell }

/// Values one after the other, that stay from one use to the next: a `Vec` whose memory is a field once it is large.
pub struct List<T: Plain> {
    at: NonNull<T>,
    len: usize,
    room: usize,
    _memory: Memory<T>,
}

/// What a list is made of. It is there to be dropped.
#[expect(dead_code, reason = "the list has the address")]
enum Memory<T> {
    Nothing,
    /// (a `Vec`, for a `Box` that is moved would claim to be the only way to its values)
    Small(Vec<T>),
    Large(Field),
}

/// From so many bytes on it is a field. Below, there would be more of these than the allocator of a program keeps for nothing.
const LARGE: usize = 4096;

// SAFETY: it owns its values, as a `Vec` does.
unsafe impl<T: Plain + Send> Send for List<T> {}
// SAFETY: as above.
unsafe impl<T: Plain + Sync> Sync for List<T> {}

impl<T: Plain> Default for List<T> {
    fn default() -> Self {
        List {
            at: NonNull::dangling(),
            len: 0,
            room: 0,
            _memory: Memory::Nothing,
        }
    }
}

impl<T: Plain> List<T> {
    /// (That of the slice takes a reference to all of them, after which nobody may write in them through a pointer that is older.)
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn clear(&mut self) {
        self.len = 0
    }

    /// From now on it has `count` of them: those that it had, then zeros or values that were there before.
    pub fn fit(&mut self, count: usize) {
        if count > self.room {
            self.grow(count)
        }
        self.len = count;
    }

    pub fn push(&mut self, value: T) {
        if self.len == self.room {
            self.grow(self.len + 1)
        }
        // SAFETY: there is room for one more.
        unsafe { self.at.add(self.len).write(value) }
        self.len += 1;
    }

    pub fn extend_from_slice(&mut self, more: &[T])
    where
        T: Copy,
    {
        self.reserve(more.len());
        // SAFETY: there is room for them, and `more` is not in memory that belongs to this.
        unsafe {
            self.at
                .add(self.len)
                .copy_from_nonoverlapping(NonNull::from(more).cast(), more.len())
        }
        self.len += more.len();
    }

    /// Room for `more` after those that there are.
    pub fn reserve(&mut self, more: usize) {
        let count = self.len.checked_add(more).expect("fewer values than addresses");
        if count > self.room {
            self.grow(count)
        }
    }

    /// Room for `count` at least, and for twice as many as before if there are some already.
    #[cold]
    fn grow(&mut self, count: usize) {
        const { assert!(size_of::<T>() > 0 && align_of::<T>() <= PAGE) }
        let len = self.len;
        let count = if len > 0 { count.max(2 * self.room) } else { count };
        let size = count.checked_mul(size_of::<T>()).expect("fewer bytes than addresses");
        if len == 0 {
            // (its memory goes first: it may serve again)
            *self = List::default()
        }
        let (at, room, memory) = if size < LARGE {
            let room = count.next_power_of_two().max(4);
            // SAFETY: zeros are valid.
            let mut values = unsafe { Box::<[T]>::new_zeroed_slice(room).assume_init() }.into_vec();
            (NonNull::from(&mut *values).cast::<T>(), room, Memory::Small(values))
        } else {
            let field = Field::zeros(size);
            (field.at.cast::<T>(), field.size() / size_of::<T>(), Memory::Large(field))
        };
        // SAFETY: both have so many, and are not the same.
        unsafe { at.copy_from_nonoverlapping(self.at, len) }
        *self = List {
            at,
            len,
            room,
            _memory: memory,
        };
    }
}

impl<T: Plain> Deref for List<T> {
    type Target = [T];

    #[inline(always)]
    fn deref(&self) -> &[T] {
        debug_assert!(self.len <= self.room, "more values than there is room for");
        // SAFETY: there are so many, and what is there is valid (`Plain`): zeros, or what a `T` was written over.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.len) }
    }
}

impl<T: Plain> DerefMut for List<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [T] {
        // SAFETY: as above, and nobody else has them.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.len) }
    }
}
