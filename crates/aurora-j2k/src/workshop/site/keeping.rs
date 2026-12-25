//! The record that a texture leaves for the caller's cache (`Want::record`): what its block decoders gave, in a dense form (`samples`).
//!
//! Each block is written while it is still in the caches of the core that made it; one more piece puts them in order.

use super::super::made::Record;
use super::super::stock::lock;
use super::room::SMALL;
use crate::block::{Cell, SIDE};
use crate::file::{Block, Texture};
use crate::memory::List;
use crate::samples;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

#[derive(Default)]
pub struct Keeping {
    is_on: bool,
    forms: Mutex<Forms>,
    /// Blocks that are not in there yet.
    missing: AtomicUsize,
    record: Mutex<Option<Record>>,
    /// A smaller size of this picture is not for the fast path.
    is_narrow: AtomicBool,
}

/// The forms of the blocks in the order in which they ended, and where each of them is: a block that has none takes no byte.
#[derive(Default)]
struct Forms {
    bytes: List<u8>,
    places: List<(u32, u32)>,
}

/// What stands for a block of zeros, that never had a cell. It has a form as the others do.
static ZEROS: Cell = Cell([0; SIDE * SIDE]);

/// Bytes that the forms of these blocks take, about: 5 for 4 of the file, or fewer (counted in December 2026 over 695 textures of the grid:
/// 1.12 for the lossy blocks, 1.03 for the others), and some for each block.
fn room_for(blocks: &[Block]) -> usize {
    blocks.iter().map(|block| block.length as usize).sum::<usize>() * 5 / 4 + 16 * blocks.len()
}

impl Keeping {
    /// Nothing is there of a texture of so many blocks. `is_on`: a record is wanted.
    pub fn set(&mut self, is_on: bool, blocks: usize) {
        self.is_on = is_on;
        *self.is_narrow.get_mut() = false;
        *self.missing.get_mut() = blocks;
        *lock(&self.record) = None;
        if is_on {
            let forms = &mut *lock(&self.forms);
            forms.bytes.clear();
            forms.places.fit(blocks);
        }
    }

    pub fn is_on(&self) -> bool {
        self.is_on
    }

    /// Block `number` of these is over, if a record is wanted. True: that was the last one that was missing. `form`: memory to write it in.
    ///
    /// # Safety
    /// Nobody writes in `cell`, which is valid if `map` is not 0.
    pub unsafe fn add(&self, blocks: &[Block], number: usize, cell: *const Cell, map: u64, form: &mut Vec<u8>) -> bool {
        if !self.is_on {
            return false;
        }
        form.clear();
        // SAFETY: the caller's word.
        let cell = if map == 0 { &ZEROS } else { unsafe { &*cell } };
        // (without a form it leaves `form` empty)
        let _ = samples::write(cell, map, form);
        {
            let forms = &mut *lock(&self.forms);
            if forms.bytes.is_empty() {
                forms.bytes.reserve(room_for(blocks))
            }
            forms.places[number] = (forms.bytes.len() as u32, form.len() as u32);
            forms.bytes.extend_from_slice(form);
        }
        self.missing.fetch_sub(1, AcqRel) == 1
    }

    /// Puts the record together, from blocks that are all there. (There is none if one of them has no such form.)
    pub fn put_together(&self, texture: &Texture, file: &[u8]) {
        let forms = &mut *lock(&self.forms);
        let form = |block: usize| {
            let (start, length) = forms.places[block];
            &forms.bytes[start as usize..][..length as usize]
        };
        *lock(&self.record) = texture.record(file, form).map(Record::new);
        if forms.bytes.len() > SMALL {
            forms.bytes = List::default()
        }
    }

    /// Some samples between two levels are more than a picture that stops there can hold. That one would not take the fast path, and nobody
    /// else reads a record: this texture leaves none.
    pub fn refuse(&self) {
        self.is_narrow.store(true, Relaxed)
    }

    /// The record, for whoever asks first; once the texture is over. (Its last strip may be made after the record.)
    pub fn take(&self) -> Option<Record> {
        lock(&self.record).take().filter(|_| !self.is_narrow.load(Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::file;
    use super::*;
    use crate::one_picture::on_fast_path;

    /// A record that nobody has asked for goes with its texture; and one of whose blocks has no form leaves none.
    #[test]
    fn a_record_is_that_of_its_texture() {
        let (bytes, mut texture) = (file(1, [64, 64], 3, false), Texture::default());
        on_fast_path(&bytes, 0, &mut texture).expect("a file for the fast path");
        let blocks = texture.blocks();
        let without_form = Cell([i16::MIN; SIDE * SIDE]);
        let mut keeping = Keeping::default();
        for (map, is_asked, has_record) in [(0, false, true), (1, true, false), (0, true, true)] {
            keeping.set(true, blocks.len());
            for number in 0..blocks.len() {
                let map = if number == 1 { map } else { 0 };
                // SAFETY: nobody writes in the cell.
                let is_last = unsafe { keeping.add(blocks, number, &without_form, map, &mut vec![]) };
                assert_eq!(is_last, number + 1 == blocks.len());
            }
            keeping.put_together(&texture, &bytes);
            assert!(!is_asked || keeping.take().is_some() == has_record);
        }
        assert!(keeping.take().is_none(), "it is given once");
    }
}
