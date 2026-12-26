//! The memory that a picture takes besides its pixels.
//!
//! A file comes from a stranger, and may say in three bits what takes a hundred bytes. So all that grows with a file is paid before it is
//! taken, out of what the caller's [`Limits`](crate::picture::Limits) leave for the whole picture.

pub(crate) use crate::picture::Full;

/// Takes `bytes` out of those that are `free`.
pub fn pay(free: &mut usize, bytes: usize) -> Result<(), Full> {
    *free = free.checked_sub(bytes).ok_or_else(Full::now)?;
    Ok(())
}

/// Bytes that a list holds on to.
pub fn held<T>(list: &Vec<T>) -> usize {
    list.capacity() * size_of::<T>()
}

/// Empties a list that must have room for `count` things. The memory that it had is given back before it takes more.
#[inline]
pub fn empty<T>(list: &mut Vec<T>, count: usize) {
    list.clear();
    if list.capacity() < count {
        *list = vec![];
        list.reserve_exact(count);
    }
}

/// Room for one more thing in a list.
#[inline(always)]
pub fn grow<T>(list: &mut Vec<T>, free: &mut usize) -> Result<(), Full> {
    grow_by(list, 1, free)
}

/// Room for `count` more, 16 at most.
#[inline(always)]
pub fn grow_by<T>(list: &mut Vec<T>, count: usize, free: &mut usize) -> Result<(), Full> {
    if list.capacity() - list.len() >= count {
        Ok(())
    } else {
        double(list, free)
    }
}

/// Twice as much room, or an eighth more when there is no memory for that; and for 16 things more at least.
#[cold]
fn double<T>(list: &mut Vec<T>, free: &mut usize) -> Result<(), Full> {
    // (what is there is copied: for a moment it is there twice)
    let bytes = |more: usize| (list.len() + more) * size_of::<T>();
    let room = [list.len(), list.len() / 8].map(|more| more.max(16));
    let more = room.into_iter().find(|&more| bytes(more) <= *free).ok_or_else(Full::now)?;
    let before = held(list);
    list.reserve_exact(more);
    pay(free, held(list) - before)
}

/// Makes `to` the same as `from`, each list in the memory that it has.
pub fn copy_lists<T: Copy>(to: &mut Vec<Vec<T>>, from: &[Vec<T>]) {
    if to.len() < from.len() {
        to.resize_with(from.len(), Vec::new);
    }
    for (to, from) in to.iter_mut().zip(from) {
        to.clear();
        to.reserve_exact(from.len());
        to.extend_from_slice(from);
    }
    to[from.len()..].iter_mut().for_each(Vec::clear);
}
