//! Bounded storage for the simplifier's largest temporary tables.
//!
//! All workers share one spare allocation per table. A busy table costs
//! another allocation, never a wait for a different mesh. No contents or
//! references to the source faces survive a reduction.

use super::{Cand, Mix, Quadric, Shading};

pub(super) struct Scratch<T, const MAX: usize>(std::sync::Mutex<Vec<T>>);

impl<T, const MAX: usize> Scratch<T, MAX> {
    const fn new() -> Self {
        Self(std::sync::Mutex::new(Vec::new()))
    }

    pub(super) fn take(&self, len: usize) -> Vec<T> {
        if len <= MAX
            && let Ok(mut free) = self.0.try_lock()
            && free.capacity() >= len
        {
            return std::mem::take(&mut *free);
        }
        Vec::with_capacity(len)
    }

    pub(super) fn filled(&self, len: usize, value: T) -> Vec<T>
    where
        T: Clone,
    {
        let mut v = self.take(len);
        v.resize(len, value);
        v
    }

    pub(super) fn give(&self, slot: &mut Vec<T>) {
        // Clear, allocate and drop only outside the lock.
        let mut v = std::mem::take(slot);
        if v.capacity() <= MAX {
            v.clear();
            if let Ok(mut free) = self.0.try_lock()
                && v.capacity() > free.capacity()
            {
                std::mem::swap(&mut *free, &mut v);
            }
        }
    }
}

// A 16-bit face, roughly two triangles and six corners per vertex.
// Larger jobs may still run, but their buffers do not stay in the pool.
const KEPT: usize = 65_536;
pub(super) static QUADRICS: Scratch<Quadric, KEPT> = Scratch::new();
pub(super) static SHADING: Scratch<Shading, KEPT> = Scratch::new();
pub(super) static TRI_V: Scratch<[u32; 3], { 2 * KEPT }> = Scratch::new();
pub(super) static TRI_P: Scratch<[u32; 3], { 2 * KEPT }> = Scratch::new();
pub(super) static BEST: Scratch<Cand, KEPT> = Scratch::new();
pub(super) static SORTED: Scratch<Cand, KEPT> = Scratch::new();
pub(super) static CORNERS: Scratch<u32, { 6 * KEPT }> = Scratch::new();
pub(super) static CELLS: Scratch<Mix, KEPT> = Scratch::new();
pub(super) static EDGES: Scratch<(u32, u32, f32), { 3 * KEPT }> = Scratch::new();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_reuses_capacity_without_sharing_contents() {
        let pool = Scratch::<u32, 32>::new();
        let mut first = pool.filled(24, 42);
        let ptr = first.as_ptr();
        pool.give(&mut first);
        assert!(first.is_empty());
        let next = pool.filled(9, 7);
        assert_eq!(next.as_ptr(), ptr);
        assert_eq!(next, [7; 9]);
        let mut other = pool.filled(11, 99);
        assert_ne!(other.as_ptr(), ptr);
        let cap = other.capacity();
        pool.give(&mut other);
        let mut large = pool.filled(33, 1);
        pool.give(&mut large);
        let saved = pool.0.lock().unwrap();
        assert_eq!(saved.capacity(), cap);
        // Neither taking nor returning a vector may block a worker.
        let mut busy = pool.filled(17, 3);
        pool.give(&mut busy);
        assert_eq!(saved.capacity(), cap);
    }

    #[test]
    fn idle_tables_together_fit_in_24_mib() {
        fn max_bytes<T, const N: usize>(_: &Scratch<T, N>) -> usize {
            N * size_of::<T>()
        }
        let bytes = max_bytes(&QUADRICS)
            + max_bytes(&SHADING)
            + max_bytes(&TRI_V)
            + max_bytes(&TRI_P)
            + max_bytes(&BEST)
            + max_bytes(&SORTED)
            + max_bytes(&CORNERS)
            + max_bytes(&CELLS)
            + max_bytes(&EDGES);
        assert!(bytes <= 24 * 1024 * 1024, "{bytes}");
    }
}
