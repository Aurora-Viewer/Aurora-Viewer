// The rules below and the score tables are those of the vertex cache ordering of meshoptimizer 1.3 (vcacheoptimizer.cpp), which this file
// follows to the last bit with code of its own. MIT notice of meshoptimizer.h, also in NOTICE.md:
/*
 * Copyright (c) 2016-2026 Arseny Kapoulkine
 *
 * Permission is hereby granted, free of charge, to any person
 * obtaining a copy of this software and associated documentation
 * files (the "Software"), to deal in the Software without
 * restriction, including without limitation the rights to use,
 * copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the
 * Software is furnished to do so, subject to the following
 * conditions:
 *
 * The above copyright notice and this permission notice shall be
 * included in all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
 * EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
 * OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
 * NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
 * HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
 * WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 * FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
 * OTHER DEALINGS IN THE SOFTWARE.
 */

//! The draw order of a face's triangles for a 16-entry vertex cache.
//!
//! The rules, whose result is wanted to the last bit since blended faces show this order on screen. A row holds the last 16 vertices drawn.
//! A vertex is worth [`PLACE`] of its place in the row (nothing outside) plus [`COUNT`] of its undrawn triangles, a triangle the sum of its
//! three corners, in f32. The first triangle is number 0. After each one:
//! 1. it leaves the list of each of its corners, the last of the list taking its place;
//! 2. its corners enter the front of the row, the others keep their order behind them;
//! 3. for each vertex of the row in turn, those just pushed out included, and each triangle of its list in turn, the change of the vertex's
//!    worth is added to the triangle's running sum, and that sum, as it then is, is offered;
//! 4. the first of the greatest offers is drawn next; without any offer, the undrawn triangle of the lowest number.
//!
//! Every vertex that moved in the row gives its undrawn triangles a new score, and the first best score names the next triangle. A step
//! changes about 6 vertices and 18 scores, so the time is in those few loads, additions and stores, and in the wait for the winner.
//!
//! - A vertex's undrawn triangles sit in a block of 8 numbers of its own ([`SLOTS`]): they are copied whole into the flat list of the
//!   step's offers, which advances by the real count. No loop per vertex, so no branch to mispredict. The rare longer lists are elsewhere.
//! - A vertex's count and place in the row make one small code, and what a move adds to a score is read from a table by that code.
//! - The row holds only the vertices that still have triangles, each with its place. The three corners are taken out of it through a mask
//!   of their places, without a branch.
//! - The scores are played in groups of four. The f32's bits above a falling tag make a number that is greatest for the first best offer.
//!
//! Three ways lead to the same order:
//! - `lanes`, for processors with AVX, in two variants, for those with AVX2 and for the older ones: the row is two arrays of 16-bit lanes,
//!   vertices and codes, and a few comparisons and one shuffle renew 8 entries at once;
//! - [`steps`], entry by entry, for the other processors, for a face with the vertex 65,535, and for one of more than 65,528 triangles
//!   (numbers of 32 bits);
//! - [`plain`], the rules to the letter, for a face of more than 262,136 triangles, and to compare the others with.
//!
//! The first two leave their fast step when it meets a hub, a vertex with more than 8 triangles, or one that a triangle has at two corners:
//! [`remove`] and [`rescore`] then treat lists of any length, and are written for faces full of hubs.

#[cfg(target_arch = "x86_64")]
mod lanes;

use crate::cpu;
use std::marker::PhantomData;

/// Places of the row that are kept from one step to the next.
const KEPT: usize = 16;
/// Triangle numbers in a vertex's own block.
const SLOTS: usize = 8;

/// What a place of the row is worth.
const PLACE: [f32; KEPT] = [
    0.779, 0.791, 0.789, 0.981, 0.843, 0.726, 0.847, 0.882, 0.867, 0.799, 0.642, 0.613, 0.600, 0.568, 0.372, 0.234,
];
/// What a count of undrawn triangles is worth, the last one for 8 and more.
const COUNT: [f32; SLOTS + 1] = [0.0, 0.995, 0.713, 0.450, 0.404, 0.059, 0.005, 0.147, 0.006];

/// A vertex's code is its count of undrawn triangles times `ONE`, plus its place in the row: `KEPT` and more is out of it.
const ONE: usize = 32;
/// The count shown by a vertex that has more than `SLOTS` triangles, a "hub": a bit no other count has.
const HUB: usize = 16;
const HUB_BIT: usize = HUB * ONE;
const CODES: usize = HUB_BIT + ONE;
/// A vertex that a triangle has at two corners is a hub too, from the start and for the whole face: it can be twice in the row. With 1 to
/// `SLOTS` triangles, its code is that of its count plus `HUB_BIT`, and they stay in its own block. These codes only have a weight.
const ALL_CODES: usize = HUB_BIT + (SLOTS + 1) * ONE;
/// In the block of a hub with more triangles than that: 1 for such a vertex.
const TWICE: usize = 4;
/// A face whose hubs have more than this, the squares of their counts of triangles added up, keeps the order of the asset. The rules
/// rescore all the triangles of a vertex each time one of them is drawn: this is about 3 ms of it. Of 52,036 faces met on the grid the most
/// crowded one has 1.5 million.
const MOST_SQUARES: u64 = 1 << 24;
/// The code of a vertex without a triangle that never was in the row.
const FRESH: u16 = KEPT as u16;

/// The score of a vertex, rounded to f32 like every sum of the rules.
const fn weigh(code: usize) -> f32 {
    let place = code % ONE;
    let count = match code / ONE {
        0 => return 0.0,
        n if n <= SLOTS => COUNT[n],
        HUB => COUNT[SLOTS],
        n if n > HUB && n <= HUB + SLOTS => COUNT[n - HUB],
        _ => return 0.0,
    };
    if place < KEPT { PLACE[place] + count } else { count }
}
/// The score of a vertex, by its code.
static WEIGHT: [f32; ALL_CODES] = {
    let mut w = [0.0; ALL_CODES];
    let mut i = 0;
    while i < ALL_CODES {
        w[i] = weigh(i);
        i += 1;
    }
    w
};
/// What the triangles of a vertex gain when it moves: `[code * 4 + places moved]`.
static MOVE: [f32; CODES * 4] = {
    let mut d = [0.0; CODES * 4];
    let mut i = 0;
    while i < CODES * 4 {
        let (code, by) = (i / 4, i % 4);
        if code % ONE + by < ONE {
            d[i] = weigh(code + by) - weigh(code);
        }
        i += 1;
    }
    d
};
/// What the other triangles of a drawn corner gain, when it loses one and comes to the place `corner`: `[corner * CODES + code before]`.
/// A hub stays at 8 or more, all worth the same.
static ENTER: [f32; CODES * 3] = {
    let mut d = [0.0; CODES * 3];
    let mut i = 0;
    while i < CODES * 3 {
        let (corner, code) = (i / CODES, i % CODES);
        let n = code / ONE;
        if n > 0 && (n <= SLOTS || n == HUB) {
            let left = if n == HUB { SLOTS } else { n - 1 };
            d[i] = weigh(left * ONE + corner) - weigh(code);
        }
        i += 1;
    }
    d
};

/// The bits of a drawn triangle's score: a NaN, which no running sum is.
const DRAWN: u32 = u32::MAX;

/// The vertex numbers a `u16` can write, and one more, [`NOBODY`]'s.
const VERTICES: usize = 1 << 16;
/// A row entry is `vertex << 33 | code`: its high half is the vertex's offset in a table of `u16`.
/// This one fills the end of the row. Its place, 31, is always among those taken out.
const NOBODY: u64 = (VERTICES as u64) << 33 | 31;
/// Places taken out of every row: the three that left it one step before, and `NOBODY`'s.
const ALWAYS_OUT: u32 = 1 << 31 | 1 << 18 | 1 << 17 | 1 << 16;
/// Room of a row: up to 19 entries (3 corners and 16 kept), then a block of `NOBODY`.
const ROW: usize = 32;
/// Row entries treated together.
const BLOCK: usize = 2;
type Rows = [[u64; ROW]; 2];

/// Room of the flat list of offers: 19 blocks of 8, and the padding.
const CAP: usize = 256;

/// The triangle numbers of a face that a `u16` can write, and of a larger one: 4 triangles per vertex, twice what a closed surface has.
const NARROW: usize = 1 << 16;
const WIDE: usize = 1 << 18;
/// The last numbers of each are no triangle's: they serve for the padding of the offers.
const SPARE: usize = 8;

/// Four spare numbers: not one of them four times, or the padding offers, additions to one score, would wait for each other.
#[inline(always)]
fn pads<I: Id, const N: usize>() -> [I; 4] {
    [
        I::new(N - SPARE),
        I::new(N - SPARE + 1),
        I::new(N - SPARE + 2),
        I::new(N - SPARE + 3),
    ]
}

/// By vertex: its code, and the block of its triangles in the order of the rules. A hub's block says where its list is ([`hub_of`]).
/// The lanes that hold nobody read and write one place before the first vertex: the end of `before`, and the end of `code`.
#[repr(C, align(64))]
struct Lists<I> {
    before: [u16; 32],
    code: [u16; VERTICES + 32],
    home: [[I; SLOTS]; VERTICES + 1],
}

/// The row of `lanes`: vertices plus one, 0 for nobody, their codes, and where [`MOVE`] says what each has just gained.
#[repr(C, align(64))]
struct Row {
    vertex: [u16; 32],
    code: [u16; 32],
    gain: [u16; 32],
}
/// By the mask of the lanes to drop among 8: the shuffle that closes the gaps, with nothing in the lanes left over.
const SQUEEZE: [[u8; 16]; 256] = {
    let mut t = [[0x80; 16]; 256];
    let mut i = 0usize;
    while i < 256 * 8 {
        let (mask, lane) = (i / 8, i % 8);
        if mask >> lane & 1 == 0 {
            let to = 2 * (lane - (mask & ((1 << lane) - 1)).count_ones() as usize);
            t[mask][to] = 2 * lane as u8;
            t[mask][to + 1] = 2 * lane as u8 + 1;
        }
        i += 1;
    }
    t
};
/// By the mask of the lanes that hold a drawn corner: how many places each lane moves back, three less the corners before it.
const BACK: [[u16; 8]; 256] = {
    let mut t = [[0; 8]; 256];
    let mut i = 0usize;
    while i < 256 * 8 {
        t[i / 8][i % 8] = 3u16.wrapping_sub(((i / 8) & ((1 << (i % 8)) - 1)).count_ones() as u16);
        i += 1;
    }
    t
};

/// A table of 256 vectors, aligned like them.
#[repr(C, align(64))]
struct Lanes8<T>([T; 256]);

/// Everything the steps of a face touch, in one allocation whose sizes are known when compiling: a `u16` is always in bounds, one register
/// reaches every table, and the small hot arrays never share their addresses' low 12 bits, which would make loads wait for unrelated
/// stores.
///
/// What holds between two steps, and what the unchecked accesses of [`steps`] rest on:
/// - a code is below `CODES`, its count 0 to `SLOTS` or `HUB`, or it is one of a vertex that a triangle has twice, below `ALL_CODES`; a
///   vertex's place is at most 21;
/// - the row in use holds at most 19 entries, of vertices below `VERTICES` that have undrawn triangles, with the same code as in `code`;
///   their places rise and are at most 18; a block of `NOBODY` follows them;
/// - a list holds undrawn triangles only, each once, or twice for a vertex that a triangle has twice: numbers below `N - SPARE`. That of a
///   vertex with 1 to `SLOTS` triangles is in its block; that of a hub with more is where its block says ([`hub_of`]), in whole blocks of
///   the hubs' memory that no other list has;
/// - the scores of the spare numbers are -1.
///
/// And for the row of `lanes`: the three corners of the last triangle come first, even without a triangle left; the lanes after the last
/// entry hold vertex 0 and a code below `ONE` up to a multiple of 8, and those of a step without a hub up to 11.
#[repr(C, align(4096))]
struct Tables<I, const N: usize> {
    rows: Rows,
    ids: [I; CAP],
    delta: [f32; CAP],
    row: Row,
    _gap: [u8; 128],
    squeeze: Lanes8<[u8; 16]>,
    back: Lanes8<[u16; 8]>,
    enter: [f32; CODES * 3],
    moved: [f32; CODES * 4],
    lists: Lists<I>,
    score: [f32; N],
    tri: [[u16; 4]; N],
}

impl<I: Id, const N: usize> Tables<I, N> {
    /// Never on the stack. The system gives such an allocation page by page, when it is touched.
    #[cold]
    fn new() -> Box<Self> {
        // SAFETY: arrays of integers and floats (`Id` is `u16` or `u32`), for which zeros are a value.
        let mut tb = unsafe { Box::<Self>::new_zeroed().assume_init() };
        tb.enter = ENTER;
        tb.moved = MOVE;
        tb.squeeze.0 = SQUEEZE;
        tb.back.0 = BACK;
        tb.score[N - SPARE..].fill(-1.0);
        tb
    }
}

/// The memory of [`reorder`], kept from one face to the next so that a small face costs only what it touches.
///
/// 2.0 MB of address space once a face of 3 triangles was seen, 5.4 MB more after a face of more than 65,528: only the touched pages count.
/// What hubs need is allocated for the largest seen. [`reorder`] gives back all but the first 2.0 MB after a large face.
#[derive(Default)]
pub struct Scratch {
    narrow: Option<Box<Tables<u16, NARROW>>>,
    wide: Option<Box<Tables<u32, WIDE>>>,
    extra: Extra<u16>,
    wide_extra: Extra<u32>,
    hubs: Vec<u16>,
    wide_hubs: Vec<u32>,
    plain: Plain,
}

impl Scratch {
    /// Gives back what only a very large face, or one full of hubs, needed.
    fn release(&mut self) {
        *self = Self {
            narrow: self.narrow.take(),
            ..Self::default()
        };
    }
}

/// What does not fit in the blocks while the lists are made: the hubs, each with its first 8 triangles; their other triangles, each with
/// the number of its hub; and where the next one goes in the list of each hub.
#[derive(Default)]
struct Extra<I> {
    hubs: Vec<(u16, [I; SLOTS])>,
    triangles: Vec<(u32, I)>,
    ends: Vec<usize>,
}

/// The code that treats a face. All give the same order: the tests and the measures choose, [`reorder`] takes the fastest.
#[cfg_attr(not(test), allow(dead_code))] // all but `Best` are the tests'
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Path {
    Best,
    /// What a processor with AVX2 takes. It needs AVX only.
    Avx2,
    /// What a processor with AVX and without AVX2 takes.
    Avx,
    /// What a processor without AVX takes.
    Baseline,
    /// Without any instruction of a processor by name.
    Portable,
    /// Triangle numbers of 32 bits.
    Wide,
    /// The same, without any instruction of a processor by name.
    WidePortable,
    Plain,
}

#[cfg(test)]
impl Path {
    const ALL: [Path; 8] = [
        Path::Best,
        Path::Avx2,
        Path::Avx,
        Path::Baseline,
        Path::Portable,
        Path::Wide,
        Path::WidePortable,
        Path::Plain,
    ];
}

/// Faces of more corners than this give back the memory they needed; all the others together keep some 3 MB.
const KEPT_CORNERS: usize = 3 * 32 * 1024;

/// Puts the triangles of a face in the order that a 16-entry vertex cache likes, by the rules of this module.
///
/// The triangles keep their corners and the order of these. `indices` is left as it is when it holds fewer than two triangles, when its
/// length is not a multiple of 3, when an index is not below `vertex_count`, and when some vertices have so many triangles that the time,
/// which grows with the square of these, would be out of proportion (see MOST_SQUARES). Returns false on refusal without changing the order.
/// When requested, append the input triangle numbers in emission order.
/// An empty list for two triangles means the input order was kept.
pub fn reorder(indices: &mut [u16], vertex_count: usize, scratch: &mut Scratch, sources: Option<&mut Vec<u32>>) -> bool {
    let accepted = sort(Path::Best, indices, vertex_count, scratch, sources);
    if indices.len() > KEPT_CORNERS {
        scratch.release();
    }
    accepted
}

#[cfg(test)]
fn reorder_by(path: Path, indices: &mut [u16], vertex_count: usize, scratch: &mut Scratch) {
    sort(path, indices, vertex_count, scratch, None);
}

// All rejection paths precede the first output. A caller that also keeps the
// welded order for seam encoding can record exact triangle IDs as we go.
fn sort(path: Path, indices: &mut [u16], vertex_count: usize, scratch: &mut Scratch, sources: Option<&mut Vec<u32>>) -> bool {
    let n = indices.len() / 3;
    if n < 2 || !indices.len().is_multiple_of(3) || u32::try_from(indices.len()).is_err() {
        return false;
    }
    let max = usize::from(indices.iter().fold(0, |m, &i| m.max(i)));
    if max >= vertex_count {
        return false;
    }
    // A two-triangle face starts with triangle zero and needs no permutation.
    if n == 2 {
        return true;
    }
    let Scratch {
        narrow,
        wide,
        extra,
        wide_extra,
        hubs,
        wide_hubs,
        plain: _,
    } = scratch;
    let vertices = max + 1;
    match path {
        Path::Best | Path::Avx2 | Path::Avx | Path::Baseline | Path::Portable if n <= NARROW - SPARE => {
            let tb = narrow.get_or_insert_with(Tables::new);
            #[cfg(target_arch = "x86_64")]
            let mut sources = sources;
            #[cfg(target_arch = "x86_64")]
            if lanes(path, indices, vertices, tb, extra, hubs, sources.as_deref_mut()) {
                return true;
            }
            tuned(path, indices, vertices, tb, extra, hubs, sources)
        }
        Path::Plain => plain(indices, vertices, &mut scratch.plain, sources),
        _ if n <= WIDE - SPARE => tuned(
            path,
            indices,
            vertices,
            wide.get_or_insert_with(Tables::new),
            wide_extra,
            wide_hubs,
            sources,
        ),
        _ => plain(indices, vertices, &mut scratch.plain, sources),
    }
}

/// A triangle's number in a list: `u16` or `u32`.
trait Id: Copy + Eq + Default {
    fn new(i: usize) -> Self;
    fn get(self) -> usize;
}
impl Id for u16 {
    #[inline(always)]
    fn new(i: usize) -> u16 {
        i as u16
    }
    #[inline(always)]
    fn get(self) -> usize {
        usize::from(self)
    }
}
impl Id for u32 {
    #[inline(always)]
    fn new(i: usize) -> u32 {
        i as u32
    }
    #[inline(always)]
    fn get(self) -> usize {
        self as usize
    }
}

/// The block of a hub: the place of its list in the memory of the hubs, and its length. One number, written and read whole: some processors
/// make a read wait when what it wants comes from two writes.
#[inline(always)]
fn hub_of<I: Id>(block: &[I; SLOTS]) -> (usize, usize) {
    // SAFETY: a block is 16 or 32 bytes, for which any bytes are a value.
    let x = unsafe { block.as_ptr().cast::<u64>().read_unaligned() };
    ((x & 0xffff_ffff) as usize, (x >> 32) as usize)
}
#[inline(always)]
fn set_hub<I: Id>(block: &mut [I; SLOTS], start: usize, count: usize) {
    // SAFETY: as above.
    unsafe {
        block
            .as_mut_ptr()
            .cast::<u64>()
            .write_unaligned(start as u64 | (count as u64) << 32)
    }
}

/// Makes the lists, the codes and the first scores of a face.
/// `vertices` is one more than the greatest index. False when the face is past [`MOST_SQUARES`]: it is then not to be ordered.
#[inline(always)]
#[must_use]
fn prepare<I: Id, const N: usize>(
    indices: &[u16],
    vertices: usize,
    tb: &mut Tables<I, N>,
    extra: &mut Extra<I>,
    hubs: &mut Vec<I>,
) -> bool {
    let n = indices.len() / 3;
    let Tables {
        lists: Lists { code, home, .. },
        tri,
        score,
        ..
    } = tb;
    // The codes of other faces are still there: a face of few triangles over many vertices erases only its own. Whole blocks otherwise, a
    // few codes after the last vertex too: a loop of its own for these would cost a small face a misprediction.
    if indices.len() < vertices / 8 {
        indices.iter().for_each(|&v| code[usize::from(v)] = FRESH);
    } else {
        code.as_chunks_mut::<16>().0[..vertices.div_ceil(16)]
            .iter_mut()
            .for_each(|c| *c = [FRESH; 16]);
    }
    extra.hubs.clear();
    extra.triangles.clear();
    let mut repeated = false;
    for (t, (&[a, b, c], out)) in indices.as_chunks::<3>().0.iter().zip(tri.iter_mut()).enumerate() {
        *out = [a, b, c, 0];
        repeated |= (a == b) | (b == c) | (a == c);
        for v in [a, b, c] {
            let i = usize::from(v);
            let s = usize::from(code[i]);
            if s < SLOTS * ONE {
                home[i][s / ONE] = I::new(t);
                code[i] = (s + ONE) as u16;
            } else {
                past(extra, &mut code[i], &mut home[i], v, I::new(t));
            }
        }
    }
    if !extra.hubs.is_empty() && !long_lists(extra, hubs, home) {
        return false;
    }
    if repeated {
        mark_twice(&tri[..n.min(N)], code, home);
    }
    for (&[a, b, c, _], score) in tri[..n.min(N)].iter().zip(score.iter_mut()) {
        // SAFETY: a code is below `ALL_CODES`.
        let w = [a, b, c].map(|v| unsafe { at(&WEIGHT, usize::from(code[usize::from(v)])) });
        *score = (w[0] + w[1]) + w[2];
    }
    true
}

/// Makes hubs of the vertices that a triangle has at two corners.
#[cold]
#[inline(never)]
fn mark_twice<I: Id>(tri: &[[u16; 4]], code: &mut [u16; VERTICES + 32], home: &mut [[I; SLOTS]; VERTICES + 1]) {
    for &[a, b, c, _] in tri {
        for v in [(a, a == b || a == c), (b, b == c)]
            .iter()
            .filter(|v| v.1)
            .map(|v| usize::from(v.0))
        {
            if usize::from(code[v]) & !(ONE - 1) == HUB_BIT {
                home[v][TWICE] = I::new(1);
            } else {
                code[v] |= HUB_BIT as u16;
            }
        }
    }
}

/// Keeps a triangle that does not fit in the block of its vertex. The first time, the block is put aside too and the vertex becomes a hub:
/// its block then says which hub it is, and how many triangles it has.
#[cold]
#[inline(never)]
fn past<I: Id>(extra: &mut Extra<I>, code: &mut u16, block: &mut [I; SLOTS], v: u16, t: I) {
    if usize::from(*code) & HUB_BIT == 0 {
        *code = HUB_BIT as u16 | FRESH;
        extra.hubs.push((v, *block));
        block[TWICE] = I::default();
        set_hub(block, extra.hubs.len() - 1, SLOTS);
    }
    let (hub, count) = hub_of(block);
    extra.triangles.push((hub as u32, t));
    set_hub(block, hub, count + 1);
}

/// Gives each hub its list in a memory of their own, at a multiple of 8, so that two lists never share a block of 8. False past
/// [`MOST_SQUARES`].
#[cold]
#[inline(never)]
fn long_lists<I: Id>(extra: &mut Extra<I>, hubs: &mut Vec<I>, home: &mut [[I; SLOTS]; VERTICES + 1]) -> bool {
    let counts = extra.hubs.iter().map(|&(v, _)| hub_of(&home[usize::from(v)]).1);
    if crowded(counts) {
        return false;
    }
    let mut room = 0;
    extra.ends.clear();
    for &(v, first) in &extra.hubs {
        let block = &mut home[usize::from(v)];
        let count = hub_of(block).1;
        let end = room + count.next_multiple_of(SLOTS);
        if hubs.len() < end {
            hubs.resize(end, I::default());
        }
        hubs[room..room + SLOTS].copy_from_slice(&first);
        set_hub(block, room, count);
        extra.ends.push(room + SLOTS);
        room = end;
    }
    for &(hub, t) in &extra.triangles {
        let end = &mut extra.ends[hub as usize];
        hubs[*end] = t;
        *end += 1;
    }
    true
}

/// Whether hubs of these counts of triangles are past [`MOST_SQUARES`]. There are at most 65,536 of less than 2^32 each.
fn crowded(counts: impl Iterator<Item = usize>) -> bool {
    counts.fold(0u64, |sum, n| sum.saturating_add((n as u64).saturating_mul(n as u64))) > MOST_SQUARES
}

/// What a step leaves behind.
struct Step<I> {
    /// The bits of the best offer, 0 without one, and its triangle.
    record: i32,
    winner: I,
    /// Entries of the new row.
    len: usize,
    /// All the codes of the new row, or-ed: tells whether a hub is in it.
    codes: usize,
}

/// The longest list that goes through the flat list. A longer one is played where it is, but that takes a play of its own.
const SWEEP: usize = 64;

/// The offers of one step of [`rescore`], played whenever the flat list is full.
struct Offers<'a, I, L, const N: usize> {
    ids: &'a mut [I; CAP],
    delta: &'a mut [f32; CAP],
    score: &'a mut [f32; N],
    fill: usize,
    record: i32,
    winner: I,
    lanes: PhantomData<L>,
}
impl<I: Id, L: Lanes<I>, const N: usize> Offers<'_, I, L, N> {
    /// The most offers held between two calls: two blocks and the padding always fit after them.
    const FULL: usize = CAP - 2 * SLOTS - 4;

    /// The first `count` triangles of a list of one block, or of two when `hub`: they gain `d`. Two blocks are written either way, without
    /// a branch.
    ///
    /// # Safety
    /// `list` can be read for one block, or for two when `hub`, and `count` of these numbers are triangles.
    #[inline(always)]
    unsafe fn short(&mut self, list: *const I, hub: bool, count: usize, d: f32) {
        // SAFETY: the caller's promise; at most `FULL` offers are held. One block at a time, as they were written: some processors make a
        // read wait when what it wants comes from two writes.
        unsafe {
            for (k, from) in [(0, 0), (1, usize::from(hub))] {
                put(self.ids, self.fill + k * SLOTS, list.add(from * SLOTS).cast::<[I; SLOTS]>().read());
                put(self.delta, self.fill + k * SLOTS, [d; SLOTS]);
            }
        }
        self.fill += count;
        if self.fill > Self::FULL {
            self.play();
        }
    }
    /// The first `count` triangles of `list`, `SWEEP` at most, which gain `d`.
    ///
    /// # Safety
    /// `list` holds whole blocks, and its first `count` numbers are triangles.
    #[inline(always)]
    unsafe fn middle(&mut self, list: &[I], count: usize, d: f32) {
        if self.fill + SWEEP > Self::FULL {
            self.play();
        }
        for (k, block) in list
            .as_chunks::<SLOTS>()
            .0
            .iter()
            .take(count.min(SWEEP).div_ceil(SLOTS))
            .enumerate()
        {
            // SAFETY: `SWEEP` more numbers fit below `FULL`.
            unsafe {
                put(self.ids, self.fill + k * SLOTS, *block);
                put(self.delta, self.fill + k * SLOTS, [d; SLOTS]);
            }
        }
        self.fill += count.min(SWEEP);
    }
    /// The triangles of a list of any length, which gain `d`: played where they are, but for the last ones.
    ///
    /// # Safety
    /// `list` holds triangles only.
    #[inline(always)]
    unsafe fn long(&mut self, list: &[I], d: f32) {
        self.play();
        let (groups, rest) = list.as_chunks::<4>();
        // SAFETY: the caller's promise.
        let (record, winner) = unsafe { L::sweep(groups, d, self.score, self.record) };
        // an equal value comes later: the first one keeps the record
        if record > self.record {
            (self.record, self.winner) = (record, winner);
        }
        for (k, &u) in rest.iter().enumerate() {
            (self.ids[k], self.delta[k]) = (u, d);
        }
        self.fill = rest.len();
    }
    #[inline(always)]
    fn play(&mut self) {
        // SAFETY: the lists hold numbers of triangles only, and `fill` is at most `FULL + 2 * SLOTS`: the padding fits.
        let (record, at) = unsafe {
            put(self.ids, self.fill, pads::<I, N>());
            put(self.delta, self.fill, [0.0; 4]);
            L::play(self.ids, self.delta, self.fill, self.score, self.record)
        };
        self.fill = 0;
        if record > self.record {
            (self.record, self.winner) = (record, self.ids[at]);
        }
    }
}

/// Takes `t` out of the lists of its corners, once for each corner, equal or not. Gives the codes of the corners, without a place: those of
/// the tables stay as they were. Without a branch on what each corner is: with many hubs it would often be mispredicted.
///
/// # Safety
/// The tables and `hubs` are as `prepare` or the last step left them, and `t` is an undrawn triangle of corners `c`.
#[inline(always)]
unsafe fn remove<I: Id, L: Lanes<I>>(lists: &mut Lists<I>, hubs: &mut [I], c: [usize; 3], t: I) -> [usize; 3] {
    let s = c.map(|v| usize::from(lists.code[v]) & !(ONE - 1));
    let twice = |k: usize| (s[k] > HUB_BIT) | ((s[k] == HUB_BIT) & (lists.home[c[k]][TWICE] != I::default()));
    if twice(0) | twice(1) | twice(2) {
        return remove_twice(lists, hubs, c, t);
    }
    let mut left = [0; 3];
    // a loop, not a `map`: the compiler made a call of each turn
    for k in 0..3 {
        let (v, hub) = (c[k], s[k] == HUB_BIT);
        let (start, many) = hub_of(&lists.home[v]);
        let count = if hub { many } else { s[k] / ONE };
        // a hub left with `SLOTS` triangles is one no more
        let still = hub & (count > SLOTS + 1);
        let home = lists.home.as_mut_ptr();
        // SAFETY: a vertex that is not a hub has its list in its block. A hub's list has more than `SLOTS` numbers, in blocks of its own in
        // `hubs`. `count` is 1 at least, as `t` is in the list. The block after the last vertex is no list: it can be written.
        unsafe {
            let own = home.add(v).cast::<I>();
            let list = if hub { hubs.as_mut_ptr().wrapping_add(start) } else { own };
            // it is there once: the last one takes its place, and nothing after the last one matters
            let last = list.add(count - 1).read();
            let first = L::strike(&mut *list.cast::<[I; SLOTS]>(), t, last);
            L::strike(&mut *list.add(usize::from(hub) * SLOTS).cast::<[I; SLOTS]>(), t, last);
            for i in (2 * SLOTS..count).step_by(SLOTS) {
                L::strike(&mut *list.add(i).cast::<[I; SLOTS]>(), t, last);
            }
            // Written in the block of nobody when it is not for this one: a choice between this and `first` would make the next steps wait
            // for the list to come from the memory, only to know where the lists are.
            set_hub(&mut *home.add(if still { v } else { VERTICES }), start, count - 1);
            if hub & !still {
                home.add(v).write(first);
            }
        }
        left[k] = if still { HUB_BIT } else { (count - 1) * ONE };
    }
    left
}

/// [`remove`] to the letter, when a corner is of the vertices that a triangle has twice.
#[cold]
#[inline(never)]
fn remove_twice<I: Id>(lists: &mut Lists<I>, hubs: &mut [I], c: [usize; 3], t: I) -> [usize; 3] {
    let Lists { code, home, .. } = lists;
    let mut left = [0; 3];
    for k in 0..3 {
        let v = c[k];
        // a corner that comes again has already lost one
        let s = match (0..k).rev().find(|&j| c[j] == v) {
            Some(j) => left[j],
            None => usize::from(code[v]) & !(ONE - 1),
        };
        let ((start, many), twice) = (hub_of(&home[v]), home[v][TWICE]);
        let list = if s == HUB_BIT {
            &mut hubs[start..start + many]
        } else {
            &mut home[v][..s / ONE % HUB]
        };
        // the last one takes the first place of `t`
        let count = list.len();
        if let Some(p) = list.iter().position(|&x| x == t) {
            list[p] = list[count - 1];
        }
        left[k] = if s != HUB_BIT {
            if count > 1 { s - ONE } else { 0 }
        } else if count - 1 > SLOTS {
            set_hub(&mut home[v], start, count - 1);
            HUB_BIT
        } else {
            home[v].copy_from_slice(&hubs[start..start + SLOTS]);
            SLOTS * ONE + if twice == I::default() { 0 } else { HUB_BIT }
        };
    }
    // equal corners have the same count: the last one
    for (k, j) in [(1, 2), (0, 2), (0, 1)] {
        if c[k] == c[j] {
            left[k] = left[j];
        }
    }
    left
}

/// Rescores a whole row by the rules to the letter, for lists of any length and vertices that are twice in the row. `row`: the vertices and
/// their new codes. Gives the bits of the best offer, or 0, its triangle, and the codes, or-ed.
///
/// # Safety
/// The tables and `hubs` are as [`remove`] left them. A code of `row` has the count of its vertex.
#[inline(always)]
unsafe fn rescore<I: Id, L: Lanes<I>, const N: usize>(
    ids: &mut [I; CAP],
    delta: &mut [f32; CAP],
    score: &mut [f32; N],
    lists: &mut Lists<I>,
    hubs: &[I],
    row: impl Iterator<Item = (usize, usize)>,
) -> (i32, I, usize) {
    let mut offers = Offers::<_, L, N> {
        ids,
        delta,
        score,
        fill: 0,
        record: 0,
        winner: I::default(),
        lanes: PhantomData,
    };
    let mut codes = 0;
    for (v, s) in row {
        // An entry that is twice in the row is treated twice: the second time from the code of the first.
        let d = WEIGHT[s] - WEIGHT[usize::from(lists.code[v])];
        lists.code[v] = s as u16;
        codes |= s;
        let hub = s & !(ONE - 1) == HUB_BIT;
        let (start, many) = hub_of(&lists.home[v]);
        let count = if hub { many } else { s / ONE % HUB };
        // SAFETY: a list is in the block of its vertex, or is a hub's, of more than `SLOTS` numbers in whole blocks: two at least.
        unsafe {
            if count > SWEEP {
                offers.long(&hubs[start..start + count], d);
            } else if count > 2 * SLOTS {
                offers.middle(&hubs[start..], count, d);
            } else {
                let list = if hub {
                    hubs.as_ptr().wrapping_add(start)
                } else {
                    lists.home.as_ptr().add(v).cast::<I>()
                };
                offers.short(list, hub, count, d);
            }
        }
    }
    offers.play();
    (offers.record, offers.winner, codes)
}

/// One step with a hub among the corners or in the row: draws `t`. The row in use is `rows[side]`, of `len` entries.
///
/// # Safety
/// What holds between two steps ([`Tables`]), and `t` is an undrawn triangle.
#[inline(never)]
unsafe fn step_hubs<I: Id, L: Lanes<I>, const N: usize>(tb: &mut Tables<I, N>, hubs: &mut [I], side: usize, len: usize, t: I) -> Step<I> {
    let Tables {
        rows: [r0, r1],
        ids,
        delta,
        lists,
        score,
        tri,
        ..
    } = tb;
    let [a, b, c, _] = tri[t.get()].map(usize::from);
    let c = [a, b, c];
    // SAFETY: the caller's promise.
    let left = unsafe { remove::<I, L>(lists, hubs, c, t) };
    let (old, new) = if side == 0 { (r0, r1) } else { (r1, r0) };
    // the new row: the corners first, and the others move back by as many places as there are corners that were not ahead of them
    let (mut kept, mut by) = (0, 3isize);
    for k in 0..3 {
        new[kept] = (c[k] as u64) << 33 | (left[k] + k) as u64;
        kept += usize::from(left[k] > 0);
    }
    for &e in &old[..len] {
        let v = (e >> 33) as usize;
        let corner = (v == c[0]) | (v == c[1]) | (v == c[2]);
        new[kept] = e.wrapping_add_signed(by as i64);
        kept += usize::from(!corner & (e as usize % ONE < KEPT));
        by -= isize::from(corner);
    }
    new[kept..kept + BLOCK].fill(NOBODY);
    let row = new[..kept].iter().map(|&e| ((e >> 33) as usize, usize::from(e as u16)));
    // SAFETY: as above, and each entry has just been given the count of its vertex.
    let (record, winner, codes) = unsafe { rescore::<I, L, N>(ids, delta, score, lists, hubs, row) };
    Step {
        record,
        winner,
        len: kept,
        codes,
    }
}

/// The key of an offer: greater for a greater sum, then for an earlier place. Positive f32 compare like their bits read as integers, and
/// what is not above zero gives a key below that of the record.
#[inline(always)]
fn key(sum: f32, at: usize) -> i64 {
    i64::from(sum.to_bits().cast_signed()) << 32 | (CAP - at) as i64
}
/// The key of a value that only a strictly greater one passes.
#[inline(always)]
fn first_key(record: i32) -> i64 {
    i64::from(record) << 32 | 0xffff_ffff
}
/// The value and the place of a key.
#[inline(always)]
fn read_key(key: i64) -> (i32, usize) {
    ((key >> 32) as i32, CAP.wrapping_sub((key & 0xffff_ffff) as usize) % CAP)
}

/// What [`steps`] asks of the processor.
trait Lanes<I: Id> {
    /// `x`, but the compiler does not see that it is `x`, nor what it is made of: an address made from it is computed as written, and what
    /// is read there waits until `x` is known.
    fn after(x: usize) -> usize;
    /// `-1` when the bit `place % 32` of `mask` is set, else 0.
    fn taken(mask: u32, place: u32) -> isize;
    /// Puts `last` wherever the block has `t`, and returns the block.
    fn strike(block: &mut [I; SLOTS], t: I, last: I) -> [I; SLOTS];
    /// Plays the first `fill` offers: adds each `delta` to the score of its triangle, one after the other. Gives the bits of the greatest
    /// sum and the place of the first offer that reached it, or `record` and any place when no sum is above `record`. The deltas are used
    /// up.
    ///
    /// # Safety
    /// `fill` is at most `CAP - 4`, all these `ids` are below `N`, and so are the four after them, which are padding.
    unsafe fn play<const N: usize>(ids: &[I; CAP], delta: &mut [f32; CAP], fill: usize, score: &mut [f32; N], record: i32) -> (i32, usize);
    /// Plays the offers of a long list, which all gain `d`. Gives the bits of the greatest sum and the first triangle that reached it, or
    /// `record` and any number when no sum is above `record`.
    ///
    /// # Safety
    /// `list` holds numbers below `N`.
    unsafe fn sweep<const N: usize>(list: &[[I; 4]], d: f32, score: &mut [f32; N], record: i32) -> (i32, I);
}

/// The offers from which two passes are faster than one, for [`Portable`], that has no fast way to keep the place of the best one.
const LONG: usize = 24;

/// [`Portable`]'s `play` for a long list: the sums first, in the place of the deltas, then the greatest, which the compiler finds several
/// at a time. The sums of undrawn triangles are never NaN, and those above zero compare like their bits.
///
/// # Safety
/// That of `Lanes::play`.
unsafe fn play_long<I: Id, const N: usize>(
    ids: &[I; CAP],
    delta: &mut [f32; CAP],
    fill: usize,
    score: &mut [f32; N],
    record: i32,
) -> (i32, usize) {
    let sums = &mut delta[..fill];
    for (d, u) in sums.iter_mut().zip(ids) {
        debug_assert!(u.get() < N);
        // SAFETY: the caller's promise.
        let s = unsafe { score.get_unchecked_mut(u.get()) };
        *s += *d;
        *d = *s;
    }
    let bits = |s: &f32| s.to_bits().cast_signed();
    let top = sums.iter().fold(record, |m, s| m.max(bits(s)));
    // only a new record needs its place
    let place = if top > record {
        sums.iter().position(|s| bits(s) == top)
    } else {
        None
    };
    (top, place.unwrap_or(0))
}

/// Plays the offers of a long list, which all gain `d`. Gives the bits of the greatest sum and the first triangle that reached it, or
/// `record` and any triangle when no sum is above `record`.
#[inline(always)]
fn sweep<I: Id>(list: &[I], d: f32, score: &mut [f32], record: i32) -> (i32, I) {
    let mut sums = [0i32; 128];
    let mut best = (record, I::default());
    for list in list.chunks(sums.len()) {
        for (sum, u) in sums.iter_mut().zip(list) {
            let s = &mut score[u.get()];
            *s += d;
            *sum = s.to_bits().cast_signed();
        }
        let sums = &sums[..list.len()];
        let top = sums.iter().fold(best.0, |m, &s| m.max(s));
        if top > best.0 {
            best = (top, sums.iter().zip(list).find(|s| *s.0 == top).map_or(best.1, |s| *s.1));
        }
    }
    best
}

/// Written with nothing but the language, for the processors that are not x86-64.
struct Portable;
impl<I: Id> Lanes<I> for Portable {
    #[inline(always)]
    fn after(x: usize) -> usize {
        x
    }
    #[inline(always)]
    fn taken(mask: u32, place: u32) -> isize {
        -(((mask >> (place % 32)) & 1) as isize)
    }
    #[inline(always)]
    fn strike(block: &mut [I; SLOTS], t: I, last: I) -> [I; SLOTS] {
        block.iter_mut().for_each(|x| *x = if *x == t { last } else { *x });
        *block
    }
    #[inline(always)]
    unsafe fn play<const N: usize>(ids: &[I; CAP], delta: &mut [f32; CAP], fill: usize, score: &mut [f32; N], record: i32) -> (i32, usize) {
        if fill > LONG {
            // SAFETY: the caller's promise.
            return unsafe { play_long(ids, delta, fill, score, record) };
        }
        // two bests, so that a comparison does not wait for the one just before
        let mut best = [first_key(record), 0];
        for (i, (u, d)) in ids
            .as_chunks::<2>()
            .0
            .iter()
            .zip(delta.as_chunks::<2>().0)
            .take(fill.div_ceil(2))
            .enumerate()
        {
            for k in 0..2 {
                debug_assert!(u[k].get() < N);
                // SAFETY: the caller's promise.
                let s = unsafe { score.get_unchecked_mut(u[k].get()) };
                *s += d[k];
                best[k] = best[k].max(key(*s, i * 2 + k));
            }
        }
        read_key(best[0].max(best[1]))
    }
    #[inline(always)]
    unsafe fn sweep<const N: usize>(list: &[[I; 4]], d: f32, score: &mut [f32; N], record: i32) -> (i32, I) {
        sweep(list.as_flattened(), d, score, record)
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{CAP, Id, Lanes, SLOTS, first_key, read_key};
    use crate::hidden::index;
    use std::arch::x86_64::*;

    /// SSE2, which every x86-64 has. Compiled a second time with AVX2, the same code gets shorter instructions.
    pub struct Sse2;

    /// [`Lanes::play`].
    ///
    /// # Safety
    /// That of `Lanes::play`.
    #[inline(always)]
    unsafe fn play<I: Id, const N: usize>(
        ids: &[I; CAP],
        delta: &mut [f32; CAP],
        fill: usize,
        score: &mut [f32; N],
        record: i32,
    ) -> (i32, usize) {
        debug_assert!(fill <= CAP - 4);
        // The keys of `super::key`, read as f64: these too compare like their bits, and are never NaN since a sum never is.
        // SAFETY: SSE2 only; `i + 3` is below `fill + 4`, hence below `CAP`, and the ids are below `N`.
        unsafe {
            let mut low = _mm_castsi128_pd(_mm_set_epi64x(0, first_key(record)));
            let mut high = _mm_setzero_pd();
            let mut tags = _mm_set_epi32(CAP as i32 - 3, CAP as i32 - 2, CAP as i32 - 1, CAP as i32);
            // 0, but known with `fill`. The first loads would otherwise be tried before the stores of the last blocks have an address, read
            // what was there before, and be done again with all that follows them. Measured: 2 to 6 ns less per triangle.
            let mut i = index(fill) - fill;
            while i < fill {
                let mut one = |k: usize| {
                    let u = ids.get_unchecked(i + k).get();
                    debug_assert!(u < N);
                    let s = score.get_unchecked_mut(u);
                    let sum = _mm_add_ss(_mm_load_ss(delta.as_ptr().add(i + k)), _mm_load_ss(s));
                    _mm_store_ss(s, sum);
                    sum
                };
                let (a, b, c, d) = (one(0), one(1), one(2), one(3));
                let sums = _mm_movelh_ps(_mm_unpacklo_ps(a, b), _mm_unpacklo_ps(c, d));
                let tag = _mm_castsi128_ps(tags);
                low = _mm_max_pd(low, _mm_castps_pd(_mm_unpacklo_ps(tag, sums)));
                high = _mm_max_pd(high, _mm_castps_pd(_mm_unpackhi_ps(tag, sums)));
                tags = _mm_sub_epi32(tags, _mm_set1_epi32(4));
                i += 4;
            }
            let best = _mm_max_pd(low, high);
            let best = _mm_max_sd(best, _mm_unpackhi_pd(best, best));
            read_key(_mm_cvtsi128_si64(_mm_castpd_si128(best)))
        }
    }

    /// # Safety
    /// That of `Lanes::sweep`.
    #[inline(always)]
    unsafe fn sweep<I: Id, const N: usize>(list: &[[I; 4]], d: f32, score: &mut [f32; N], record: i32) -> (i32, I) {
        // SAFETY: SSE2 only; groups of four inside the list, of numbers below `N`.
        unsafe {
            const TOP: i32 = 1 << 30;
            let d = _mm_set_ss(d);
            let mut low = _mm_castsi128_pd(_mm_set_epi64x(0, first_key(record)));
            let mut high = _mm_setzero_pd();
            let mut tags = _mm_set_epi32(TOP - 3, TOP - 2, TOP - 1, TOP);
            let score = score.as_mut_ptr();
            for u in list {
                let one = |k: usize| {
                    let s = score.add(u[k].get());
                    let sum = _mm_add_ss(_mm_load_ss(s), d);
                    _mm_store_ss(s, sum);
                    sum
                };
                let (a, b, c, d) = (one(0), one(1), one(2), one(3));
                let sums = _mm_movelh_ps(_mm_unpacklo_ps(a, b), _mm_unpacklo_ps(c, d));
                let tag = _mm_castsi128_ps(tags);
                low = _mm_max_pd(low, _mm_castps_pd(_mm_unpacklo_ps(tag, sums)));
                high = _mm_max_pd(high, _mm_castps_pd(_mm_unpackhi_ps(tag, sums)));
                tags = _mm_sub_epi32(tags, _mm_set1_epi32(4));
            }
            let best = _mm_max_pd(low, high);
            let best = _mm_max_sd(best, _mm_unpackhi_pd(best, best));
            let key = _mm_cvtsi128_si64(_mm_castpd_si128(best));
            let place = (TOP as usize).wrapping_sub((key & 0xffff_ffff) as usize);
            ((key >> 32) as i32, list.as_flattened().get(place).copied().unwrap_or_default())
        }
    }

    #[inline(always)]
    fn taken(mask: u32, place: u32) -> isize {
        (mask.wrapping_shl(!place).cast_signed() >> 31) as isize
    }

    impl Lanes<u16> for Sse2 {
        #[inline(always)]
        fn after(x: usize) -> usize {
            index(x)
        }
        #[inline(always)]
        fn taken(mask: u32, place: u32) -> isize {
            taken(mask, place)
        }
        #[inline(always)]
        fn strike(block: &mut [u16; SLOTS], t: u16, last: u16) -> [u16; SLOTS] {
            // SAFETY: SSE2 only; `block` is 16 bytes, read and written without asking for an alignment.
            unsafe {
                let b = _mm_loadu_si128(block.as_ptr().cast());
                let hit = _mm_cmpeq_epi16(b, _mm_set1_epi16(t.cast_signed()));
                let b = _mm_or_si128(_mm_and_si128(_mm_set1_epi16(last.cast_signed()), hit), _mm_andnot_si128(hit, b));
                _mm_storeu_si128(block.as_mut_ptr().cast(), b);
                std::mem::transmute::<__m128i, [u16; SLOTS]>(b)
            }
        }
        #[inline(always)]
        unsafe fn play<const N: usize>(
            ids: &[u16; CAP],
            delta: &mut [f32; CAP],
            fill: usize,
            score: &mut [f32; N],
            record: i32,
        ) -> (i32, usize) {
            // SAFETY: the caller's promise.
            unsafe { play(ids, delta, fill, score, record) }
        }
        #[inline(always)]
        unsafe fn sweep<const N: usize>(list: &[[u16; 4]], d: f32, score: &mut [f32; N], record: i32) -> (i32, u16) {
            // SAFETY: the caller's promise.
            unsafe { sweep(list, d, score, record) }
        }
    }
    impl Lanes<u32> for Sse2 {
        #[inline(always)]
        fn after(x: usize) -> usize {
            index(x)
        }
        #[inline(always)]
        fn taken(mask: u32, place: u32) -> isize {
            taken(mask, place)
        }
        #[inline(always)]
        fn strike(block: &mut [u32; SLOTS], t: u32, last: u32) -> [u32; SLOTS] {
            // SAFETY: SSE2 only; `block` is twice 16 bytes, read and written without asking for an alignment.
            unsafe {
                let (t, last) = (_mm_set1_epi32(t.cast_signed()), _mm_set1_epi32(last.cast_signed()));
                let halves = block.as_mut_ptr().cast::<__m128i>();
                let half = |k: usize| {
                    let at = halves.add(k);
                    let b = _mm_loadu_si128(at);
                    let hit = _mm_cmpeq_epi32(b, t);
                    let b = _mm_or_si128(_mm_and_si128(last, hit), _mm_andnot_si128(hit, b));
                    _mm_storeu_si128(at, b);
                    b
                };
                std::mem::transmute::<[__m128i; 2], [u32; SLOTS]>([half(0), half(1)])
            }
        }
        #[inline(always)]
        unsafe fn play<const N: usize>(
            ids: &[u32; CAP],
            delta: &mut [f32; CAP],
            fill: usize,
            score: &mut [f32; N],
            record: i32,
        ) -> (i32, usize) {
            // SAFETY: the caller's promise.
            unsafe { play(ids, delta, fill, score, record) }
        }
        #[inline(always)]
        unsafe fn sweep<const N: usize>(list: &[[u32; 4]], d: f32, score: &mut [f32; N], record: i32) -> (i32, u32) {
            // SAFETY: the caller's promise.
            unsafe { sweep(list, d, score, record) }
        }
    }
}

/// Orders a face of 3 to `NARROW - SPARE` triangles through [`lanes`]. `false`: the path, the processor or the greatest vertex number do
/// not allow it, and `indices` was not changed.
#[cfg(target_arch = "x86_64")]
fn lanes(
    path: Path,
    indices: &mut [u16],
    vertices: usize,
    tb: &mut lanes::Narrow,
    extra: &mut Extra<u16>,
    hubs: &mut Vec<u16>,
    sources: Option<&mut Vec<u32>>,
) -> bool {
    let has = cpu::path();
    if vertices >= VERTICES || has < cpu::Path::Avx || !matches!(path, Path::Best | Path::Avx2 | Path::Avx) {
        return false;
    }
    let deep = path == Path::Avx2 || path == Path::Best && has == cpu::Path::Avx2;
    // SAFETY: a processor of that path has AVX, SSSE3, SSE4.1 and POPCNT.
    unsafe {
        if deep {
            lanes::order::<true>(indices, vertices, tb, extra, hubs, sources)
        } else {
            lanes::order::<false>(indices, vertices, tb, extra, hubs, sources)
        }
    }
}

/// Orders a face of 3 to `N - SPARE` triangles.
#[inline(never)]
fn tuned<I: Id, const N: usize>(
    path: Path,
    indices: &mut [u16],
    vertices: usize,
    tb: &mut Tables<I, N>,
    extra: &mut Extra<I>,
    hubs: &mut Vec<I>,
    sources: Option<&mut Vec<u32>>,
) -> bool
where
    Portable: Lanes<I>,
    Processor: Lanes<I>,
{
    if !prepare(indices, vertices, tb, extra, hubs) {
        return false;
    }
    if matches!(path, Path::Portable | Path::WidePortable) || cpu::path() == cpu::Path::Portable {
        steps::<_, Portable, N>(indices, tb, hubs, sources);
        return true;
    }
    #[cfg(target_arch = "x86_64")]
    if path != Path::Baseline && cpu::path() == cpu::Path::Avx2 {
        // SAFETY: a processor of that path has AVX2, BMI1 and BMI2.
        unsafe { steps_avx2(indices, tb, hubs, sources) };
        return true;
    }
    steps::<_, Processor, N>(indices, tb, hubs, sources);
    true
}
#[cfg(not(target_arch = "x86_64"))]
use Portable as Processor;
#[cfg(target_arch = "x86_64")]
use x86::Sse2 as Processor;

/// [`steps`] compiled for AVX2 and BMI: 8 deltas in one store, shifts and masks in one instruction.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1,bmi2")]
#[inline(never)]
fn steps_avx2<I: Id, const N: usize>(indices: &mut [u16], tb: &mut Tables<I, N>, hubs: &mut [I], sources: Option<&mut Vec<u32>>)
where
    Processor: Lanes<I>,
{
    steps::<_, Processor, N>(indices, tb, hubs, sources);
}

/// `table[i]`, checked only with the debug assertions.
///
/// # Safety
/// `i` is below the length.
#[inline(always)]
unsafe fn at<T: Copy>(table: &[T], i: usize) -> T {
    debug_assert!(i < table.len());
    // SAFETY: the caller's promise.
    unsafe { *table.get_unchecked(i) }
}
/// Writes `v` at `i` and after, checked only with the debug assertions.
///
/// # Safety
/// `i + N` is at most the length.
#[inline(always)]
unsafe fn put<T: Copy, const N: usize>(table: &mut [T], i: usize, v: [T; N]) {
    debug_assert!(i + N <= table.len());
    // SAFETY: the caller's promise.
    unsafe { table.as_mut_ptr().add(i).cast::<[T; N]>().write_unaligned(v) }
}

/// Draws the whole face, after [`prepare`].
#[inline(always)]
fn steps<I: Id, L: Lanes<I>, const N: usize>(
    indices: &mut [u16],
    tb: &mut Tables<I, N>,
    hubs: &mut [I],
    mut sources: Option<&mut Vec<u32>>,
) {
    let n = indices.len() / 3;
    let (mut len, mut side) = (0, 0);
    let mut cursor = 0;
    // always the number of an undrawn triangle, from the lists or found by the cursor
    let mut t = I::new(0);
    // the codes of the row, or-ed: only a step with a hub brings one in
    let mut codes = 0;
    for k in 0..n - 1 {
        if let Some(ids) = &mut sources {
            ids.push(t.get() as u32);
        }
        let c = tb.tri[t.get()];
        // SAFETY: four numbers at `3 * k`, at most `3 * n - 6`: in bounds. The next triangle covers the fourth.
        unsafe { put(indices, 3 * k, c) };
        tb.score[t.get()] = f32::from_bits(DRAWN);
        let v = [usize::from(c[0]), usize::from(c[1]), usize::from(c[2])];
        let s = v.map(|v| usize::from(tb.lists.code[v]));
        let record;
        if (s[0] | s[1] | s[2] | codes) & HUB_BIT != 0 {
            // SAFETY: this is between two steps, and `t` is undrawn.
            let s = unsafe { step_hubs::<I, L, N>(tb, hubs, side, len, t) };
            (record, t, len, codes) = (s.record, s.winner, s.len, s.codes);
        } else {
            // SAFETY: what holds between two steps (`Tables`) gives the bounds. No hub, so a count is at most `SLOTS`, and a corner's is at
            // least 1 since `t` is in its list. The new row has 3 corners and at most 16 entries: those of the places 0 to 15, as 16 to 18
            // are always taken out. So `kept` is at most 19, plus the block of `NOBODY`, and `fill` at most `19 * SLOTS`, plus one block:
            // `ROW` and `CAP` have that room. `by` starts at 3 and falls by one at each entry taken out, a corner or one of the places 16
            // to 18, which are the last: it is at least 0 at the first of these and falls at most as fast as their places rise, so
            // `code * 4 + by` stays within `moved` and a place that is written is 0 to 21. `NOBODY` has a code, a home and a block too.
            unsafe {
                let mut fill = 0;
                let mut kept = 0;
                let gone = ALWAYS_OUT | 1 << (s[0] % ONE) | 1 << (s[1] % ONE) | 1 << (s[2] % ONE);
                let rows = tb.rows.as_mut_ptr();
                let old = rows.add(side).cast::<u64>().cast_const();
                let new = rows.add(side ^ 1).cast::<u64>();
                // The corners lose `t` and take the places 0, 1 and 2.
                let mut corner = |k: usize| {
                    let count = s[k] / ONE;
                    let d = at(&tb.enter, k * CODES + s[k]);
                    let block = &mut tb.lists.home[v[k]];
                    let last = at(block, count - 1);
                    put(&mut tb.ids, fill, L::strike(block, t, last));
                    put(&mut tb.delta, fill, [d; SLOTS]);
                    fill += count - 1;
                    let code = (count - 1) * ONE + k;
                    new.add(kept).write((v[k] as u64) << 33 | code as u64);
                    kept += usize::from(count > 1);
                    code as u16
                };
                let fresh = [corner(0), corner(1), corner(2)];
                // The others move back by as many places as there are corners that were not ahead of them.
                let mut by = 3isize;
                let mut i = 0;
                while i < len {
                    for k in 0..BLOCK {
                        let e = old.add(i + k).read();
                        // twice the vertex, read alone: its offset in `code`
                        let v2 = old.add(i + k).cast::<u32>().add(usize::from(cfg!(target_endian = "little"))).read() as usize;
                        let s = usize::from(e as u16);
                        let out = L::taken(gone, e as u32);
                        let d = at(&tb.moved, L::after((s * 4).wrapping_add_signed(by)));
                        put(&mut tb.ids, fill, at(&tb.lists.home, v2 / 2));
                        put(&mut tb.delta, fill, [d; SLOTS]);
                        fill += (s / ONE) & !out as usize;
                        let e = e.wrapping_add_signed(by as i64);
                        tb.lists.code.as_mut_ptr().byte_add(v2).write(e as u16);
                        new.add(kept).write(e);
                        kept = kept.wrapping_add_signed(1 + out);
                        by += out;
                    }
                    i += BLOCK;
                }
                // The corners that were in the row have just been written like the others: theirs come last.
                for k in 0..3 {
                    tb.lists.code[v[k]] = fresh[k];
                }
                new.add(kept).cast::<[u64; BLOCK]>().write_unaligned([NOBODY; BLOCK]);
                len = kept;
                put(&mut tb.ids, fill, pads::<I, N>());
                put(&mut tb.delta, fill, [0.0; 4]);
                let (value, place) = L::play(&tb.ids, &mut tb.delta, fill, &mut tb.score, 0);
                (record, t) = (value, tb.ids[place % CAP]);
            }
        }
        side ^= 1;
        if record == 0 {
            // Nothing is linked to what was drawn: the first triangle left, which exists since `k` stops before the last one.
            while tb.score[cursor].to_bits() == DRAWN {
                cursor += 1;
            }
            t = I::new(cursor);
        }
    }
    if let Some(ids) = sources {
        ids.push(t.get() as u32);
    }
    let c = tb.tri[t.get()];
    indices[3 * n - 3..].copy_from_slice(&c[..3]);
}

/// The memory of [`plain`].
#[derive(Default)]
struct Plain {
    vertex: Vec<Vertex>,
    list: Vec<u32>,
    score: Vec<f32>,
    tri: Vec<[u16; 3]>,
}
/// Where the list of a vertex starts, how many triangles it has, and what the vertex is worth now. Together: they are read together.
#[derive(Clone, Copy, Default)]
struct Vertex {
    first: u32,
    count: u32,
    weight: f32,
}

/// The rules to the letter and nothing else: for the faces of more triangles than the tables hold, and to compare the other ways with.
#[cold]
#[inline(never)]
fn plain(indices: &mut [u16], vertices: usize, p: &mut Plain, mut sources: Option<&mut Vec<u32>>) -> bool {
    let weight = |place: usize, n: u32| WEIGHT[(n as usize).min(SLOTS) * ONE + place];
    let (out, _) = indices.as_chunks_mut::<3>();
    p.tri.clear();
    p.tri.extend_from_slice(out);
    p.vertex.clear();
    p.vertex.resize(vertices, Vertex::default());
    p.tri.as_flattened().iter().for_each(|&v| p.vertex[usize::from(v)].count += 1);
    if crowded(p.vertex.iter().map(|v| v.count as usize).filter(|&n| n > SLOTS)) {
        return false;
    }
    let mut room = 0;
    for v in &mut p.vertex {
        (v.first, v.weight) = (room, weight(KEPT, v.count));
        room += v.count;
        // counted again while the lists are filled
        v.count = 0;
    }
    p.list.clear();
    p.list.resize(room as usize, 0);
    p.score.clear();
    for (t, c) in p.tri.iter().enumerate() {
        let w = c.map(|v| {
            let v = &mut p.vertex[usize::from(v)];
            p.list[(v.first + v.count) as usize] = t as u32;
            v.count += 1;
            v.weight
        });
        p.score.push((w[0] + w[1]) + w[2]);
    }
    let mut row = [0u16; KEPT + 4];
    let mut winners = [0u32; CAP];
    let (mut len, mut cursor, mut t) = (0, 0, 0);
    for out in out {
        if let Some(ids) = &mut sources {
            ids.push(t as u32);
        }
        let c = p.tri[t];
        *out = c;
        p.score[t] = f32::from_bits(DRAWN);
        for v in c.map(usize::from) {
            let at = &mut p.vertex[v];
            let list = &mut p.list[at.first as usize..][..at.count as usize];
            if let Some(i) = list.iter().position(|&u| u == t as u32) {
                list[i] = list[list.len() - 1];
                at.count -= 1;
            }
        }
        let mut new = [0; KEPT + 4];
        new[..3].copy_from_slice(&c);
        let mut k = 3;
        for &v in &row[..len] {
            new[k] = v;
            k += usize::from((v != c[0]) & (v != c[1]) & (v != c[2]));
        }
        row = new;
        len = k.min(KEPT);
        // The key of the best offer, and the triangles the keys speak of: every one of a short list, the best one of a long list.
        let (mut best, mut played) = (0, 0);
        for (place, &v) in row[..k].iter().enumerate() {
            let v = usize::from(v);
            let at = &mut p.vertex[v];
            let n = at.count;
            let w = WEIGHT[(n as usize).min(SLOTS) * ONE + place];
            let d = w - at.weight;
            at.weight = w;
            let list = &p.list[at.first as usize..][..n as usize];
            if list.len() <= CAP / (KEPT + 3) {
                for &u in list {
                    let s = &mut p.score[u as usize];
                    *s += d;
                    best = best.max(key(*s, played));
                    winners[played % CAP] = u;
                    played += 1;
                }
            } else {
                let record = (best >> 32) as i32;
                let (top, u) = sweep(list, d, &mut p.score, record);
                if top > record {
                    best = key(f32::from_bits(top.cast_unsigned()), played);
                    winners[played % CAP] = u;
                }
                played += 1;
            }
        }
        let (record, at) = read_key(best);
        t = if record > 0 {
            winners[at % CAP] as usize
        } else {
            // stops at the last number after the last triangle, where `t` no longer matters
            while cursor + 1 < p.tri.len() && p.score[cursor].to_bits() == DRAWN {
                cursor += 1;
            }
            cursor
        };
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `W(p, n)` in bits, places 0 to 15, counts 1 to 8, as the reference's tables give it.
    const WEIGHTS: [[u32; 8]; KEPT] = [
        [
            0x3FE3126E, 0x3FBEF9DB, 0x3F9D4FDF, 0x3F976C8B, 0x3F56872B, 0x3F48B439, 0x3F6D0E56, 0x3F48F5C2,
        ],
        [
            0x3FE49BA6, 0x3FC08312, 0x3F9ED916, 0x3F98F5C3, 0x3F59999A, 0x3F4BC6A8, 0x3F7020C5, 0x3F4C0831,
        ],
        [
            0x3FE45A1C, 0x3FC04189, 0x3F9E978D, 0x3F98B439, 0x3F591687, 0x3F4B4395, 0x3F6F9DB2, 0x3F4B851E,
        ],
        [
            0x3FFCED92, 0x3FD8D4FE, 0x3FB72B02, 0x3FB147AE, 0x3F851EB8, 0x3F7C6A7F, 0x3F90624E, 0x3F7CAC08,
        ],
        [
            0x3FEB4396, 0x3FC72B02, 0x3FA58106, 0x3F9F9DB2, 0x3F66E979, 0x3F591687, 0x3F7D70A4, 0x3F595810,
        ],
        [
            0x3FDC49BA, 0x3FB83127, 0x3F96872B, 0x3F90A3D7, 0x3F48F5C3, 0x3F3B22D1, 0x3F5F7CEE, 0x3F3B645A,
        ],
        [
            0x3FEBC6A8, 0x3FC7AE14, 0x3FA60418, 0x3FA020C5, 0x3F67EF9E, 0x3F5A1CAC, 0x3F7E76C9, 0x3F5A5E35,
        ],
        [
            0x3FF0418A, 0x3FCC28F6, 0x3FAA7EFA, 0x3FA49BA6, 0x3F70E561, 0x3F63126F, 0x3F83B646, 0x3F6353F8,
        ],
        [
            0x3FEE5604, 0x3FCA3D70, 0x3FA89374, 0x3FA2B021, 0x3F6D0E56, 0x3F5F3B64, 0x3F81CAC0, 0x3F5F7CED,
        ],
        [
            0x3FE5A1CB, 0x3FC18938, 0x3F9FDF3C, 0x3F99FBE8, 0x3F5BA5E4, 0x3F4DD2F2, 0x3F722D0F, 0x3F4E147B,
        ],
        [
            0x3FD18938, 0x3FAD70A4, 0x3F8BC6A8, 0x3F85E354, 0x3F3374BD, 0x3F25A1CB, 0x3F49FBE8, 0x3F25E354,
        ],
        [
            0x3FCDD2F2, 0x3FA9BA5E, 0x3F881062, 0x3F822D0E, 0x3F2C0831, 0x3F1E353F, 0x3F428F5C, 0x3F1E76C8,
        ],
        [
            0x3FCC28F6, 0x3FA81062, 0x3F866666, 0x3F808313, 0x3F28B43A, 0x3F1AE148, 0x3F3F3B65, 0x3F1B22D1,
        ],
        [
            0x3FC81062, 0x3FA3F7CF, 0x3F824DD3, 0x3F78D4FE, 0x3F208313, 0x3F12B021, 0x3F370A3E, 0x3F12F1AA,
        ],
        [
            0x3FAEF9DB, 0x3F8AE148, 0x3F526E98, 0x3F46A7F0, 0x3EDCAC08, 0x3EC10625, 0x3F04DD2F, 0x3EC18938,
        ],
        [
            0x3F9D4FDF, 0x3F726E98, 0x3F2F1AA0, 0x3F2353F8, 0x3E960418, 0x3E74BC6A, 0x3EC3126E, 0x3E75C28F,
        ],
    ];

    #[test]
    fn weights_have_the_reference_s_bits() {
        for (place, row) in WEIGHTS.iter().enumerate() {
            for (i, &bits) in row.iter().enumerate() {
                assert_eq!(WEIGHT[(i + 1) * ONE + place].to_bits(), bits, "place {place}, count {}", i + 1);
            }
            assert_eq!(WEIGHT[HUB_BIT + place].to_bits(), row[7]);
        }
    }

    /// `lanes` starts its record just above zero: right as long as no sum falls between the two. A sum of such numbers, rounded or not, is
    /// again a whole number of 2^-31.
    #[test]
    fn scores_are_whole_numbers_of_a_small_step() {
        for x in WEIGHT.iter().chain(&MOVE).chain(&ENTER) {
            assert_eq!((f64::from(*x) * 2f64.powi(31)).fract(), 0.0, "{x}");
        }
    }

    /// Vertices, triangles, and their order: small cases, one for each rule of the module's head that is easy to get wrong.
    const CASES: [(usize, &str, &str); 12] = [
        (8, "0,1,2 4,5,6 0,2,3 4,6,7", "0 2 1 3"),
        (5, "4,0,1 3,1,2 1,3,2", "0 2 1"),
        (7, "3,5,4 3,5,2 2,5,3 0,6,5", "0 1 2 3"),
        (4, "3,0,2 3,1,2 1,2,3 1,2,0", "0 3 1 2"),
        (4, "1,3,0 0,3,2 2,3,0", "0 2 1"),
        (4, "2,3,1 0,1,3 0,2,3 0,3,2", "0 1 2 3"),
        (7, "2,4,5 5,6,1 4,6,3", "0 2 1"),
        (5, "3,0,0 1,0,3 3,0,4", "0 2 1"),
        (7, "1,1,2 0,2,4 3,1,0", "0 2 1"),
        (7, "6,1,4 6,3,6 0,2,6", "0 1 2"),
        (
            20,
            "8,17,10 15,11,8 16,19,15 14,0,7 3,11,6 9,16,7 11,0,4 13,0,15 18,14,12 6,17,15 9,18,1 10,15,0 10,13,3 9,2,3",
            "0 12 13 10 8 5 3 11 7 2 9 4 6 1",
        ),
        (
            25,
            "14,3,2 3,11,0 5,0,1 16,3,0 17,10,2 9,4,11 10,4,12 9,11,4 19,7,20 8,22,12 6,23,19 8,10,4 7,23,5 20,6,18 9,24,8 1,15,17 22,3,21 13,4,9",
            "0 16 4 15 3 2 1 12 10 8 13 9 6 11 14 5 7 17",
        ),
    ];

    #[test]
    fn small_cases() {
        let mut scratch = Scratch::default();
        for (vertices, triangles, order) in CASES {
            let input: Vec<[u16; 3]> = triangles
                .split(' ')
                .map(|t| t.split(',').map(|v| v.parse().unwrap()).collect::<Vec<_>>().try_into().unwrap())
                .collect();
            let want: Vec<u16> = order.split(' ').flat_map(|t| input[t.parse::<usize>().unwrap()]).collect();
            for path in Path::ALL {
                let mut got = input.as_flattened().to_vec();
                reorder_by(path, &mut got, vertices, &mut scratch);
                assert_eq!(got, want, "{triangles} through {path:?}");
            }
        }
    }

    #[test]
    fn refused_inputs_are_left_alone() {
        let mut scratch = Scratch::default();
        // the third of `CASES` changes the order of this list when it is accepted
        let good = [4, 0, 1, 3, 1, 2, 1, 3, 2];
        for path in Path::ALL {
            let run = |list: &[u16], vertices: usize, scratch: &mut Scratch| {
                let mut got = list.to_vec();
                reorder_by(path, &mut got, vertices, scratch);
                got != list
            };
            assert!(run(&good, 5, &mut scratch));
            assert!(run(&good, usize::MAX, &mut scratch));
            assert!(!run(&good, 4, &mut scratch), "an index out of range");
            assert!(!run(&good, 0, &mut scratch));
            for len in [0, 1, 2, 3, 4, 5, 7, 8] {
                assert!(!run(&good[..len], 5, &mut scratch), "{len} indices");
            }
        }
    }

    /// Lists of all sizes and valences, one memory for all: every path gives what the rules to the letter give.
    #[test]
    fn paths_agree() {
        let mut seed = 1u64;
        let mut below = |n: usize| {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
            ((seed >> 33) % n as u64) as usize
        };
        let mut scratch = Scratch::default();
        for round in 0..1500 {
            let (triangles, near) = (3 + below([8, 60, 900][round % 3]), 3 + below(30));
            let vertices = if round % 5 == 0 { 65_536 } else { near + below(triangles + 1) };
            let mut list = vec![];
            for _ in 0..triangles {
                let base = below(vertices - near + 1);
                let c = [0; 3].map(|_| (base + below(near)) as u16);
                // one list in four keeps its repeated corners, one in four has a vertex of high valence
                match round % 4 {
                    0 => list.extend(c),
                    1 if c[1] != c[2] && c[1] != 0 && c[2] != 0 => list.extend([0, c[1], c[2]]),
                    _ if c[0] != c[1] && c[1] != c[2] && c[0] != c[2] => list.extend(c),
                    _ => {}
                }
            }
            let mut want = list.clone();
            reorder_by(Path::Plain, &mut want, vertices, &mut scratch);
            for path in Path::ALL {
                let mut got = list.clone();
                reorder_by(path, &mut got, vertices, &mut scratch);
                assert!(got == want, "round {round} through {path:?}");
            }
        }
    }

    /// A vertex with thousands of triangles: ordered up to the limit, by every path, and left alone past it, whatever the size of the face.
    #[test]
    fn crowded_faces_keep_their_order() {
        let mut scratch = Scratch::default();
        let limit = MOST_SQUARES.isqrt() as usize;
        for (triangles, ordered) in [
            (limit, true),
            (limit + 1, false),
            (60_000, false),
            (200_000, false),
            (1_000_000, false),
        ] {
            // a fan, its triangles shuffled
            let step = (triangles / 2..)
                .find(|&s| (2..200).all(|k| s % k != 0 || triangles % k != 0))
                .expect("a step");
            let list: Vec<u16> = (0..triangles)
                .map(|t| t * step % triangles % 60_000)
                .flat_map(|t| [0, t as u16 + 1, t as u16 + 2])
                .collect();
            for path in Path::ALL {
                let mut got = list.clone();
                reorder_by(path, &mut got, VERTICES, &mut scratch);
                assert_eq!(got != list, ordered, "{triangles} triangles through {path:?}");
            }
        }
        scratch.release();
        assert!(scratch.wide.is_none() && scratch.hubs.capacity() == 0 && scratch.plain.list.capacity() == 0);
    }

    /// Around the greatest numbers of triangles of the two sizes, with the greatest vertex number.
    #[test]
    fn widest_faces() {
        let mut scratch = Scratch::default();
        for triangles in [
            NARROW - SPARE - 1,
            NARROW - SPARE,
            NARROW - SPARE + 1,
            WIDE - SPARE,
            WIDE - SPARE + 1,
        ] {
            let list: Vec<u16> = (0..triangles)
                .flat_map(|t| [t, t + 1 + t % 2, t + 2 - t % 2])
                .map(|v| u16::MAX - (v % 65_000) as u16)
                .collect();
            let mut want = list.clone();
            reorder_by(Path::Plain, &mut want, VERTICES, &mut scratch);
            for path in Path::ALL {
                let mut got = list.clone();
                reorder_by(path, &mut got, VERTICES, &mut scratch);
                assert!(got == want, "{triangles} triangles through {path:?}");
            }
        }
    }
}
