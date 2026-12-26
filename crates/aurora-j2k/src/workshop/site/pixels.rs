//! The picture itself: RGBA8, level after level, in one piece of memory that the pieces write row by row.

use super::room::Room;
use crate::picture::Mip;
use std::ops::Range;

/// A picture of one colour, as small as it may be: the first texels of any picture whose texels are all alike.
pub const SMALLEST: [Mip; 3] = [
    Mip {
        width: 4,
        height: 4,
        start: 0,
    },
    Mip {
        width: 2,
        height: 2,
        start: 64,
    },
    Mip {
        width: 1,
        height: 1,
        start: 80,
    },
];

#[derive(Default)]
pub struct Pixels {
    levels: Vec<Mip>,
    room: Room,
}

impl Pixels {
    /// Nobody has written anything of a picture with these levels.
    pub fn set(&mut self, levels: &[Mip]) {
        self.levels.clear();
        self.levels.extend_from_slice(levels);
        self.room.fit(self.size());
    }

    /// The picture is there already.
    pub fn set_made(&mut self, levels: Vec<Mip>, bytes: Vec<u8>) {
        self.levels = levels;
        assert!(self.size() <= bytes.len(), "a level lies past the end");
        self.room = Room::of(bytes);
    }

    /// The texture is gone.
    pub fn clear(&mut self) {
        self.levels.clear();
        self.room.leave();
    }

    pub fn levels(&self) -> &[Mip] {
        &self.levels
    }

    /// Bytes of all the levels.
    pub fn size(&self) -> usize {
        self.levels.last().map_or(0, |last| last.start + last.bytes())
    }

    /// Where the first level starts, and the others after it.
    pub fn start(&self) -> *mut u8 {
        self.room.start(self.size())
    }

    /// The first `size` bytes. `None`: nobody has written any.
    ///
    /// # Safety
    /// They are made, and nobody writes there any more.
    pub unsafe fn bytes(&self, size: usize) -> Option<&[u8]> {
        // SAFETY: the caller's word.
        unsafe { self.room.bytes(size) }
    }

    /// Some rows of pixels of a level.
    ///
    /// # Safety
    /// They are made, and nobody writes there any more.
    pub unsafe fn rows(&self, level: usize, rows: Range<usize>) -> &[u8] {
        let mip = &self.levels[level];
        assert!(rows.start <= rows.end && rows.end <= mip.height, "past the end of the level");
        let line = 4 * mip.width;
        // SAFETY: the caller's word, and there is room for every level.
        unsafe { std::slice::from_raw_parts(self.start().add(mip.start + line * rows.start), line * rows.len()) }
    }

    /// The same, to be written.
    ///
    /// # Safety
    /// They are made, and nobody else reads or writes there.
    #[expect(clippy::mut_from_ref, reason = "the pieces share the rows out")]
    unsafe fn rows_mut(&self, level: usize, rows: Range<usize>) -> &mut [u8] {
        let mip = &self.levels[level];
        assert!(rows.start <= rows.end && rows.end <= mip.height, "past the end of the level");
        let line = 4 * mip.width;
        // SAFETY: the caller's word, and there is room for every level.
        unsafe { std::slice::from_raw_parts_mut(self.start().add(mip.start + line * rows.start), line * rows.len()) }
    }

    /// Makes a picture of one colour: these levels, or 4 x 4 texels if the caller is content with that.
    pub fn fill(&mut self, colour: [u8; 4], levels: &[Mip], is_small: bool) {
        self.set(if is_small { &SMALLEST } else { levels });
        let size = self.size();
        // SAFETY: nobody else knows this memory, and there is that much of it.
        fill(colour, unsafe { std::slice::from_raw_parts_mut(self.start(), size) });
    }

    /// The colour of a picture whose texels are all alike.
    ///
    /// # Safety
    /// The first level is made, and nobody writes there any more.
    pub unsafe fn one_colour(&self) -> Option<[u8; 4]> {
        // SAFETY: the caller's word.
        let texels = unsafe { self.rows(0, 0..self.levels[0].height) }.as_chunks::<4>().0;
        texels.iter().all(|texel| *texel == texels[0]).then(|| texels[0])
    }

    /// For a cut-out texture: what an alpha test at `cutoff` draws stays the same share of every level, by the rule of the viewer
    /// (`preserve_alpha_coverage`). Alpha is only ever raised, and the first level and the colours never change. `raised` says which rows
    /// of a level may change.
    ///
    /// # Safety
    /// The picture is made; nobody else reads or writes the rows that `raised` gives, and nobody writes elsewhere.
    pub unsafe fn keep_coverage<R: Iterator<Item = Range<usize>>>(&self, cutoff: u8, raised: impl Fn(usize) -> R) {
        let cut = usize::from(cutoff.max(1));
        let count = |level: usize| {
            let mut texels = [0u32; 256];
            // SAFETY: the caller's word.
            for texel in unsafe { self.rows(level, 0..self.levels[level].height) }.as_chunks::<4>().0 {
                texels[usize::from(texel[3])] += 1
            }
            texels
        };
        let texels = |level: usize| (self.levels[level].width * self.levels[level].height) as f32;
        let share = count(0)[cut..].iter().sum::<u32>() as f32 / texels(0);
        if share <= 0.0 || share >= 1.0 {
            return;
        }
        for level in 1..self.levels.len() {
            let had = count(level);
            // texels of so much alpha or more
            let mut kept = [0u32; 257];
            for alpha in (0..256).rev() {
                kept[alpha] = kept[alpha + 1] + had[alpha]
            }
            let wanted = share * texels(level);
            if kept[cut] as f32 >= wanted {
                continue;
            }
            let far = |alpha: usize| (kept[alpha] as f32 - wanted).abs();
            let nearest = |a: &usize, b: &usize| far(*a).total_cmp(&far(*b)).then(a.cmp(b));
            let threshold = (1..=cut).min_by(nearest).unwrap_or(cut);
            if threshold == cut {
                continue;
            }
            for rows in raised(level) {
                // SAFETY: the caller's word.
                for texel in unsafe { self.rows_mut(level, rows) }.as_chunks_mut::<4>().0 {
                    texel[3] = (usize::from(texel[3]) * cut / threshold).min(255) as u8
                }
            }
        }
    }
}

/// `pixels` in that colour. A large picture goes past the caches, which it would only empty (measured on a small core, December 2026: 0.45
/// ms a million pixels instead of 0.88).
fn fill(colour: [u8; 4], pixels: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if pixels.len() >= 1 << 20 {
        use std::arch::x86_64::*;
        // SAFETY: any bytes are a vector, and the other way round.
        let (head, body, tail) = unsafe { pixels.align_to_mut::<__m128i>() };
        if head.len().is_multiple_of(4) {
            for rest in [head, tail] {
                rest.as_chunks_mut::<4>().0.fill(colour)
            }
            // SAFETY: every x86-64 processor has SSE2, and the vectors of a slice are aligned.
            unsafe {
                let four = _mm_set1_epi32(i32::from_ne_bytes(colour));
                for vector in body {
                    _mm_stream_si128(vector, four)
                }
                _mm_sfence();
            }
            return;
        }
    }
    pixels.as_chunks_mut::<4>().0.fill(colour)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wherever the memory starts, and whatever is left at its ends.
    #[test]
    fn a_large_picture_is_filled_to_its_ends() {
        let colour = [1, 2, 3, 4];
        for before in [0, 4, 8, 12] {
            for size in [1 << 20, (1 << 20) + 4] {
                let mut bytes = vec![0; before + size + 4];
                fill(colour, &mut bytes[before..][..size]);
                let is_right = |(place, texel): (usize, &[u8; 4])| {
                    let is_inside = (before..before + size).contains(&(4 * place));
                    *texel == if is_inside { colour } else { [0; 4] }
                };
                assert!(
                    bytes.as_chunks::<4>().0.iter().enumerate().all(is_right),
                    "{size} bytes from {before} on"
                );
            }
        }
    }
}
