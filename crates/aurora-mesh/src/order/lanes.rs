// Follows the rules of meshoptimizer 1.3, Copyright (c) 2016-2026 Arseny Kapoulkine (MIT): notice in ../order.rs and NOTICE.md.

//! The way of [`super::reorder`] for x86-64 processors with AVX: the row of the cache in 16-bit lanes.
//!
//! A step first strikes the drawn triangle from its corners' blocks. Then it compares the 8 lanes of the row with the three corners: a mask
//! says which entries leave, one table how many places each of the others moves back, another the shuffle that closes the gaps. The lists
//! of the entries that stay are copied one after the other into the flat list of the offers, which are played as in [`super::steps`]. A
//! step that meets a hub goes through [`super::remove`] and [`super::rescore`], like those of [`super::steps`].
//!
//! The same code serves two kinds of processors, told apart by `DEEP`. Those with AVX2 hold several hundred instructions at once: with
//! `DEEP`, the corners' offers are played first, and the best of them is taken for the next triangle, which starts the next step early. It
//! is the right one three times in four, and the end of the step sets it right otherwise. The first ones with AVX (Sandy Bridge, Ivy
//! Bridge) hold too few instructions to gain from it. Nothing here needs more than SSSE3, SSE4.1, POPCNT and the 256-bit moves of AVX: AVX2
//! and BMI made the same code no faster.

use super::x86::Sse2;
use super::{CAP, CODES, DRAWN, Extra, HUB_BIT, KEPT, NARROW, ONE, SLOTS, SPARE, Tables, VERTICES, prepare, remove, rescore};
use crate::hidden;
use std::arch::x86_64::*;

pub(super) type Narrow = Tables<u16, NARROW>;

/// The record before the first offer. Every score is a whole number of 2^-31, so an offer above zero is above this too; and the keys made
/// from it are ordinary f64, where those made from 0 would be subnormal.
const START: i32 = 0x0010_0000;

/// A face between two steps.
struct Face {
    tb: *mut Narrow,
    /// The memory that the hubs' blocks speak of.
    hubs: *mut [u16],
    /// Where the next triangle is written.
    out: *mut u16,
    /// The next triangle: always an undrawn one, from the lists or found by the cursor.
    t: u16,
    /// The lanes of the row in use, and `HUB_BIT` when one of them is a hub.
    len: usize,
    codes: usize,
    /// No triangle before this one is left.
    cursor: usize,
}

/// The triangle that a step draws: its corners, their codes, and `HUB_BIT` when one of them or of the row is a hub.
struct Drawn {
    tri: __m128i,
    v: [usize; 3],
    s: [usize; 3],
    hub: usize,
}

/// Orders a face of 3 to `NARROW - SPARE` triangles and at most `VERTICES - 1` vertices.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline(never)]
pub fn order<const DEEP: bool>(
    indices: &mut [u16],
    vertices: usize,
    tb: &mut Narrow,
    extra: &mut Extra<u16>,
    hubs: &mut Vec<u16>,
    mut sources: Option<&mut Vec<u32>>,
) -> bool {
    let n = indices.len() / 3;
    assert!((3..=NARROW - SPARE).contains(&n) && vertices < VERTICES && indices.len() == 3 * n);
    if !prepare(indices, vertices, tb, extra, hubs) {
        return false;
    }
    tb.row.vertex = [0; 32];
    tb.row.code = [0; 32];
    let mut f = Face {
        tb,
        hubs: hubs.as_mut_slice(),
        out: indices.as_mut_ptr(),
        t: 0,
        len: 0,
        codes: 0,
        cursor: 0,
    };
    // SAFETY: what `prepare` has just made is what holds between two steps (`Tables`), and the assertion gave the bounds. `out` goes three
    // numbers further at each step: the last triangle is written where three numbers are left.
    unsafe {
        for _ in 0..n - 1 {
            if let Some(ids) = &mut sources {
                ids.push(u32::from(f.t));
            }
            step::<DEEP>(&mut f);
        }
        if let Some(ids) = sources {
            ids.push(u32::from(f.t));
        }
        f.out.copy_from_nonoverlapping((&raw const (*f.tb).tri[usize::from(f.t)]).cast(), 3);
    }
    true
}

/// Draws the triangle `f.t` and chooses the next one.
///
/// # Safety
/// What holds between two steps, and `f.t` is not the last triangle.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn step<const DEEP: bool>(f: &mut Face) {
    // SAFETY: the caller's promise, for each of these parts of a step. Without a hub the flat list has 19 blocks at most.
    unsafe {
        let d = open(f);
        if d.hub != 0 {
            let won = step_hubs(f, &d);
            return choose(f, won);
        }
        let part = corners::<DEEP>(f, &d);
        if !DEEP {
            let fill = entries::<DEEP>(f, part);
            let mut p = Play::new::<DEEP>(f.tb, fill);
            p.play();
            let key = p.key();
            return choose(f, p.at(key));
        }
        let mut p = Play::new::<DEEP>(f.tb, part);
        p.play();
        let key = p.key();
        let guess = p.at(key).1;
        // the other offers take the place of the padding, and are played from there
        let fill = entries::<DEEP>(f, part);
        let mut p = Play::new::<DEEP>(f.tb, fill);
        p.go_on(part, key);
        p.play();
        let key = p.key();
        let (record, winner) = p.at(key);
        f.t = guess;
        if winner != guess || record <= START {
            // This has to stay a branch: a choice would wait for the winner, and the guess would be of no use.
            hidden::branch();
            choose(f, (record, winner));
        }
    }
}

/// Writes the triangle `f.t` out, and reads its corners.
///
/// # Safety
/// As for [`step`].
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn open(f: &mut Face) -> Drawn {
    // SAFETY: `t` is a triangle. `out` is at `3 * k`, at most `3 * n - 6`, where four numbers fit: the next triangle covers the fourth.
    unsafe {
        let tb = f.tb;
        let c = (&raw const (*tb).tri).cast::<[u16; 4]>().add(usize::from(f.t));
        let tri = _mm_loadl_epi64(c.cast());
        _mm_storel_epi64(f.out.cast(), tri);
        f.out = f.out.add(3);
        (&raw mut (*tb).score).cast::<u32>().add(usize::from(f.t)).write(DRAWN);
        let v = [usize::from((*c)[0]), usize::from((*c)[1]), usize::from((*c)[2])];
        let s = [code(tb, v[0]), code(tb, v[1]), code(tb, v[2])];
        let hub = (s[0] | s[1] | s[2] | f.codes) & HUB_BIT;
        Drawn { tri, v, s, hub }
    }
}

/// Takes the triangle out of its corners' lists, renews the row and puts the corners' offers in the flat list: gives its length.
///
/// # Safety
/// As for [`step`], `d` comes from [`open`], and there is no hub.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn corners<const DEEP: bool>(f: &mut Face, d: &Drawn) -> usize {
    // SAFETY: a corner of an undrawn triangle has a count of 1 at least, and `SLOTS` at most without a hub: its codes are below `CODES`.
    unsafe {
        let (tb, Drawn { v, s, .. }) = (f.tb, d);
        let tt = same(_mm_cvtsi32_si128(i32::from(f.t)));
        let mut fill = 0;
        // The corners lose `t` and take the places 0, 1 and 2.
        let mut corner = |k: usize| {
            let block = strike(tb, v[k], s[k] / ONE, tt);
            put::<DEEP>(tb, fill, block, gain(&raw const (*tb).enter, k * CODES + s[k]));
            fill += s[k] / ONE - 1;
            let new = (s[k] & !(ONE - 1)) - ONE + k;
            set_code(tb, v[k], new as u16);
            new as u16
        };
        let fresh = [corner(0), corner(1), corner(2)];
        f.len = renew(tb, d.tri, f.len);
        let codes = (&raw mut (*tb).row.code).cast::<u16>();
        codes.write(fresh[0]);
        codes.add(1).write(fresh[1]);
        codes.add(2).write(fresh[2]);
        fill
    }
}

/// Puts the offers of the other entries of the row in the flat list, after the first `fill`: gives its length.
///
/// # Safety
/// [`corners`] has just renewed the row, without a hub.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn entries<const DEEP: bool>(f: &Face, mut fill: usize) -> usize {
    // SAFETY: a lane holds a vertex plus one and its code, or 0 and a code without a triangle: this one reads and writes the places before
    // the first vertex, which are there for that. A row has 19 entries at most, of `SLOTS` offers at most.
    unsafe {
        let tb = f.tb;
        let vertices = (&raw const (*tb).row.vertex).cast::<u16>();
        let codes = (&raw const (*tb).row.code).cast::<u16>();
        let gains = (&raw const (*tb).row.gain).cast::<u16>();
        let mut i = 3;
        while i < f.len {
            // two at a time: the lane after the last entry holds nobody
            for i in [i, i + 1] {
                let v = usize::from(vertices.add(i).read()).wrapping_sub(1);
                let c = codes.add(i).read();
                set_code(tb, v, c);
                let d = gain(&raw const (*tb).moved, usize::from(gains.add(i).read()));
                put::<DEEP>(tb, fill, _mm_load_si128(home(tb, v)), d);
                fill += usize::from(c) / ONE;
            }
            i += 2;
        }
        fill
    }
}

/// The part of a step between [`open`] and [`choose`] when there is a hub among the corners or in the row.
///
/// # Safety
/// As for [`step`], and `d` comes from [`open`].
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline(never)]
unsafe fn step_hubs(f: &mut Face, d: &Drawn) -> (i32, u16) {
    // SAFETY: nothing else uses the tables and the hubs' memory meanwhile, and they are those of `prepare`.
    unsafe {
        let left = remove::<u16, Sse2>(&mut (*f.tb).lists, &mut *f.hubs, d.v, f.t);
        f.len = renew(f.tb, d.tri, f.len);
        let tb = &mut *f.tb;
        (0..3).for_each(|k| tb.row.code[k] = (left[k] + k) as u16);
        let row = tb.row.vertex.iter().zip(&tb.row.code).take(f.len);
        let row = row.map(|(&v, &s)| (usize::from(v) - 1, usize::from(s)));
        let (record, winner, codes) = rescore::<u16, Sse2, NARROW>(&mut tb.ids, &mut tb.delta, &mut tb.score, &mut tb.lists, &*f.hubs, row);
        f.codes = codes;
        (record, winner)
    }
}

/// The next triangle is the winner. When no offer is above zero, nothing is linked to what was drawn: it is the first one left.
///
/// # Safety
/// As for [`step`]: a triangle is left.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn choose(f: &mut Face, (record, winner): (i32, u16)) {
    f.t = winner;
    if record <= START {
        // SAFETY: an undrawn triangle stops the cursor.
        while unsafe { (&raw const (*f.tb).score).cast::<u32>().add(f.cursor).read() } == DRAWN {
            f.cursor += 1;
        }
        f.t = f.cursor as u16;
    }
}

/// Renews the row after the triangle of corners `tri`, whose codes are left to write, and returns its length.
///
/// # Safety
/// The row holds `len` entries, 19 at most, as [`Tables`] says.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn renew(tb: *mut Narrow, tri: __m128i, len: usize) -> usize {
    // SAFETY: a mask has 8 bits, the tables 256 vectors. Three corners and at most 16 entries stay: with the lanes cleared after them, 27
    // of the 32.
    unsafe {
        let tri = _mm_add_epi16(tri, _mm_set1_epi16(1));
        let a = _mm_shuffle_epi8(tri, hidden::vector(_mm_set1_epi16(0x0100)));
        let b = _mm_shuffle_epi8(tri, hidden::vector(_mm_set1_epi16(0x0302)));
        let c = _mm_shuffle_epi8(tri, hidden::vector(_mm_set1_epi16(0x0504)));
        // the lanes of the drawn corners, and those to drop: these, the places 16 and more, and the entries without a triangle
        let masks = |vertex: __m128i, code: __m128i| {
            let drawn = _mm_or_si128(_mm_cmpeq_epi16(vertex, a), _mm_cmpeq_epi16(vertex, b));
            let drawn = _mm_or_si128(drawn, _mm_cmpeq_epi16(vertex, c));
            let far = _mm_slli_epi16::<{ 15 - KEPT.trailing_zeros() as i32 }>(code);
            let empty = _mm_cmpgt_epi16(_mm_set1_epi16(ONE as i16), code);
            let out = _mm_or_si128(_mm_or_si128(far, empty), drawn);
            let m = _mm_movemask_epi8(_mm_packs_epi16(drawn, out)) as u32;
            ((m & 0xff) as usize, m >> 8)
        };
        let row = &raw mut (*tb).row;
        let vertices = (&raw mut (*row).vertex).cast::<u16>();
        let codes = (&raw mut (*row).code).cast::<u16>();
        let gains = (&raw mut (*row).gain).cast::<u16>();
        let write = |to: usize, vertex: __m128i, code: __m128i, back: __m128i, out: u32| {
            let squeeze = _mm_load_si128((&raw const (*tb).squeeze.0).cast::<__m128i>().add(out as usize));
            let gain = _mm_add_epi16(_mm_slli_epi16::<2>(code), back);
            let code = _mm_add_epi16(code, back);
            _mm_storeu_si128(vertices.add(to).cast(), _mm_shuffle_epi8(vertex, squeeze));
            _mm_storeu_si128(codes.add(to).cast(), _mm_shuffle_epi8(code, squeeze));
            _mm_storeu_si128(gains.add(to).cast(), _mm_shuffle_epi8(gain, squeeze));
            to + 8 - _popcnt32(out as i32) as usize
        };
        let backs = (&raw const (*tb).back.0).cast::<__m128i>();
        let block = |k: usize| {
            (
                _mm_load_si128(vertices.cast::<__m128i>().add(k)),
                _mm_load_si128(codes.cast::<__m128i>().add(k)),
            )
        };
        let (vertex, code) = block(0);
        // up to three blocks, all read before the first is written
        let more = (len > 8).then(|| [block(1), block(2)]);
        let (drawn, out) = masks(vertex, code);
        _mm_storel_epi64(vertices.cast(), tri);
        let mut to = write(3, vertex, code, _mm_load_si128(backs.add(drawn)), out);
        let Some(more) = more else { return to };
        let mut before = _popcnt32(drawn as i32);
        let mut lane = _mm_setr_epi16(8, 9, 10, 11, 12, 13, 14, 15);
        for (vertex, code) in &more[..if len <= 16 { 1 } else { 2 }] {
            // what is after the last entry is not of this row
            let here = _mm_cmpgt_epi16(_mm_set1_epi16(len as i16), lane);
            lane = _mm_add_epi16(lane, _mm_set1_epi16(8));
            let (vertex, code) = (_mm_and_si128(*vertex, here), _mm_and_si128(*code, here));
            let (drawn, out) = masks(vertex, code);
            let back = _mm_sub_epi16(_mm_load_si128(backs.add(drawn)), _mm_set1_epi16(before as i16));
            before += _popcnt32(drawn as i32);
            to = write(to, vertex, code, back, out);
        }
        let none = _mm_setzero_si128();
        _mm_storeu_si128(vertices.add(to).cast(), none);
        _mm_storeu_si128(codes.add(to).cast(), none);
        _mm_storeu_si128(gains.add(to).cast(), none);
        to
    }
}

/// The offers of the flat list being played, four at a time: each delta is added to the score of its triangle, one after the other.
struct Play {
    scores: *mut f32,
    first: *const u16,
    id: *const u16,
    end: *const u16,
    delta: *const f32,
    tags: __m128i,
    low: __m128d,
    high: __m128d,
}
impl Play {
    /// The first `fill` offers.
    ///
    /// # Safety
    /// `fill` is at most `CAP - 4`, and the first `fill` numbers are below `NARROW`.
    #[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
    #[inline]
    unsafe fn new<const DEEP: bool>(tb: *mut Narrow, fill: usize) -> Play {
        // SAFETY: the padding makes every number of the last group one of a score, and the group ends before `CAP`.
        unsafe {
            let ids = (&raw mut (*tb).ids).cast::<u16>();
            let deltas = (&raw mut (*tb).delta).cast::<f32>();
            // four spare numbers: padding offers to one score would wait for each other
            _mm_storel_epi64(ids.add(fill).cast(), _mm_setr_epi16(-8, -7, -6, -5, 0, 0, 0, 0));
            _mm_storeu_ps(deltas.add(fill), _mm_setzero_ps());
            let key = _mm_castsi128_pd(_mm_set1_epi64x(i64::from(START) << 32 | 0xffff_ffff));
            // With `DEEP`, the first loads wait until `fill` is known, and with it the addresses of the stores before them. Read too early
            // they would be done again, with all that follows. The other processors lose more by waiting.
            let start = if DEEP { hidden::index(fill) - fill } else { 0 };
            Play {
                scores: (&raw mut (*tb).score).cast(),
                first: ids,
                id: ids.add(start),
                end: ids.add(fill),
                delta: deltas.add(start),
                // one pair of tags serves the lanes 0 and 1 of a group, then 2 and 3: `key` brings `high` back by 2
                tags: _mm_setr_epi32(CAP as i32, CAP as i32 - 1, 0, 0),
                low: key,
                high: key,
            }
        }
    }
    /// Leaves out the first `part` offers, already played: `key` is the best of them.
    ///
    /// # Safety
    /// Nothing is played yet, and `part` is not above the count of the offers.
    #[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
    #[inline]
    unsafe fn go_on(&mut self, part: usize, key: __m128d) {
        // SAFETY: the caller's promise.
        unsafe { (self.id, self.delta) = (self.id.add(part), self.delta.add(part)) };
        self.tags = _mm_sub_epi32(self.tags, _mm_set1_epi32(part as i32));
        self.low = key;
        self.high = _mm_castsi128_pd(_mm_add_epi64(_mm_castpd_si128(key), _mm_set1_epi64x(2)));
    }
    /// Plays what is left.
    ///
    /// # Safety
    /// As for [`Play::new`].
    #[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
    #[inline]
    unsafe fn play(&mut self) {
        while self.id < self.end {
            // SAFETY: `new` says why four offers can be read, and why their numbers are those of a score.
            unsafe {
                let one = |k: usize| {
                    let score = self.scores.add(usize::from(self.id.add(k).read()));
                    let sum = _mm_add_ss(_mm_load_ss(score), _mm_load_ss(self.delta.add(k)));
                    _mm_store_ss(score, sum);
                    sum
                };
                let (a, b, c, d) = (one(0), one(1), one(2), one(3));
                // The sum's bits above a falling tag, read as f64: the greatest is that of the first best offer. A sum is never a NaN.
                let tag = _mm_castsi128_ps(self.tags);
                self.low = _mm_max_pd(self.low, _mm_castps_pd(_mm_unpacklo_ps(tag, _mm_unpacklo_ps(a, b))));
                self.high = _mm_max_pd(self.high, _mm_castps_pd(_mm_unpacklo_ps(tag, _mm_unpacklo_ps(c, d))));
                self.tags = _mm_sub_epi32(self.tags, _mm_set1_epi32(4));
                self.id = self.id.add(4);
                // two pointers: an address of one register lets the older processors keep the load and the addition in one piece
                self.delta = hidden::pointer(self.delta.add(4));
            }
        }
    }
    /// The greatest key so far, in both halves.
    #[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
    #[inline]
    fn key(&self) -> __m128d {
        let high = _mm_castsi128_pd(_mm_sub_epi64(_mm_castpd_si128(self.high), _mm_set1_epi64x(2)));
        let best = _mm_max_pd(self.low, high);
        let best = _mm_max_sd(best, _mm_unpackhi_pd(best, best));
        _mm_unpacklo_pd(best, best)
    }
    /// The bits of the sum of a key, and the triangle of its offer: any triangle when no offer is above `START`.
    ///
    /// # Safety
    /// As for [`Play::new`].
    #[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
    #[inline]
    unsafe fn at(&self, key: __m128d) -> (i32, u16) {
        let key = _mm_cvtsi128_si64(_mm_castpd_si128(key));
        let place = CAP.wrapping_sub((key & 0xffff_ffff) as usize) % CAP;
        // SAFETY: below `CAP`.
        ((key >> 32) as i32, unsafe { self.first.add(place).read() })
    }
}

/// Takes `t`, broadcast in `tt`, out of the block of `v`, which has `count` triangles: the last one takes its place.
///
/// # Safety
/// `v` is a vertex and `count` is 1 to `SLOTS`.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn strike(tb: *mut Narrow, v: usize, count: usize, tt: __m128i) -> __m128i {
    // SAFETY: the last number, and one more that is inside the table too.
    unsafe {
        let home = home(tb, v);
        let block = _mm_load_si128(home);
        let last = same(_mm_loadu_si32(home.cast::<u16>().add(count - 1).cast()));
        let block = _mm_blendv_epi8(block, last, _mm_cmpeq_epi16(block, tt));
        _mm_store_si128(home, block);
        block
    }
}

/// The first 16 bits in every lane.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
fn same(x: __m128i) -> __m128i {
    _mm_shuffle_epi8(x, hidden::vector(_mm_set1_epi16(0x0100)))
}
/// # Safety
/// `v` is a vertex, or the place before the first one, where the block is not a list.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn home(tb: *mut Narrow, v: usize) -> *mut __m128i {
    // SAFETY: the caller's promise. The place before the first block is the end of `code`.
    unsafe { (&raw mut (*tb).lists.home).cast::<__m128i>().wrapping_add(v) }
}
/// # Safety
/// `v` is a vertex.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn code(tb: *mut Narrow, v: usize) -> usize {
    // SAFETY: the caller's promise.
    unsafe { usize::from((&raw const (*tb).lists.code).cast::<u16>().add(v).read()) }
}
/// # Safety
/// `v` is a vertex, or the place before the first one: the end of `before`.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn set_code(tb: *mut Narrow, v: usize, code: u16) {
    // SAFETY: the caller's promise.
    unsafe { (&raw mut (*tb).lists.code).cast::<u16>().wrapping_add(v).write(code) }
}
/// A gain of a table, for 8 offers.
///
/// # Safety
/// `i` is in the table.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn gain<const M: usize>(table: *const [f32; M], i: usize) -> __m256 {
    debug_assert!(i < M);
    // SAFETY: the caller's promise.
    unsafe { _mm256_broadcast_ss(&*table.cast::<f32>().add(i)) }
}
/// Writes a whole block at the end of the flat list: the offers after it cover what is not a triangle of the vertex.
///
/// # Safety
/// `fill` is at most `CAP - SLOTS`.
#[target_feature(enable = "avx,ssse3,sse4.1,popcnt")]
#[inline]
unsafe fn put<const DEEP: bool>(tb: *mut Narrow, fill: usize, block: __m128i, d: __m256) {
    debug_assert!(fill <= CAP - SLOTS);
    // SAFETY: the caller's promise.
    unsafe {
        _mm_storeu_si128((&raw mut (*tb).ids).cast::<u16>().add(fill).cast(), block);
        let to = (&raw mut (*tb).delta).cast::<f32>().add(fill);
        if DEEP {
            // Two halves, that the compiler does not put together again: 1 to 2 ns less per triangle there, and 1 ns more on the others.
            _mm_storeu_ps(to, _mm256_castps256_ps128(d));
            _mm_storeu_ps(hidden::pointer(to).cast_mut().add(4), _mm256_castps256_ps128(d));
        } else {
            _mm256_storeu_ps(to, d);
        }
    }
}
