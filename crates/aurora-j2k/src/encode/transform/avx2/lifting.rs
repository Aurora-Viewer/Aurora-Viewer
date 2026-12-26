//! Both wavelets in vectors of 256 bits.
//!
//! All the steps of a sample follow each other while it is in a register. In plain loops, one a step, each loop reads what the one before
//! has just written, one sample further: across two of its stores, for which a processor waits. And the rows of a small picture are so
//! short that beginnings and ends are most of such loops.

use super::super::rows::{LINE, Line, RING, Ring, Row};
use super::super::samples::BY;
use super::super::{Low, Sample, Steps};
use std::arch::x86_64::*;

/// Samples that follow each other in a half of a row, in a vector. There is one only where the processor has AVX2.
pub trait Vector: Copy {
    type Sample: Sample;
    /// How many samples: a line has a whole number of vectors.
    const LANES: usize;
    const STEPS: usize;

    /// # Safety
    /// The processor has AVX2, and there are [`Vector::LANES`] samples there.
    unsafe fn load(from: *const Self::Sample) -> Self;

    /// # Safety
    /// There is room for [`Vector::LANES`] samples there.
    unsafe fn store(self, to: *mut Self::Sample);

    /// Their steps of a quantiser, one of which is one over `scale`.
    ///
    /// # Safety
    /// There is room for [`Vector::LANES`] of them there.
    unsafe fn store_steps(self, scale: f32, to: *mut i16);

    /// Every other sample from the first one on, and those between.
    ///
    /// # Safety
    /// There is room for half of [`Vector::LANES`] samples at both places.
    unsafe fn deal(self, even: *mut Self::Sample, odd: *mut Self::Sample);

    /// The samples after a step, from those on both sides of each.
    fn lifted<const STEP: usize>(self, before: Self, after: Self) -> Self;

    /// What [`Vector::next`] takes of a vector. It is asked twice for each, so this part is only made once.
    fn for_next(self) -> Self;

    /// The sample after each one of a vector, `following` being the next vector.
    fn next(own: Self, following: Self) -> Self;

    /// What [`Vector::previous`] takes of a vector.
    fn for_previous(self) -> Self;

    /// The sample before each one of a vector, `before` being the vector before.
    fn previous(own: Self, before: Self) -> Self;

    /// What [`Vector::previous`] takes of the vector before the first one of a row, which goes on there as in a mirror.
    fn for_first(self) -> Self;

    /// The samples of `other` in some lanes.
    fn or(self, other: Self, lanes: __m256i) -> Self;

    /// Zeros in all lanes but some.
    fn only(self, lanes: __m256i) -> Self;
}

/// Of the 9/7 wavelet.
#[derive(Clone, Copy)]
pub struct Reals(__m256);

impl Vector for Reals {
    type Sample = f32;
    const LANES: usize = 8;
    const STEPS: usize = 4;

    #[inline(always)]
    unsafe fn load(from: *const f32) -> Self {
        // SAFETY: the caller promises both.
        Reals(unsafe { _mm256_loadu_ps(from) })
    }

    #[inline(always)]
    unsafe fn store(self, to: *mut f32) {
        // SAFETY: the caller promises the room; a `Reals` is the proof that the processor has AVX2.
        unsafe { _mm256_storeu_ps(to, self.0) }
    }

    #[inline(always)]
    unsafe fn store_steps(self, scale: f32, to: *mut i16) {
        // SAFETY: as for `store`.
        unsafe {
            let steps = _mm256_cvttps_epi32(_mm256_mul_ps(self.0, _mm256_set1_ps(scale)));
            let steps = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(steps, steps));
            _mm_storeu_si128(to.cast(), _mm256_castsi256_si128(steps));
        }
    }

    #[inline(always)]
    unsafe fn deal(self, even: *mut f32, odd: *mut f32) {
        // SAFETY: as for `store`.
        unsafe {
            let dealt = _mm256_permutevar8x32_ps(self.0, _mm256_setr_epi32(0, 2, 4, 6, 1, 3, 5, 7));
            _mm_storeu_ps(even, _mm256_castps256_ps128(dealt));
            _mm_storeu_ps(odd, _mm256_extractf128_ps::<1>(dealt));
        }
    }

    #[inline(always)]
    fn lifted<const STEP: usize>(self, before: Self, after: Self) -> Self {
        // SAFETY: a `Reals` is the proof that the processor has AVX2.
        Reals(unsafe {
            let both = _mm256_add_ps(before.0, after.0);
            _mm256_add_ps(self.0, _mm256_mul_ps(_mm256_set1_ps(BY[STEP]), both))
        })
    }

    /// (each one lane down, and the first one last)
    #[inline(always)]
    fn for_next(self) -> Self {
        // SAFETY: a `Reals` is the proof that the processor has AVX2.
        Reals(unsafe { _mm256_permutevar8x32_ps(self.0, _mm256_setr_epi32(1, 2, 3, 4, 5, 6, 7, 0)) })
    }

    #[inline(always)]
    fn next(own: Self, following: Self) -> Self {
        // SAFETY: a `Reals` is the proof that the processor has AVX2.
        Reals(unsafe { _mm256_blend_ps::<0x80>(own.0, following.0) })
    }

    /// (each one lane up, and the last one first)
    #[inline(always)]
    fn for_previous(self) -> Self {
        // SAFETY: a `Reals` is the proof that the processor has AVX2.
        Reals(unsafe { _mm256_permutevar8x32_ps(self.0, _mm256_setr_epi32(7, 0, 1, 2, 3, 4, 5, 6)) })
    }

    #[inline(always)]
    fn previous(own: Self, before: Self) -> Self {
        // SAFETY: a `Reals` is the proof that the processor has AVX2.
        Reals(unsafe { _mm256_blend_ps::<0x01>(own.0, before.0) })
    }

    #[inline(always)]
    fn for_first(self) -> Self {
        self
    }

    #[inline(always)]
    fn or(self, other: Self, lanes: __m256i) -> Self {
        // SAFETY: a `Reals` is the proof that the processor has AVX2.
        Reals(unsafe { _mm256_blendv_ps(self.0, other.0, _mm256_castsi256_ps(lanes)) })
    }

    #[inline(always)]
    fn only(self, lanes: __m256i) -> Self {
        // SAFETY: a `Reals` is the proof that the processor has AVX2.
        Reals(unsafe { _mm256_and_ps(self.0, _mm256_castsi256_ps(lanes)) })
    }
}

/// Of the reversible 5/3 wavelet.
#[derive(Clone, Copy)]
pub struct Integers(__m256i);

impl Vector for Integers {
    type Sample = i16;
    const LANES: usize = 16;
    const STEPS: usize = 2;

    #[inline(always)]
    unsafe fn load(from: *const i16) -> Self {
        // SAFETY: the caller promises both.
        Integers(unsafe { _mm256_loadu_si256(from.cast()) })
    }

    #[inline(always)]
    unsafe fn store(self, to: *mut i16) {
        // SAFETY: the caller promises the room; an `Integers` is the proof that the processor has AVX2.
        unsafe { _mm256_storeu_si256(to.cast(), self.0) }
    }

    /// (whole numbers are their own steps)
    #[inline(always)]
    unsafe fn store_steps(self, _: f32, to: *mut i16) {
        // SAFETY: as for `store`.
        unsafe { self.store(to) }
    }

    #[inline(always)]
    unsafe fn deal(self, even: *mut i16, odd: *mut i16) {
        // SAFETY: as for `store`.
        unsafe {
            let order = _mm256_broadcastsi128_si256(_mm_setr_epi8(0, 1, 4, 5, 8, 9, 12, 13, 2, 3, 6, 7, 10, 11, 14, 15));
            let dealt = _mm256_permute4x64_epi64::<0xD8>(_mm256_shuffle_epi8(self.0, order));
            _mm_storeu_si128(even.cast(), _mm256_castsi256_si128(dealt));
            _mm_storeu_si128(odd.cast(), _mm256_extracti128_si256::<1>(dealt));
        }
    }

    #[inline(always)]
    fn lifted<const STEP: usize>(self, before: Self, after: Self) -> Self {
        // SAFETY: an `Integers` is the proof that the processor has AVX2.
        Integers(unsafe {
            let both = _mm256_add_epi16(before.0, after.0);
            if STEP == 0 {
                _mm256_sub_epi16(self.0, _mm256_srai_epi16::<1>(both))
            } else {
                _mm256_add_epi16(self.0, _mm256_srai_epi16::<2>(_mm256_add_epi16(both, _mm256_set1_epi16(2))))
            }
        })
    }

    #[inline(always)]
    fn for_next(self) -> Self {
        self
    }

    #[inline(always)]
    fn next(own: Self, following: Self) -> Self {
        // SAFETY: an `Integers` is the proof that the processor has AVX2.
        Integers(unsafe { _mm256_alignr_epi8::<2>(_mm256_permute2x128_si256::<0x21>(own.0, following.0), own.0) })
    }

    #[inline(always)]
    fn for_previous(self) -> Self {
        self
    }

    #[inline(always)]
    fn previous(own: Self, before: Self) -> Self {
        // SAFETY: an `Integers` is the proof that the processor has AVX2.
        Integers(unsafe { _mm256_alignr_epi8::<14>(own.0, _mm256_permute2x128_si256::<0x21>(before.0, own.0)) })
    }

    /// (only its last sample counts)
    #[inline(always)]
    fn for_first(self) -> Self {
        // SAFETY: an `Integers` is the proof that the processor has AVX2.
        Integers(unsafe { _mm256_broadcastw_epi16(_mm256_castsi256_si128(self.0)) })
    }

    #[inline(always)]
    fn or(self, other: Self, lanes: __m256i) -> Self {
        // SAFETY: an `Integers` is the proof that the processor has AVX2.
        Integers(unsafe { _mm256_blendv_epi8(self.0, other.0, lanes) })
    }

    #[inline(always)]
    fn only(self, lanes: __m256i) -> Self {
        // SAFETY: an `Integers` is the proof that the processor has AVX2.
        Integers(unsafe { _mm256_and_si256(self.0, lanes) })
    }
}

/// [`super::super::Machine::lift_down`].
#[inline]
#[target_feature(enable = "avx2")]
pub fn down<V: Vector>(ring: &mut Ring<V::Sample>, pair: usize, height: usize) {
    let vectors = ring.width().div_ceil(2).div_ceil(V::LANES);
    let (samples, size) = ring.flat();
    let half = (size / LINE / 2 + 1) * LINE;
    assert!(samples.len() == RING * size && vectors * V::LANES <= size - half);
    let samples = samples.as_mut_ptr();
    // SAFETY: a row that is in the ring.
    let row = |row: usize| unsafe { samples.add(row % RING * size) };
    for from in [0, half] {
        if pair >= V::STEPS / 2 && 2 * pair + 2 < height {
            // Every row is there. From the lowest one up, each is lifted between the one under it, which has just been, and the one above.
            for at in (0..vectors).map(|vector| from + vector * V::LANES) {
                // SAFETY: whole vectors of a half of rows that are there.
                unsafe {
                    let place = |up: usize| row(2 * pair + 2 - up).add(at);
                    let load = |up: usize| V::load(place(up));
                    let step = |up: usize, new: V| {
                        new.store(place(up));
                        new
                    };
                    let (second, third) = (load(2), load(3));
                    let first = step(1, load(1).lifted::<0>(second, load(0)));
                    let second = step(2, second.lifted::<1>(third, first));
                    if V::STEPS == 4 {
                        let fourth = load(4);
                        let third = step(3, third.lifted::<2>(fourth, second));
                        step(4, fourth.lifted::<3>(load(5), third));
                    }
                }
            }
            continue;
        }
        for step in 0..V::STEPS {
            let Some(own) = (2 * pair + 1).checked_sub(step).filter(|&row| row < height) else {
                continue;
            };
            // the picture goes on past its edges as in a mirror
            let above = if own == 0 { 1 } else { own - 1 };
            let below = if own + 1 == height { own - 1 } else { own + 1 };
            // SAFETY: as above.
            let (own, above, below) = unsafe { (row(own).add(from), row(above).add(from), row(below).add(from)) };
            for at in (0..vectors).map(|vector| vector * V::LANES) {
                // SAFETY: as above.
                unsafe {
                    let (samples, above, below) = (V::load(own.add(at)), V::load(above.add(at)), V::load(below.add(at)));
                    let new = match step {
                        0 => samples.lifted::<0>(above, below),
                        1 => samples.lifted::<1>(above, below),
                        2 => samples.lifted::<2>(above, below),
                        _ => samples.lifted::<3>(above, below),
                    };
                    new.store(own.add(at));
                }
            }
        }
    }
}

/// The ends of the two halves of a row in their last vectors, as sets of lanes.
struct End {
    /// The last even sample if nothing follows it: its odd neighbour has it on both sides, as the row goes on in a mirror. And the place of
    /// the odd one that is missing if an even one ends the row.
    even_again: __m256i,
    odd_again: __m256i,
    /// The samples that are there.
    low: __m256i,
    high: __m256i,
}

impl End {
    #[inline]
    #[target_feature(enable = "avx2")]
    fn of<V: Vector>(width: usize) -> Self {
        static BYTES: [[u8; 32]; 2] = [[0xFF; 32], [0; 32]];
        // the first `count` lanes
        let first = |count: usize| {
            let skipped = &BYTES.as_flattened()[32 - count * 32 / V::LANES..];
            let bytes: &[u8; 32] = skipped.first_chunk().expect("a vector has no more lanes");
            // SAFETY: 32 bytes.
            unsafe { _mm256_loadu_si256(bytes.as_ptr().cast()) }
        };
        let others = (width.div_ceil(2) - 1) % V::LANES;
        let (all, others) = (first(others + 1), first(others));
        let (last, none) = (_mm256_andnot_si256(others, all), _mm256_setzero_si256());
        if width.is_multiple_of(2) {
            End {
                even_again: last,
                odd_again: none,
                low: all,
                high: all,
            }
        } else {
            End {
                even_again: none,
                odd_again: last,
                low: all,
                high: others,
            }
        }
    }
}

/// Two steps, one for the odd samples and one for the even ones between them, all along a row. The vectors of both halves come in turn, and
/// leave one behind: the odd samples need the even one that follows.
struct TwoSteps<V, const ODD: usize, const EVEN: usize> {
    waiting: [V; 2],
    /// What the even ones that wait give for [`Vector::next`], and the odd ones that have left last for [`Vector::previous`].
    for_next: V,
    for_previous: Option<V>,
}

impl<V: Vector, const ODD: usize, const EVEN: usize> TwoSteps<V, ODD, EVEN> {
    #[inline(always)]
    fn new(first: [V; 2]) -> Self {
        TwoSteps {
            waiting: first,
            for_next: first[0].for_next(),
            for_previous: None,
        }
    }

    /// The odd samples before the even ones, once lifted.
    #[inline(always)]
    fn previous(&mut self, odd: V) -> V {
        let own = odd.for_previous();
        let before = if let Some(before) = self.for_previous {
            before
        } else {
            odd.for_first()
        };
        self.for_previous = Some(own);
        V::previous(own, before)
    }

    #[inline(always)]
    fn go_on(&mut self, following: [V; 2]) -> [V; 2] {
        let [even, odd] = std::mem::replace(&mut self.waiting, following);
        let own = std::mem::replace(&mut self.for_next, following[0].for_next());
        let odd = odd.lifted::<ODD>(even, V::next(own, self.for_next));
        [even.lifted::<EVEN>(self.previous(odd), odd), odd]
    }

    #[inline(always)]
    fn end(mut self, end: &End) -> [V; 2] {
        let [even, odd] = self.waiting;
        let next = V::next(self.for_next, self.for_next).or(even, end.even_again);
        let odd = odd.lifted::<ODD>(even, next);
        let previous = self.previous(odd);
        [even.lifted::<EVEN>(previous, odd.or(previous, end.odd_again)), odd]
    }
}

/// Where a half of a row goes, vector by vector.
trait Half<V: Vector>: Copy {
    /// # Safety
    /// There is room for vector number `vector`.
    unsafe fn put(self, vector: usize, samples: V);
}

#[derive(Clone, Copy)]
struct ToSteps {
    scale: f32,
    to: *mut i16,
}

impl<V: Vector> Half<V> for ToSteps {
    #[inline(always)]
    unsafe fn put(self, vector: usize, samples: V) {
        // SAFETY: the caller promises the room.
        unsafe { samples.store_steps(self.scale, self.to.add(vector * V::LANES)) }
    }
}

#[derive(Clone, Copy)]
struct ToRow<T> {
    even: *mut T,
    odd: *mut T,
}

impl<V: Vector> Half<V> for ToRow<V::Sample> {
    #[inline(always)]
    unsafe fn put(self, vector: usize, samples: V) {
        let at = vector * V::LANES / 2;
        // SAFETY: the caller promises the room.
        unsafe { samples.deal(self.even.add(at), self.odd.add(at)) }
    }
}

/// [`super::super::Machine::lift_along`].
#[inline]
#[target_feature(enable = "avx2")]
pub fn along<V: Vector>(mut row: Row<V::Sample>, low: Low<V::Sample>, high: Steps) {
    let width = row.width();
    let [even, odd] = row.split().map(|half| Line::flat(half));
    let room = |half: usize| half.next_multiple_of(V::LANES);
    let (evens, odds) = (room(width.div_ceil(2)), room(width / 2));
    assert!(width >= 2 && even.len() >= evens && odd.len() >= evens && high.to.len() >= odds);
    let high = ToSteps {
        scale: high.scale,
        to: high.to.as_mut_ptr(),
    };
    match low {
        Low::Steps(low) => {
            assert!(low.to.len() >= evens);
            let low = ToSteps {
                scale: low.scale,
                to: low.to.as_mut_ptr(),
            };
            // SAFETY: there is room for all vectors of both halves, and to read as many.
            unsafe { all_along::<V, _>([even.as_ptr(), odd.as_ptr()], width, low, high) };
        }
        Low::Further(mut next) => {
            let [even_of_next, odd_of_next] = next.split().map(Line::flat_mut);
            assert!(2 * even_of_next.len() >= evens && 2 * odd_of_next.len() >= evens);
            let low = ToRow {
                even: even_of_next.as_mut_ptr(),
                odd: odd_of_next.as_mut_ptr(),
            };
            // SAFETY: as above.
            unsafe { all_along::<V, _>([even.as_ptr(), odd.as_ptr()], width, low, high) };
        }
    }
}

/// # Safety
/// `halves` have as many whole vectors as the even samples of a row of `width` take; there is room in `low` for these, and in `high` for
/// those of the odd samples.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn all_along<V: Vector, L: Half<V>>(halves: [*const V::Sample; 2], width: usize, low: L, high: ToSteps) {
    let vectors = width.div_ceil(2).div_ceil(V::LANES);
    // SAFETY: the caller promises these, for all the numbers under `vectors`.
    let load = |vector: usize| unsafe { [V::load(halves[0].add(vector * V::LANES)), V::load(halves[1].add(vector * V::LANES))] };
    let put = |vector: usize, [even, odd]: [V; 2]| {
        // SAFETY: as above.
        unsafe {
            low.put(vector, even);
            high.put(vector, odd);
        }
    };
    let end = End::of::<V>(width);
    let mut first = TwoSteps::<V, 0, 1>::new(load(0));
    let [even, odd] = if V::STEPS == 2 {
        for vector in 1..vectors {
            put(vector - 1, first.go_on(load(vector)));
        }
        first.end(&end)
    } else if vectors == 1 {
        TwoSteps::<V, 2, 3>::new(first.end(&end)).end(&end)
    } else {
        let mut last = TwoSteps::<V, 2, 3>::new(first.go_on(load(1)));
        for vector in 2..vectors {
            put(vector - 2, last.go_on(first.go_on(load(vector))));
        }
        put(vectors - 2, last.go_on(first.end(&end)));
        last.end(&end)
    };
    // SAFETY: as above.
    unsafe {
        low.put(vectors - 1, even.only(end.low));
        // (the last vector of a row that ends with an even sample may have no odd one)
        if (vectors - 1) * V::LANES < width / 2 {
            high.put(vectors - 1, odd.only(end.high));
        }
    }
}
