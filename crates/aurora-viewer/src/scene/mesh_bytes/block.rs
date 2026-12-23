//! The memory a part of a mesh asset is held in.
//!
//! Mesh assets come and go by the thousand (`meshes/idle.rs`), read by one
//! thread and freed by another, for as long as the viewer runs. The
//! allocator keeps most of what is freed that way for the threads that
//! asked for it: letting meshes go took nothing off the process, and reading
//! them back added to it (#6825). So a large part has pages of its own,
//! straight from the system, which has them back the moment the part goes.
//!
//! Only from 64 KB (`OWN_FROM`): about half of the meshes of a busy place,
//! with nearly all of their bytes. And only so many at once (`MOST`): Linux
//! gives a process 65,530 mappings in all unless told otherwise, the
//! graphics driver and the allocator use the same ones, and past them
//! nothing can be mapped any more. A part beyond that count, or one the
//! system has no pages for, is held by the allocator like any other.

use std::io;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The smallest part with pages of its own. Rounded up to whole pages a
/// part loses half a page on average, and Windows places each at a multiple
/// of 64 KB of address space.
const OWN_FROM: usize = 64 << 10;
/// Most parts with pages of their own at once: a quarter of the mappings
/// Linux allows by default.
const MOST: usize = 16 << 10;
/// What `Block::capacity` rounds to. (A page of an Apple processor has
/// 16 KB: up to 12 KB of a part are not in it there.)
const PAGE: usize = 4 << 10;

static OWN: Count = Count::new(MOST);

/// The bytes of a part of a mesh asset; they never change.
pub struct Block(Memory);

enum Memory {
    /// Pages of its own.
    Own(Own),
    /// From the allocator.
    Heap(Vec<u8>),
    /// Held by whoever gave them too (a mesh held in memory).
    Shared(Arc<Vec<u8>>),
}

impl Block {
    /// `len` bytes, written by `fill` where they stay: what is read goes
    /// through no other memory of that size. An error when `fill` fails or
    /// there is no memory for them.
    pub(super) fn filled(len: usize, fill: impl FnOnce(&mut [u8]) -> io::Result<()>) -> io::Result<Self> {
        Self::filled_within(&OWN, len, fill)
    }

    fn filled_within(count: &'static Count, len: usize, fill: impl FnOnce(&mut [u8]) -> io::Result<()>) -> io::Result<Self> {
        if let Some(mut own) = Own::new(count, len) {
            fill(own.pages.bytes_mut())?;
            return Ok(Block(Memory::Own(own)));
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| io::ErrorKind::OutOfMemory)?;
        bytes.resize(len, 0);
        fill(&mut bytes)?;
        Ok(Block(Memory::Heap(bytes)))
    }

    /// A downloaded reply. The network gives it in the allocator's memory:
    /// a large one is copied to its own pages and freed here, a moment
    /// after it came, not when the mesh goes.
    pub(super) fn from_reply(data: Vec<u8>) -> Self {
        Self::from_reply_within(&OWN, data)
    }

    fn from_reply_within(count: &'static Count, data: Vec<u8>) -> Self {
        match Own::new(count, data.len()) {
            Some(mut own) => {
                own.pages.bytes_mut().copy_from_slice(&data);
                Block(Memory::Own(own))
            }
            None => Block(Memory::Heap(data)),
        }
    }

    pub(super) fn shared(data: Arc<Vec<u8>>) -> Self {
        Block(Memory::Shared(data))
    }

    /// The memory it takes, room to spare included.
    pub(super) fn capacity(&self) -> usize {
        match &self.0 {
            Memory::Own(own) => own.pages.bytes().len().next_multiple_of(PAGE),
            Memory::Heap(bytes) => bytes.capacity(),
            Memory::Shared(bytes) => bytes.capacity(),
        }
    }
}

impl Deref for Block {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match &self.0 {
            Memory::Own(own) => own.pages.bytes(),
            Memory::Heap(bytes) => bytes,
            Memory::Shared(bytes) => bytes,
        }
    }
}

impl AsRef<[u8]> for Block {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl std::fmt::Debug for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Block({} bytes)", self.len())
    }
}

#[cfg(test)]
impl PartialEq<Vec<u8>> for Block {
    fn eq(&self, other: &Vec<u8>) -> bool {
        **self == **other
    }
}

/// How many parts have pages of their own, and may.
struct Count {
    now: AtomicUsize,
    most: usize,
}

impl Count {
    const fn new(most: usize) -> Self {
        Count {
            now: AtomicUsize::new(0),
            most,
        }
    }

    fn take(&'static self) -> Option<Counted> {
        self.now
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |now| (now < self.most).then_some(now + 1))
            .ok()?;
        Some(Counted(self))
    }
}

/// One of a `Count`, until dropped.
struct Counted(&'static Count);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.now.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Own {
    // (in this order: the pages are back before they are no longer counted)
    pages: pages::Pages,
    _counted: Counted,
}

impl Own {
    /// None for a small part, for one too many, and when the system refuses.
    fn new(count: &'static Count, len: usize) -> Option<Self> {
        if len < OWN_FROM {
            return None;
        }
        let counted = count.take()?;
        Some(Own {
            pages: pages::Pages::new(len)?,
            _counted: counted,
        })
    }
}

#[cfg(not(windows))]
mod pages {
    use memmap2::{MmapMut, MmapOptions};

    /// New pages, zeroed; the system has them back when dropped.
    pub(super) struct Pages(MmapMut);

    impl Pages {
        pub(super) fn new(len: usize) -> Option<Self> {
            // (all written at once: Linux gives the pages in one go instead
            // of one by one as they are touched)
            MmapOptions::new().len(len).populate().map_anon().ok().map(Pages)
        }

        pub(super) fn bytes(&self) -> &[u8] {
            &self.0
        }

        pub(super) fn bytes_mut(&mut self) -> &mut [u8] {
            &mut self.0
        }
    }
}

/// `memmap2` would do here too, but on Windows it maps a shared section.
/// Windows does not count one in the memory of the process: crash reports
/// (`sys_probe.rs`) and the Task Manager would no longer show the meshes.
#[cfg(windows)]
mod pages {
    use std::ptr::NonNull;

    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

    /// New pages, zeroed; the system has them back when dropped.
    pub(super) struct Pages {
        at: NonNull<u8>,
        len: usize,
    }

    // SAFETY: the pages belong to this value alone, like the buffer of a
    // `Vec`: written through `&mut`, only read through `&`.
    unsafe impl Send for Pages {}
    // SAFETY: as above.
    unsafe impl Sync for Pages {}

    impl Pages {
        pub(super) fn new(len: usize) -> Option<Self> {
            // (no slice is longer)
            if len == 0 || isize::try_from(len).is_err() {
                return None;
            }
            // SAFETY: with no address given, the system picks a free one or
            // returns null; nothing that exists is touched.
            let at = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
            NonNull::new(at.cast::<u8>()).map(|at| Pages { at, len })
        }

        pub(super) fn bytes(&self) -> &[u8] {
            // SAFETY: `at` starts `len` committed, zeroed bytes (`new`),
            // freed only by `drop`; the length fits an `isize`.
            unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.len) }
        }

        pub(super) fn bytes_mut(&mut self) -> &mut [u8] {
            // SAFETY: as in `bytes`, and `&mut self` is the only access.
            unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.len) }
        }
    }

    impl Drop for Pages {
        fn drop(&mut self) {
            // SAFETY: `at` is what `VirtualAlloc` returned, freed once, whole
            // (a size of 0 with `MEM_RELEASE`); no slice of it outlives this
            // value. A failure would leave the pages, there is no way back.
            let _ = unsafe { VirtualFree(self.at.as_ptr().cast(), 0, MEM_RELEASE) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    fn filled(count: &'static Count, data: &[u8]) -> io::Result<Block> {
        Block::filled_within(count, data.len(), |out| {
            assert!(out.iter().all(|b| *b == 0), "not zeroed");
            out.copy_from_slice(data);
            Ok(())
        })
    }

    fn own(block: &Block) -> bool {
        matches!(block.0, Memory::Own(_))
    }

    #[test]
    fn only_a_large_part_has_pages_of_its_own() {
        static COUNT: Count = Count::new(8);
        for (len, large) in [
            (0, false),
            (1, false),
            (OWN_FROM - 1, false),
            (OWN_FROM, true),
            (3 * OWN_FROM + 17, true),
        ] {
            let data = data(len);
            let blocks = [
                filled(&COUNT, &data).expect("memory"),
                Block::from_reply_within(&COUNT, data.clone()),
            ];
            for block in &blocks {
                assert_eq!(own(block), large, "{len} bytes");
                assert!(*block == data && block.len() == len && block.capacity() >= len);
            }
            assert_eq!(COUNT.now.load(Ordering::Relaxed), if large { 2 } else { 0 });
            drop(blocks);
            assert_eq!(COUNT.now.load(Ordering::Relaxed), 0, "still counted once gone");
        }
    }

    /// One too many is held by the allocator, with the same bytes; the next
    /// has pages of its own again once one of the others is gone.
    #[test]
    fn past_the_count_the_allocator_holds_it() {
        static COUNT: Count = Count::new(2);
        let data = data(OWN_FROM + 5);
        let first = filled(&COUNT, &data).expect("memory");
        let second = Block::from_reply_within(&COUNT, data.clone());
        let (third, fourth) = (
            filled(&COUNT, &data).expect("memory"),
            Block::from_reply_within(&COUNT, data.clone()),
        );
        assert_eq!([&first, &second, &third, &fourth].map(own), [true, true, false, false]);
        for block in [&second, &third, &fourth] {
            assert!(*block == data);
        }
        drop(third);
        assert_eq!(COUNT.now.load(Ordering::Relaxed), 2);
        drop(first);
        assert!(own(&filled(&COUNT, &data).expect("memory")));
    }

    /// More than any system can give: an error, no panic, and nothing left
    /// counted. A read that fails leaves nothing either.
    #[test]
    fn a_refusal_and_a_failed_read_leave_nothing() {
        static COUNT: Count = Count::new(2);
        for len in [usize::MAX, isize::MAX as usize, 1 << 62] {
            assert!(Own::new(&COUNT, len).is_none());
            let refused = Block::filled_within(&COUNT, len, |_| panic!("no memory can be this long"));
            assert_eq!(refused.expect_err("refused").kind(), io::ErrorKind::OutOfMemory);
        }
        for len in [10, OWN_FROM] {
            let failed = Block::filled_within(&COUNT, len, |_| Err(io::ErrorKind::UnexpectedEof.into()));
            assert_eq!(failed.expect_err("a failed read").kind(), io::ErrorKind::UnexpectedEof);
        }
        assert_eq!(COUNT.now.load(Ordering::Relaxed), 0);
    }

    /// The last user, on another thread, gives the pages back.
    #[test]
    fn a_part_is_read_and_dropped_on_any_thread() {
        static COUNT: Count = Count::new(8);
        let data = data(OWN_FROM * 2);
        let block = Arc::new(filled(&COUNT, &data).expect("memory"));
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let (block, data) = (block.clone(), &data);
                scope.spawn(move || assert!(*block == *data));
            }
            drop(block);
        });
        assert_eq!(COUNT.now.load(Ordering::Relaxed), 0);
    }
}
