use super::*;
use std::collections::{HashMap, HashSet, VecDeque};

/// A page of a buffer, and one of the driver's memory.
type Page = (u8, u64);
type Frame = u32;

/// What the driver has to do.
enum Asked {
    Give(Run, Vec<Part>),
    Squeeze(Vec<Squeezed>),
}

/// Stands in for the driver: what is asked of it waits until `answers`, or
/// until someone waits for it. It has two sets of buffers, as the real one, and
/// knows which page of its memory lies behind each of theirs, and which meshes
/// were written there.
#[derive(Default)]
struct Card {
    asked: VecDeque<Asked>,
    said: VecDeque<Answer>,
    /// Bytes that it still gives.
    left: Option<u64>,
    /// It answers nobody.
    silent: bool,
    /// How many times it was waited for.
    waits: u32,
    /// The runs that it gave and did not get back.
    given: Vec<Run>,
    /// The set that the frames use, and what lies behind both.
    current: usize,
    behind: [HashMap<Page, Frame>; 2],
    /// The memory that it gave, with what was written there.
    frames: HashMap<Frame, HashSet<u32>>,
    next: Frame,
    /// The runs that have memory of their size in one set only.
    squeezed: Vec<Squeezed>,
}

fn pages(parts: impl IntoIterator<Item = Part>) -> impl Iterator<Item = Page> {
    let pages = |(stream, at, len): Part| {
        assert!(at.is_multiple_of(PAGE) && len.is_multiple_of(PAGE) && len > 0, "whole pages");
        (at / PAGE..(at + len) / PAGE).map(move |page| (stream as u8, page))
    };
    parts.into_iter().flat_map(pages)
}

impl Card {
    /// Whether it has that much; it then has that much less.
    fn room(&mut self, bytes: u64) -> bool {
        let enough = self.left.is_none_or(|left| left >= bytes);
        if let Some(left) = self.left.as_mut().filter(|_| enough) {
            *left -= bytes;
        }
        enough
    }

    fn page(&mut self) -> Frame {
        self.next += 1;
        self.frames.insert(self.next, HashSet::new());
        self.next
    }

    fn free(&mut self, frames: impl IntoIterator<Item = Frame>) -> u64 {
        let mut bytes = 0;
        for frame in frames {
            assert!(self.frames.remove(&frame).is_some(), "given back twice");
            bytes += PAGE;
        }
        self.left = self.left.map(|left| left + bytes);
        bytes
    }

    fn answers(&mut self) {
        while let Some(asked) = self.asked.pop_front() {
            match asked {
                Asked::Give(run, parts) => {
                    if !self.room(bytes_of(&parts)) {
                        self.said.push_back(Answer::Refused(run, "full".into()));
                        continue;
                    }
                    for page in pages(parts) {
                        let frame = self.page();
                        for behind in &mut self.behind {
                            assert!(behind.insert(page, frame).is_none(), "{run:?}: {page:?} had its memory");
                        }
                    }
                    if !self.given.contains(&run) {
                        self.given.push(run);
                    }
                    self.said.push_back(Answer::Open(run));
                }
                Asked::Squeeze(runs) => {
                    assert!(self.squeezed.is_empty(), "one at a time");
                    let other = 1 - self.current;
                    for squeezed in runs {
                        if !self.room(bytes_of(&squeezed.kept)) {
                            break;
                        }
                        let all: HashSet<Page> = pages(squeezed.run.parts()).collect();
                        let mut seen = HashSet::new();
                        for page in pages(squeezed.kept.iter().copied()) {
                            assert!(all.contains(&page) && seen.insert(page), "{page:?} twice, or of another run");
                            let frame = self.page();
                            assert!(self.behind[other].insert(page, frame).is_some(), "{page:?} had no memory");
                        }
                        for page in pages(squeezed.holes.iter().copied()) {
                            assert!(all.contains(&page) && seen.insert(page), "{page:?} twice, or of another run");
                            self.behind[other].remove(&page);
                        }
                        assert_eq!(seen.len(), all.len(), "each page is kept or not");
                        self.squeezed.push(squeezed);
                    }
                    let done = self.squeezed.iter().map(|s| s.run).collect();
                    self.said.push_back(Answer::Squeezed(done));
                }
            }
        }
    }

    /// The frame that goes over: it copies these parts, and from then on the
    /// frames use the other set.
    fn go_over(&mut self, parts: Vec<Part>) {
        for page in pages(parts) {
            let written = self.frames[&self.behind[self.current][&page]].clone();
            let to = self.behind[1 - self.current][&page];
            self.frames.insert(to, written).expect("memory behind the other set");
        }
        self.current = 1 - self.current;
    }

    /// The GPU is through with the frames that used the set left.
    fn settle(&mut self) {
        let (left, mut gone) = (1 - self.current, Vec::new());
        for squeezed in std::mem::take(&mut self.squeezed) {
            for page in pages(squeezed.run.parts()) {
                gone.extend(self.behind[left].remove(&page));
                if let Some(&frame) = self.behind[self.current].get(&page) {
                    self.behind[left].insert(page, frame);
                }
            }
        }
        self.free(gone);
        assert_eq!(self.behind[0], self.behind[1], "the same behind both sets");
        self.said.push_back(Answer::Settled);
    }

    /// The pages where this mesh lies: vertices, the second stream if it fills
    /// it, indices.
    fn touched(mesh: MeshAlloc, skinned: bool) -> impl Iterator<Item = Page> {
        let part = |stream: Stream, at: u32, len: u32| {
            let (from, to) = (u64::from(at) * stream.element(), u64::from(at + len) * stream.element());
            (from / PAGE..to.div_ceil(PAGE)).map(move |page| (stream as u8, page))
        };
        let (at, len) = (mesh.vertex_offset, mesh.vertex_count);
        part(Stream::Vertices, at, len)
            .chain(skinned.then(|| part(Stream::Skin, at, len)).into_iter().flatten())
            .chain(part(Stream::Indices, mesh.index_offset, mesh.index_alloc_len()))
    }

    fn write(&mut self, name: u32, mesh: MeshAlloc, skinned: bool) {
        for page in Self::touched(mesh, skinned) {
            let frame = self.behind[self.current].get(&page);
            let frame = frame.unwrap_or_else(|| panic!("mesh {name} goes to {page:?}, which has no memory"));
            self.frames.get_mut(frame).expect("still there").insert(name);
        }
    }

    /// The frames find it where it lies.
    fn has(&self, name: u32, mesh: MeshAlloc, skinned: bool) -> bool {
        let behind = &self.behind[self.current];
        Self::touched(mesh, skinned).all(|page| behind.get(&page).is_some_and(|frame| self.frames[frame].contains(&name)))
    }

    fn bytes(&self) -> u64 {
        self.frames.len() as u64 * PAGE
    }
}

impl Memory for Card {
    fn ask(&mut self, run: Run) {
        let taken = |a: &Run, b: &Run| a.first < b.first + b.units && b.first < a.first + a.units;
        let same = |a: &Run, b: &Run| (a.kind == Kind::Indices) == (b.kind == Kind::Indices);
        assert!(!self.given.iter().any(|g| same(g, &run) && taken(g, &run)), "{run:?} asked twice");
        self.asked.push_back(Asked::Give(run, run.parts().collect()));
    }

    fn fill(&mut self, run: Run, holes: Vec<Part>) {
        assert!(self.given.contains(&run) && !holes.is_empty());
        self.asked.push_back(Asked::Give(run, holes));
    }

    fn squeeze(&mut self, runs: Vec<Squeezed>) {
        self.asked.push_back(Asked::Squeeze(runs));
    }

    fn hear(&mut self, within: Duration) -> Option<Answer> {
        if self.said.is_empty() && !within.is_zero() {
            self.waits += 1;
            if !self.silent {
                self.answers();
            }
        }
        self.said.pop_front()
    }
}

type Arena = InPlace<Card>;

impl Arena {
    /// The memory of a run left is back at the driver.
    fn went_back(&mut self, runs: &[Run]) {
        for run in runs {
            let card = &mut self.memory;
            let at = card.given.iter().position(|g| g == run).expect("given before");
            card.given.swap_remove(at);
            let frames = card.behind.each_mut().map(|behind| {
                let frames = pages(run.parts()).filter_map(|page| behind.remove(&page));
                frames.collect::<Vec<_>>()
            });
            let [frames, others] = frames;
            assert_eq!(frames, others, "the same behind both sets");
            let bytes = card.free(frames);
            card.said.push_back(Answer::Gone(*run, bytes));
        }
    }

    /// A frame, and the driver's answers before the next.
    fn frame(&mut self, now: Instant) -> Vec<Run> {
        let left = self.end_frame(now);
        if let Some(parts) = self.go_over() {
            self.memory.go_over(parts);
        }
        self.memory.answers();
        left
    }

    /// Frames enough for a squeeze to begin and to end, all at this moment.
    fn squeezed_whole(&mut self, now: Instant) {
        for _ in 0..3 {
            let left = self.frame(now);
            self.went_back(&left);
            if matches!(self.squeeze, Squeeze::Over(_)) {
                self.memory.settle();
            }
        }
        self.listen(now);
        assert!(matches!(self.squeeze, Squeeze::Rest(_)));
    }

    /// The block of the start for the meshes with bones is back at the driver.
    fn without_bones(&mut self, now: Instant) {
        let mut left = Vec::new();
        self.leave(Kind::Skinned, 0, now + EMPTY, &mut left);
        assert_eq!(left.len(), 1);
        self.went_back(&left);
        self.listen(now);
    }

    fn held(&self) -> u64 {
        self.memory.bytes()
    }
}

fn arena() -> Arena {
    InPlace::new(Card::default(), 170, 256).expect("memory")
}

fn later(seconds: f32) -> Instant {
    Instant::now() + Duration::from_secs_f32(seconds)
}

const MB: u64 = 1 << 20;

#[test]
fn a_block_is_whole_pages_of_the_card() {
    for kind in Kind::ALL {
        let run = Run { kind, first: 3, units: 1 };
        let parts: Vec<_> = run.parts().collect();
        assert_eq!(parts.iter().map(|p| p.2).sum::<u64>(), run.bytes());
        for (_, at, bytes) in parts {
            assert!(at.is_multiple_of(PAGE) && bytes.is_multiple_of(PAGE), "{kind:?}");
        }
    }
    let bytes = |kind| {
        Run {
            kind,
            first: 0,
            units: UNITS,
        }
        .bytes()
            / MB
    };
    assert_eq!((bytes(Kind::Plain), bytes(Kind::Skinned), bytes(Kind::Indices)), (12, 18, 8));
}

#[test]
fn the_log_says_what_smaller_blocks_would_give_back() {
    let mut a = arena();
    let start = Instant::now();
    assert_eq!(a.empty_pieces(), [38 * MB; PIECES]);
    // one mesh at the start of the block of plain vertices, one across its middle
    let half = VERTEX_BLOCK / 2;
    let first = a.reserve(half - 100, false, 3, true).expect("room");
    let second = a.reserve(200, false, 3, true).expect("room");
    a.free(first);
    // (the few indices take the first piece of theirs)
    let pieces = |n: u32| 18 * MB + (12 * MB - 2 * ((12 * MB) >> n)) + (8 * MB - ((8 * MB) >> n));
    let expected: Vec<u64> = (0..PIECES as u32).map(|n| if n == 0 { 18 * MB } else { pieces(n) }).collect();
    assert_eq!(a.empty_pieces()[..], expected[..]);
    let line = a.tell(start).expect("nothing said yet");
    assert_eq!(
        line,
        "38 MB, 0 used, empty by whole blocks, halves and so on to 1/128: 18 22 30 34 36 37 37 37; \
         squeezed 0 times since, 0 MB to 0, 0 given again, 0 stalled, 0 MB returned empty"
    );
    assert_eq!(a.tell(start + TELL / 2), None);
    assert!(a.tell(start + TELL).is_some());
    a.free(second);
    assert_eq!(a.empty_pieces(), [38 * MB; PIECES]);
}

#[test]
fn a_mesh_with_bones_alone_takes_the_second_stream() {
    let mut a = arena();
    assert_eq!((a.bytes(), a.used_bytes()), (38 * MB, 0));
    let plain = a.reserve(1000, false, 3001, false).expect("room");
    let skinned = a.reserve(1000, true, 3000, false).expect("room");
    assert_ne!(plain.vertex_offset / VERTEX_BLOCK, skinned.vertex_offset / VERTEX_BLOCK);
    assert_eq!((plain.vertex_offset % VERTEX_BLOCK, skinned.vertex_offset % VERTEX_BLOCK), (0, 0));
    assert_eq!((plain.index_offset, skinned.index_offset), (0, 3002), "the padded index counts");
    assert_eq!(a.used(), (2000, 6002));
    assert_eq!(a.used_bytes(), 1000 * 24 + 1000 * 36 + 6002 * 2);
    a.free(plain);
    a.free(skinned);
    assert_eq!((a.used(), a.used_bytes()), ((0, 0), 0));
    assert_eq!(a.available().vertices, 2 * VERTEX_BLOCK);
    // (an empty mesh takes nothing and frees nothing)
    let none = a.reserve(0, false, 0, false).expect("nothing to find");
    a.free(none);
    assert_eq!(a.memory.waits, 1, "only for the first blocks");
}

#[test]
fn plain_and_skinned_runs_grow_side_by_side_without_a_partition() {
    // The first two blocks are already at 0 and 1. Leave 2 and 3 free
    // for the next skinned runs. Nothing is allocated for those gaps.
    let mut a = InPlace::new(Card::default(), 8, 2).unwrap();
    a.set_pressure(2);
    let whole = VERTEX_BLOCK;
    a.reserve(whole, false, 0, false).unwrap();
    let skin = a.reserve(whole - 32, true, 0, false).unwrap();
    let plain = a.reserve(whole - 32, false, 0, false).unwrap();
    assert_eq!(plain.vertex_offset, 4 * whole);
    assert_eq!(a.held(), 50 * MB);
    let next = a.reserve(64, true, 0, false).unwrap();
    assert_eq!(next.vertex_offset, skin.vertex_offset + skin.vertex_count);
    let next = a.reserve(whole, false, 0, false).unwrap();
    assert_eq!(next.vertex_offset, plain.vertex_offset + plain.vertex_count);
    for _ in 0..2 {
        a.reserve(whole, false, 0, false).expect("upper half");
    }
    let lower = a.reserve(whole, false, 0, false).expect("also the lower half");
    // The short skinned run above took only one unit of block 2.
    assert_eq!(lower.vertex_offset, 2 * whole + Kind::Skinned.unit());
}

#[test]
fn a_mesh_across_two_runs_survives_squeezing_refilling_and_a_change_of_pressure() {
    let mut a = arena();
    a.set_pressure(2);
    let first = a.reserve(VERTEX_BLOCK - 8192, true, INDEX_BLOCK - 65_536, false).unwrap();
    let across = a.reserve(48_000, true, 180_000, false).unwrap();
    assert_eq!(across.vertex_offset, first.vertex_offset + first.vertex_count);
    assert_eq!(across.index_offset, first.index_offset + first.index_count);
    a.memory.write(2, across, true);
    a.free(first);
    a.squeezed_whole(later(3.0));
    assert!(a.held() < 3 * MB);
    assert!(a.memory.has(2, across, true));
    a.set_pressure(0);
    let next = a.reserve(60_000, true, 250_000, false).unwrap();
    a.memory.write(3, next, true);
    assert!(a.memory.has(2, across, true));
    a.free(across);
    assert!(a.memory.has(3, next, true));
    a.free(next);
    a.set_pressure(2);
    a.squeezed_whole(later(8.0));
    assert_eq!(a.used(), (0, 0));
    assert_eq!(a.held(), 0);
}

#[test]
fn a_retry_counts_the_same_span_as_an_allocation() {
    let mut a = arena();
    a.reserve(VERTEX_BLOCK, false, 0, false).unwrap();
    let first = a.reserve(VERTEX_BLOCK - 32, true, INDEX_BLOCK - 64, false).unwrap();
    let head = a.reserve(64, true, 128, false).unwrap();
    let last = a.reserve(VERTEX_BLOCK - 64, true, INDEX_BLOCK - 128, false).unwrap();
    a.free(head);
    assert_eq!((a.available().vertex_span, a.available().index_span), (64, 128));
    a.set_pressure(2);
    assert_eq!((a.available().vertex_span, a.available().index_span), (96, 192));
    a.memory.left = Some(0);
    let joined = a.reserve(96, true, 191, true).unwrap();
    assert_eq!(joined.vertex_offset, first.vertex_offset + first.vertex_count);
    assert_eq!(joined.index_offset + 192, last.index_offset);
    assert_eq!(a.available().vertices, 0);
    assert_eq!(a.available().indices, 0);
}

#[test]
fn the_end_of_a_plain_run_has_no_skin_and_a_gap_is_not_memory() {
    let mut a = arena();
    a.set_pressure(2);
    a.reserve(VERTEX_BLOCK - 32, false, 0, false).unwrap();
    let skinned = a.reserve(64, true, 0, false).unwrap();
    assert_eq!(skinned.vertex_offset, VERTEX_BLOCK);
    let plain = a.reserve(64, false, 0, false).unwrap();
    assert_eq!(plain.vertex_offset, VERTEX_BLOCK + 64);
    // The vacant address in the middle must not be used by a face.
    let mut s = Space::new(4);
    let mut block = |first| {
        let run = Run {
            kind: Kind::Plain,
            first: first * UNITS,
            units: UNITS,
        };
        s.open.push(Open::new(run, Instant::now()));
    };
    block(0);
    block(2);
    assert_eq!(s.take(Kind::Plain, VERTEX_BLOCK - 32, true), Some(0));
    assert_eq!(s.take(Kind::Plain, 64, true), Some(VERTEX_BLOCK * 2));
}

#[test]
fn large_faces_leave_less_than_a_block_of_tails_per_stream() {
    let mut a = arena();
    a.set_pressure(1);
    let count = 600;
    for _ in 0..count {
        a.reserve(60_000, true, 180_000, false).expect("space");
    }
    let units = |kind| a.memory.given.iter().filter(|r| r.kind == kind).map(|r| r.units).sum::<u32>();
    assert_eq!(units(Kind::Skinned), (count * 60_000u32).div_ceil(VERTEX_BLOCK) * UNITS);
    assert_eq!(units(Kind::Indices), (count * 180_000u32).div_ceil(INDEX_BLOCK) * UNITS);
}

#[test]
fn blocks_come_ahead_of_the_meshes_and_nobody_waits() {
    let mut a = arena();
    let mut meshes = Vec::new();
    let start = Instant::now();
    for n in 0..400u32 {
        meshes.push(a.reserve(40_000, n % 2 == 0, 120_000, false).expect("room"));
        if n % 4 == 3 {
            assert!(a.frame(start).is_empty());
        }
    }
    assert_eq!(a.memory.waits, 1, "only for the first blocks");
    // side by side in their block, never over its end
    let mut seen: Vec<_> = meshes.iter().map(|m| (m.vertex_offset, m.vertex_count)).collect();
    seen.sort_unstable();
    assert!(seen.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0));
    assert!(seen.iter().all(|&(at, len)| at / VERTEX_BLOCK == (at + len - 1) / VERTEX_BLOCK));
    // all that is open is used but for the few blocks ahead
    let used = a.used_bytes();
    assert_eq!(a.bytes(), a.held());
    assert!(a.bytes() - used < 200 * MB, "{} MB for {}", a.bytes() / MB, used / MB);
    // under pressure less is held ahead, and it still suffices
    a.set_pressure(2);
    for n in 0..100u32 {
        meshes.push(a.reserve(40_000, n % 2 == 0, 120_000, true).expect("room"));
        a.frame(start);
    }
    assert_eq!(a.memory.waits, 1);
}

#[test]
fn a_mesh_that_finds_no_room_lies_beside_those_with_bones() {
    let mut a = arena();
    let first = a.reserve(VERTEX_BLOCK, false, 6, false).expect("the whole first block");
    let beside = a.reserve(65_536, false, 6, false).expect("room where there is a second stream");
    assert_ne!(beside.vertex_offset / VERTEX_BLOCK, first.vertex_offset / VERTEX_BLOCK);
    assert_eq!(a.used_bytes(), u64::from(VERTEX_BLOCK) * 24 + 65_536 * 36 + 12 * 2);
    // its block was asked for all the same, once, and the next one lies there
    a.reserve(65_536, false, 6, false).expect("room there still");
    assert_eq!(
        (a.memory.asked.len(), a.memory.waits),
        (1, 1),
        "nobody waited but for the first blocks"
    );
    a.memory.answers();
    let next = a.reserve(65_536, false, 6, true).expect("its block");
    assert_ne!(next.vertex_offset / VERTEX_BLOCK, beside.vertex_offset / VERTEX_BLOCK);
    assert_eq!((next.vertex_offset % VERTEX_BLOCK, a.memory.waits), (0, 1));
    // one with bones needs that second stream: it waits for its own block
    a.reserve(VERTEX_BLOCK, true, 6, false).expect("a block that comes");
    assert_eq!(a.memory.waits, 2);
}

#[test]
fn a_mesh_that_finds_no_room_at_all_waits_for_its_block() {
    let mut a = arena();
    a.without_bones(Instant::now());
    let block = a.reserve(VERTEX_BLOCK, false, 6, false).expect("the whole first block");
    let next = a.reserve(65_536, false, 6, true).expect("a block that comes");
    assert_eq!(a.memory.waits, 2);
    assert_ne!(next.vertex_offset / VERTEX_BLOCK, block.vertex_offset / VERTEX_BLOCK);
    // the one asked for ahead serves, no other is asked for
    a.end_frame(Instant::now());
    let asked = a.memory.asked.len();
    assert!(asked > 0);
    a.reserve(VERTEX_BLOCK, false, 6, false).expect("the block on its way");
    assert_eq!(a.memory.given.len(), 3 + asked);
}

#[test]
fn a_mesh_longer_than_a_block_gets_several_side_by_side() {
    let mut a = arena();
    let long = a.reserve(3 * VERTEX_BLOCK - 5, true, 2 * INDEX_BLOCK + 1, false).expect("room");
    assert_eq!(long.vertex_offset % VERTEX_BLOCK, 0);
    let run = |a: &Arena, blocks| a.memory.given.iter().filter(|r| r.units == blocks * UNITS).count();
    assert_eq!((run(&a, 3), run(&a, 1)), (2, 3));
    // what is left at its end serves too
    let small = a.reserve(5, true, 2, false).expect("room");
    a.free(small);
    a.free(long);
    assert_eq!(a.used(), (0, 0));
    // and they leave together
    let left = a.frame(later(6.0));
    assert_eq!(left.iter().filter(|r| r.units == 3 * UNITS).count(), 2);
    a.went_back(&left);
    a.frame(later(6.0));
    assert_eq!(a.bytes(), a.held());
}

#[test]
fn what_nothing_uses_goes_back_after_a_while() {
    let mut a = arena();
    let start = Instant::now();
    let meshes: Vec<_> = (0..200u32)
        .map(|n| {
            let mesh = a.reserve(60_000, n % 2 == 0, 180_000, false).expect("room");
            a.frame(start);
            mesh
        })
        .collect();
    let full = a.bytes();
    assert!(full > 400 * MB);
    // the region is left: a few of its meshes stay, here and there
    for (n, mesh) in meshes.iter().enumerate() {
        if n % 50 != 0 {
            a.free(*mesh);
        }
    }
    assert!(a.frame(later(1.0)).is_empty(), "too early");
    let left = a.frame(later(5.5));
    assert!(!left.is_empty());
    assert_eq!(a.bytes(), full, "held until the driver has it back");
    a.went_back(&left);
    a.frame(later(5.6));
    assert_eq!(a.bytes(), a.held());
    // what stays holds a block of each kind for the next ones, and the four
    // blocks where something lies at most
    let kept = a.bytes();
    assert!(kept < 140 * MB, "{} MB", kept / MB);
    // the blocks that left serve again
    let more: Vec<_> = (0..100u32)
        .map(|_| a.reserve(60_000, false, 180_000, false).expect("room"))
        .collect();
    assert_eq!(a.bytes(), a.held());
    for mesh in more {
        a.free(mesh);
    }
    // where memory is short all that is empty goes, and sooner
    a.set_pressure(2);
    let left = a.frame(later(8.0));
    a.went_back(&left);
    a.frame(later(8.0));
    let blocks = |a: &Arena| a.vertices.open.iter().chain(&a.indices.open).filter(|o| o.used() == 0).count();
    assert_eq!(blocks(&a), 0);
}

#[test]
fn a_full_card_can_start_squeezing_after_a_small_run_leaves() {
    let mut a = arena();
    a.set_pressure(2);
    let (v, i) = (Kind::Skinned.unit(), Kind::Indices.unit());
    a.reserve(VERTEX_BLOCK, false, 0, false).unwrap();
    let keep = a.reserve(v, true, INDEX_BLOCK, false).unwrap();
    let large = a.reserve(VERTEX_BLOCK - v, true, 0, false).unwrap();
    let unit = u64::from(v) * 36 + u64::from(i) * 2;
    a.memory.left = Some(2 * unit);
    let small = a.reserve(v, true, i, false).unwrap();
    let tail = a.reserve(v, true, i, false).unwrap();
    a.memory.write(1, keep, true);
    a.memory.write(2, tail, true);
    assert_eq!(a.memory.left, Some(0));
    a.free(small);
    a.free(large);

    let now = later(3.0);
    let left = a.frame(now);
    assert_eq!(left.iter().map(|r| r.bytes()).sum::<u64>(), unit);
    a.frame(now);
    assert_eq!(a.count.stalled, 1, "no room for the first copy");
    assert_eq!(a.vertices.fine, 2, "still held until the GPU is done");
    a.went_back(&left);
    a.listen(now);
    assert_eq!(a.vertices.fine, 1);
    a.squeezed_whole(now + EVERY_ONE);
    assert_eq!(a.count.times, 1);
    assert_eq!(a.held(), a.used_bytes());
    assert!(a.memory.has(1, keep, true) && a.memory.has(2, tail, true));
}

#[test]
fn a_stalled_squeeze_can_use_the_empty_run_kept_for_arrivals() {
    let mut a = arena();
    a.reserve(VERTEX_BLOCK, false, INDEX_BLOCK, false).unwrap();
    let mut leave = Vec::new();
    for _ in 0..5 {
        a.reserve(VERTEX_BLOCK / 16, true, 0, false).unwrap();
        leave.push(a.reserve(15 * VERTEX_BLOCK / 16, true, 0, false).unwrap());
    }
    for m in leave {
        a.free(m);
    }
    a.set_pressure(2);
    assert!(a.ask(Kind::Plain, 0, Instant::now()));
    a.memory.answers();
    a.listen(Instant::now());
    a.memory.left = Some(0);
    let now = later(3.0);
    a.came[Kind::Plain as usize] = Some(now);
    assert!(a.frame(now).is_empty(), "keep the empty run ahead for now");
    let left = a.frame(now);
    assert_eq!(a.count.stalled, 1);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].kind, Kind::Plain);
    a.went_back(&left);
    a.listen(now);
    assert_eq!(a.count.returned, 3 * MB);
    a.squeezed_whole(now + EVERY_ONE);
    assert_eq!(a.count.times, 1);
    assert!(a.ahead(Kind::Plain) > 0, "prefetch resumes after the copy");
}

#[test]
fn the_best_saving_cannot_block_a_copy_that_fits() {
    let mut a = arena();
    a.reserve(VERTEX_BLOCK, false, 0, false).unwrap();
    let keep = a.reserve(145_600, true, 1_835_008, false).unwrap();
    a.memory.write(1, keep, true);
    // The vertices give more back per byte copied, but need over 5 MiB.
    // The indices need 3.5 MiB and their saving pays for the vertices.
    a.memory.left = Some(4 * MB);
    a.set_pressure(2);
    let now = later(3.0);
    a.squeezed_whole(now);
    assert_eq!(a.count.from, 8 * MB);
    a.squeezed_whole(now + EVERY_ONE);
    assert_eq!(a.count.from, 26 * MB);
    assert!(a.memory.has(1, keep, true));
}

#[test]
fn a_return_to_full_blocks_can_reuse_a_short_gap() {
    let mut a = InPlace::new(Card::default(), 3, 2).unwrap();
    a.reserve(VERTEX_BLOCK, false, 0, false).unwrap();
    let keep = a.reserve(VERTEX_BLOCK, true, INDEX_BLOCK, false).unwrap();
    a.memory.write(1, keep, true);
    a.set_pressure(2);
    let (v, i) = (Kind::Skinned.unit(), Kind::Indices.unit());
    let next = a.reserve(v, true, i, false).unwrap();
    a.memory.write(2, next, true);
    a.set_pressure(0);
    let last = a.reserve(v, true, i, false).unwrap();
    a.memory.write(3, last, true);
    assert_eq!(last.vertex_offset, next.vertex_offset + v);
    assert_eq!(last.index_offset, next.index_offset + i);
    for (name, mesh) in [(1, keep), (2, next), (3, last)] {
        assert!(a.memory.has(name, mesh, true));
    }
}

#[test]
fn short_gaps_respect_both_limits_and_a_small_squeeze_can_be_refilled() {
    let mut a = InPlace::new(Card::default(), 3, 2).unwrap();
    a.reserve(VERTEX_BLOCK, false, 0, false).unwrap();
    a.reserve(VERTEX_BLOCK, true, INDEX_BLOCK, false).unwrap();
    a.set_pressure(2);
    let v = Kind::Skinned.unit();
    // Leave one unit less than a quarter of address space.
    let first = UNITS - FINE_RUNS as u32 - (QUARTER - 1);
    a.reserve(first * v, true, 0, false).unwrap();
    for _ in 1..FINE_RUNS {
        a.reserve(v, true, 0, false).unwrap();
    }
    let keep = a.reserve(v / 8, true, 0, false).unwrap();
    a.memory.write(1, keep, true);
    let now = later(3.0);
    assert_eq!(a.vertices.fine, FINE_RUNS);
    assert!(a.refused(now));
    assert!(!a.ask(Kind::Skinned, 0, now), "no fine runs ahead");
    assert!(!a.ask(Kind::Skinned, 1, now), "no ninth fine run");

    a.squeezed_whole(now);
    assert!(!a.refused(now), "a retry can restore the small run");
    let bytes = a.held();
    a.memory.left = Some(0);
    assert!(a.reserve(v / 4, true, 0, true).is_none());
    assert_eq!(a.held(), bytes);
    assert!(a.memory.has(1, keep, true));
    a.memory.left = Some(2 * MB);
    a.set_pressure(0);
    assert!(a.ask(Kind::Skinned, v / 4, now + EMPTY));
    a.memory.answers();
    let next = a.reserve(v / 4, true, 0, true).unwrap();
    a.memory.write(2, next, true);
    assert_eq!(next.vertex_offset, keep.vertex_offset + keep.vertex_count);
    assert!(a.memory.has(1, keep, true) && a.memory.has(2, next, true));
}

#[test]
fn pending_small_runs_count_against_the_limit_until_refused() {
    let mut a = arena();
    a.set_pressure(2);
    let now = Instant::now();
    for _ in 0..SMALL_RUNS {
        assert!(a.ask(Kind::Indices, 0, now));
    }
    assert_eq!(a.indices.small, SMALL_RUNS);
    assert!(a.ask(Kind::Skinned, 1, now));
    assert_eq!(a.vertices.asked[0].units, UNITS);
    a.memory.left = Some(0);
    a.memory.answers();
    a.listen(now);
    assert_eq!(a.indices.small, 0);
    assert!(a.indices.asked.is_empty());
}

#[test]
fn after_a_refusal_the_next_try_is_for_a_mesh() {
    let mut a = arena();
    a.set_pressure(2);
    a.reserve(VERTEX_BLOCK, true, 0, true).unwrap();
    a.memory.left = Some(0);
    assert!(a.reserve(10, true, 0, true).is_none());
    let now = later(3.0);
    a.came[Kind::Skinned as usize] = Some(now);
    assert!(!a.refused(now));
    a.frame(now);
    assert!(a.vertices.asked.is_empty(), "no speculative retry");
    assert!(a.ask(Kind::Skinned, 10, now));
    assert_eq!(a.vertices.asked[0].units, 1);
}

#[test]
fn returned_targets_give_the_mesh_the_first_try() {
    let mut a = arena();
    a.set_pressure(2);
    a.reserve(VERTEX_BLOCK, true, 0, true).unwrap();
    a.memory.left = Some(0);
    // The failed prefetch is still in the worker's answers.
    let now = Instant::now();
    a.frame(now);
    assert!(!a.targets_returned(now, || false), "a newer refusal takes priority");
    assert!(a.refused(now));
    let now = Instant::now();
    assert!(a.targets_returned(now, || true));
    assert!(!a.targets_returned(now, || true));
    assert!(!a.refused(now));
    a.memory.left = Some(MB);
    a.frame(now);
    assert!(a.vertices.asked.is_empty(), "the block is for a mesh");
    a.reserve(10, true, 0, true).unwrap();
    assert!(!a.prefetch_ready(now));
    assert!(a.prefetch_ready(Instant::now() + Backoff::FIRST));
}

#[test]
fn the_next_mesh_can_fit_even_before_pressure_catches_up() {
    for pressure in [0, 1] {
        let mut a = arena();
        a.set_pressure(pressure);
        a.reserve(VERTEX_BLOCK, true, INDEX_BLOCK, true).unwrap();
        a.memory.left = Some(0);
        // Full blocks were refused. The sampler still reports headroom
        // after the targets give way. A vertex and index run fit together.
        let now = Instant::now();
        a.frame(now);
        assert!(a.targets_returned(now, || true));
        a.memory.left = Some(MB);
        let mesh = a.reserve(10, true, 6, true).unwrap();
        assert_eq!(a.memory.left, Some(192 << 10));
        a.frame(now);
        assert!(a.vertices.asked.is_empty() && a.indices.asked.is_empty());
        a.free(mesh);
        // Normal growth resumes without changing the configured pressure.
        let ready = Instant::now() + Backoff::FIRST;
        assert!(a.ask(Kind::Skinned, 10, ready));
        assert_eq!(a.vertices.asked[0].units, UNITS);
    }
}

// The backoff elapsed while the mesh was still waiting for its turn.
// The next reserve reads the real clock, so age the failure itself.
fn age_refusal(wait: &mut Backoff, last: &mut Option<Instant>) {
    assert!(wait.waiting());
    let at = Instant::now() - Backoff::FIRST - Duration::from_secs(1);
    *wait = Backoff::default();
    wait.failed(at);
    *last = Some(at);
}

#[test]
fn a_delayed_retry_fits_both_streams_even_after_the_first_grant() {
    for pressure in [0, 1] {
        let mut a = arena();
        a.set_pressure(pressure);
        a.reserve(VERTEX_BLOCK, true, INDEX_BLOCK, true).unwrap();
        a.memory.left = Some(0);
        assert!(a.reserve(10, true, 6, true).is_none());
        age_refusal(&mut a.backoff, &mut a.recovery_since);
        a.memory.left = Some(MB);
        let mesh = a.reserve(10, true, 6, true).expect("both streams fit");
        assert_eq!(a.memory.left, Some(192 << 10));
        a.free(mesh);
    }
}

#[test]
fn spare_blocks_wait_for_both_sides_of_a_late_retry() {
    let mut a = arena();
    a.set_pressure(0);
    a.reserve(VERTEX_BLOCK, true, INDEX_BLOCK, true).unwrap();
    a.memory.left = Some(0);
    assert!(a.reserve(10, true, 6, true).is_none());
    age_refusal(&mut a.backoff, &mut a.recovery_since);
    a.memory.left = Some(MB);
    a.frame(Instant::now());
    assert!(a.vertices.asked.is_empty() && a.indices.asked.is_empty(), "a mesh retries first");
    a.reserve(0, true, 2, true).unwrap();
    a.frame(Instant::now());
    assert!(a.vertices.asked.is_empty() && a.indices.asked.is_empty(), "still recovering");
    a.reserve(10, true, 6, true).unwrap();
    assert_eq!(a.memory.left, Some(192 << 10));
    assert!(a.prefetch_ready(Instant::now() + Backoff::FIRST));
}

#[test]
fn the_two_streams_can_straddle_the_retry_deadline() {
    let mut a = arena();
    a.reserve(VERTEX_BLOCK, true, INDEX_BLOCK, true).unwrap();
    let start = Instant::now();
    a.memory.left = Some(0);
    assert!(a.ask(Kind::Skinned, 10, start));
    a.memory.answers();
    a.listen(start);
    assert!(a.targets_returned(start + Duration::from_millis(200), || true));
    let end = start + Backoff::FIRST;
    let granted = end - Duration::from_millis(12);
    a.memory.left = Some(MB);
    assert!(a.ask(Kind::Skinned, 10, granted));
    a.memory.answers();
    a.listen(granted);
    let next = end + Duration::from_millis(1);
    assert!(!a.prefetch_ready(next));
    assert!(a.ask(Kind::Indices, 6, next));
    a.memory.answers();
    a.listen(next);
    assert_eq!(a.memory.left, Some(192 << 10));
    assert!(!a.refused(next));
    // Successful requests do not keep restarting the interval.
    assert!(a.prefetch_ready(granted + Backoff::FIRST));
}

#[test]
fn a_small_index_upload_leaves_the_rest_for_vertices() {
    let mut a = arena();
    a.set_pressure(2);
    a.reserve(VERTEX_BLOCK, true, INDEX_BLOCK, true).unwrap();
    a.memory.left = Some(0);
    let now = Instant::now();
    a.frame(now);
    assert!(a.targets_returned(now, || true));
    a.memory.left = Some(MB);
    // Only the indices grow. The rest can still cover one run of
    // skinned vertices, but not a single speculative quarter block.
    a.reserve(10, false, 2, true).unwrap();
    assert_eq!(a.memory.left, Some(768 << 10));
    a.frame(now + Duration::from_millis(1));
    assert!(a.reserve(10, true, 2, true).is_some());
    assert_eq!(a.memory.left, Some(192 << 10));
    assert!(!a.prefetch_ready(now + Duration::from_secs(1)));
    assert!(a.prefetch_ready(Instant::now() + Backoff::FIRST));
}

#[test]
fn a_lagging_pressure_reading_cannot_take_the_returned_targets() {
    let mut a = arena();
    a.set_pressure(2);
    a.reserve(VERTEX_BLOCK, true, 0, true).unwrap();
    a.memory.left = Some(0);
    let now = Instant::now();
    a.frame(now);
    assert!(a.targets_returned(Instant::now(), || true));
    a.set_pressure(0);
    a.set_short(false);
    a.memory.left = Some(20 * MB);
    let now = Instant::now();
    a.frame(now);
    assert!(a.vertices.asked.is_empty(), "the pressure reading can be a frame late");
    assert!(a.reserve(10, true, 0, true).is_some());
}

#[test]
fn a_plain_mesh_with_room_cannot_take_the_first_growth_try() {
    let mut a = arena();
    a.set_pressure(2);
    a.reserve(VERTEX_BLOCK, false, 6, false).unwrap();
    // No spare plain vertices. The prefetch fails.
    a.memory.left = Some(0);
    let now = Instant::now();
    a.frame(now);
    assert!(a.targets_returned(now, || true));
    a.memory.left = Some(20 * MB);
    // This mesh fits beside skinned vertices. The next one needs a block.
    let beside = a.reserve(5, false, 6, true).unwrap();
    assert!(a.vertices.asked.is_empty() && !a.prefetch_ready(now));
    a.reserve(VERTEX_BLOCK, true, 6, true).unwrap();
    assert!(!a.prefetch_ready(now));
    assert!(a.prefetch_ready(Instant::now() + Backoff::FIRST));
    a.free(beside);
}

#[test]
fn a_second_refusal_keeps_the_normal_backoff() {
    let mut wait = Backoff::default();
    let t = Instant::now();
    assert!(!wait.advance_first(t));
    wait.failed(t);
    let early = t + Duration::from_millis(300);
    assert!(wait.advance_first(early));
    assert!(wait.waiting() && wait.ready(early));
    wait.failed(early);
    assert_eq!(wait.next_try(), Some(early + Backoff::FIRST));
    wait.failed(early + Backoff::FIRST);
    assert!(!wait.advance_first(early + Backoff::FIRST));
    assert_eq!(wait.next_try(), Some(early + Backoff::FIRST * 3));
}

#[test]
fn an_index_grant_does_not_retry_a_refused_vertex_prefetch() {
    let mut a = arena();
    a.set_pressure(2);
    a.reserve(VERTEX_BLOCK, true, INDEX_BLOCK, true).unwrap();
    // Of two requests in flight, 4.5 MiB of vertices fail and 2 MiB of indices fit.
    a.memory.left = Some(3 * MB);
    let now = Instant::now();
    a.frame(now);
    a.frame(now);
    assert_eq!(a.memory.left, Some(MB));
    assert!(a.vertices.asked.is_empty(), "another prefetch would delay the smaller mesh");
    assert!(a.targets_returned(now, || true), "indices succeeded, vertices can retry already");
    // Its 576 KiB of vertices can use the remaining space without waiting.
    assert!(a.reserve(Kind::Skinned.unit(), true, 2, true).is_some());
    a.memory.left = Some(8 * MB);
    let ready = now + Backoff::FIRST;
    a.frame(ready - Duration::from_millis(1));
    assert!(a.vertices.asked.is_empty(), "other meshes can still be retrying");
    a.came[Kind::Skinned as usize] = Some(ready);
    a.frame(ready);
    assert_eq!(a.vertices.asked.len(), 1, "prefetch resumes after the retry interval");
    assert_eq!(a.vertices.asked[0].units, QUARTER);
}

#[test]
fn a_smaller_grant_does_not_restart_prefetch_on_a_tight_card() {
    for (pressure, short) in [(1, false), (0, true)] {
        let mut a = arena();
        a.set_pressure(pressure);
        a.set_short(short);
        a.reserve(VERTEX_BLOCK, true, INDEX_BLOCK, true).unwrap();
        // Vertices (18 MiB) are refused, indices (8 MiB) go through.
        a.memory.left = Some(8 * MB);
        let now = Instant::now();
        a.frame(now);
        a.listen(now);
        assert_eq!(a.memory.left, Some(0));
        assert!(!a.prefetch_ready(now));
        a.set_pressure(pressure);
        a.frame(now);
        assert!(a.vertices.asked.is_empty(), "a grant must not restart prefetch");
        a.memory.left = Some(18 * MB);
        assert!(a.reserve(10, true, 2, true).is_some());
        assert!(!a.prefetch_ready(now));
        assert!(a.prefetch_ready(now + Backoff::FIRST));
    }
}

#[test]
fn a_full_card_is_asked_again_after_a_while() {
    let mut a = arena();
    a.memory.left = Some(20 * MB);
    let mut meshes = Vec::new();
    // one block of vertices more fits, then nothing
    while let Some(mesh) = a.reserve(60_000, false, 6, true) {
        meshes.push(mesh);
        assert!(meshes.len() < 100);
    }
    // two blocks of eight each, and the one that has a second stream
    assert_eq!(meshes.len(), 24);
    assert!(a.refused(Instant::now()), "said to those who wait");
    assert_eq!(a.used(), (24 * 60_000, 24 * 6), "nothing kept for the one refused");
    // it is not asked for each mesh
    let waits = a.memory.waits;
    assert!(a.reserve(60_000, false, 6, true).is_none());
    assert_eq!(a.memory.waits, waits);
    // what is freed serves at once
    a.free(meshes[3]);
    assert!(a.reserve(60_000, false, 6, true).is_some());
    // then the card has room again
    a.memory.left = Some(200 * MB);
    age_refusal(&mut a.backoff, &mut a.recovery_since);
    let now = Instant::now();
    assert!(!a.refused(now));
    a.came = [Some(now); 3];
    a.frame(now);
    assert!(a.reserve(60_000, false, 6, true).is_some());
    assert!(!a.refused(now));
}

#[test]
fn a_silent_driver_holds_nobody_for_long() {
    let mut a = arena();
    a.reserve(VERTEX_BLOCK, false, 6, false).expect("room");
    a.memory.silent = true;
    assert!(a.reserve(10, true, 6, true).is_some(), "what is there serves");
    let long = VERTEX_BLOCK - 9;
    let waits = a.memory.waits;
    assert!(a.reserve(long, false, 6, true).is_none());
    let after_timeout = a.take_missed_wait().expect("waited for the requested block");
    assert_eq!(a.take_missed_wait(), None);
    assert!(a.late_grant().is_none());
    // asked once and waited for once, whatever comes, for as long as it is
    // silent
    assert_eq!(a.memory.asked.len(), 1);
    a.end_frame(Instant::now());
    let asked = a.memory.asked.len();
    for _ in 0..3 {
        assert!(a.reserve(long, false, 6, false).is_none());
        assert_eq!(a.take_missed_wait(), None, "a silent block creates no further waits");
        a.end_frame(Instant::now());
    }
    assert_eq!((a.memory.asked.len(), a.memory.waits), (asked, waits + 1));
    a.memory.silent = false;
    a.memory.answers();
    assert!(a.reserve(long, false, 6, true).is_some());
    assert_eq!(a.late_grant(), Some(after_timeout), "only the wait that timed out");
    // it answers again: the blocks that came serve, then one waits again
    while a.memory.waits == waits + 1 {
        a.reserve(long, false, 6, true).expect("a block that comes");
    }
}

#[test]
fn a_late_refusal_cannot_be_mistaken_for_a_grant() {
    let mut a = arena();
    a.reserve(VERTEX_BLOCK, false, 6, false).expect("room");
    a.memory.silent = true;
    // Leave no other stream where the plain mesh can go instead.
    a.reserve(10, true, 6, true).expect("the existing skinned block");
    a.memory.left = Some(0);
    assert!(a.reserve(VERTEX_BLOCK, false, 6, true).is_none());
    assert!(matches!(a.late, LateBlock::Waiting(..)));
    assert!(a.take_missed_wait().is_some());
    a.memory.silent = false;
    a.memory.answers();
    a.listen(Instant::now());
    assert!(a.late_grant().is_none());
    assert!(matches!(a.late, LateBlock::None));
}

#[test]
fn no_place_left_in_the_buffers() {
    let mut a = InPlace::new(Card::default(), 4, 2).expect("memory");
    // two are left: not three side by side, but the others can still come
    assert!(a.reserve(3 * VERTEX_BLOCK, false, 2, false).is_none());
    assert!(!a.refused(Instant::now()));
    let mut meshes = Vec::new();
    while let Some(mesh) = a.reserve(VERTEX_BLOCK, false, 2, false) {
        meshes.push(mesh);
    }
    // the plain block of the start, the one with bones, then two more
    assert_eq!(meshes.len(), 4);
    assert!(a.refused(Instant::now()), "those who wait come for what is free alone");
    a.free(meshes[1]);
    meshes[1] = a.reserve(VERTEX_BLOCK, false, 2, false).expect("the room just freed");
    // three blocks side by side do not exist
    a.free(meshes.remove(2));
    assert!(a.reserve(3 * VERTEX_BLOCK, false, 2, false).is_none());
    // a block goes back: one can be asked for again
    for mesh in meshes {
        a.free(mesh);
    }
    let left = a.end_frame(later(9.0));
    assert!(!left.is_empty());
    assert!(a.refused(later(9.0)), "held until the driver has it back");
    a.went_back(&left);
    a.end_frame(later(9.0));
    assert!(!a.refused(later(9.0)));
}

#[test]
fn no_memory_at_the_start() {
    let card = |left, silent| Card {
        left,
        silent,
        ..Card::default()
    };
    assert!(InPlace::new(card(Some(20 * MB), false), 170, 256).is_none());
    assert!(InPlace::new(card(None, true), 170, 256).is_none());
}

/// The time from one squeeze to the next.
const EVERY_ONE: Duration = Duration::from_millis(1_001);

/// Three blocks of small plain meshes, the last one not full, of which one of
/// eight stays; the next squeeze after [`EVERY_ONE`].
fn half_empty(a: &mut Arena, now: Instant) -> Vec<MeshAlloc> {
    a.without_bones(now);
    // Start with full blocks, even when they will be squeezed at pressure 2.
    let pressure = a.pressure;
    a.set_pressure(pressure.min(1));
    let all: Vec<_> = (0..340).map(|_| a.reserve(4_000, false, 6, false).expect("room")).collect();
    a.set_pressure(pressure);
    let (stay, leave): (Vec<_>, Vec<_>) = all.into_iter().enumerate().partition(|(n, _)| n % 8 == 0);
    leave.into_iter().for_each(|(_, mesh)| a.free(mesh));
    a.squeeze = Squeeze::Rest(now + EVERY_ONE);
    a.frame(now);
    a.listen(now);
    stay.into_iter().map(|(_, mesh)| mesh).collect()
}

fn plain(a: &Arena, n: usize) -> &Open {
    a.vertices.open.iter().filter(|o| o.run.kind == Kind::Plain).nth(n).expect("open")
}

#[test]
fn half_empty_runs_keep_the_pages_in_use_only() {
    let mut a = arena();
    let start = Instant::now();
    a.set_pressure(1);
    let stay = half_empty(&mut a, start);
    let (before, waits) = (a.bytes(), a.memory.waits);
    assert_eq!(before, a.held());
    // while meshes come, the run where the next ones go is left alone; the
    // others give up what they hold for nothing
    let now = start + EVERY_ONE;
    a.came = [Some(now), None, Some(now)];
    a.frame(now);
    let Squeeze::Asked(runs) = &a.squeeze else { panic!("time for one") };
    let mut squeezed: Vec<_> = runs.iter().map(|m| (m.run.kind, m.run.first)).collect();
    squeezed.sort_by_key(|run| run.1);
    let of = |n: usize| (Kind::Plain, stay[n].vertex_offset / VERTEX_BLOCK * UNITS);
    assert_eq!(
        squeezed,
        [of(0), of(20)],
        "the two that were full, not the third one nor the indices"
    );
    assert!(a.held() > before, "there twice meanwhile");
    assert_eq!(a.bytes(), before, "not known yet");
    a.frame(now);
    assert!(matches!(a.squeeze, Squeeze::Over(_)));
    assert_eq!((a.bytes(), a.memory.current), (a.held(), 1));
    a.memory.settle();
    a.frame(now);
    assert_eq!(a.bytes(), a.held());
    let gone = before - a.bytes();
    assert!(gone > 12 * MB, "{} MB less", gone / MB);
    // 64 KB here and there, 96 KB for a mesh
    let (first, wide) = (plain(&a, 0), VERTEX_BLOCK / 8);
    assert!(first.used() > 0 && first.longest < 4_000 && first.longest_empty() > 20_000);
    assert_eq!(first.backed() + bytes_of(&first.holes), 12 * MB);
    assert!(
        first.backed() < 5 * MB,
        "{} KB for {} meshes",
        first.backed() >> 10,
        first.used() / 4_000
    );
    // the small ones still go between those that stay
    let longest = first.longest;
    let small = a.reserve(longest, false, 6, false).expect("a free part of a page");
    assert!(small.vertex_offset < VERTEX_BLOCK);
    // and none where there is no memory
    let next = a.reserve(4_000, false, 6, false).expect("room");
    assert!(next.vertex_offset >= VERTEX_BLOCK && a.available().vertex_span >= wide);
    assert_eq!(a.memory.waits, waits, "at once");
    for mesh in stay.into_iter().chain([small, next]) {
        a.free(mesh);
    }
    assert_eq!(a.used(), (0, 0));
}

#[test]
fn a_squeezed_run_gets_its_memory_again_before_a_new_block_comes() {
    let mut a = arena();
    let start = Instant::now();
    a.set_pressure(2);
    let _stay = half_empty(&mut a, start);
    // (nothing comes any more: all of them are worth it)
    let now = start + ARRIVING + EVERY_ONE;
    a.squeezed_whole(now);
    a.set_pressure(1);
    let (held, runs, waits) = (a.held(), a.memory.given.len(), a.memory.waits);
    assert_eq!(a.bytes(), held);
    let least = a.vertices.open.iter().filter(|o| o.run.kind == Kind::Plain).map(Open::backed).min();
    // one that finds no room now, but would in a run that has its memory again
    let len = plain(&a, 0).longest_empty();
    let mesh = a.reserve(len, false, 6, true).expect("room again");
    assert_eq!((a.memory.waits, a.memory.given.len()), (waits + 1, runs), "no new block");
    assert_eq!(a.bytes(), a.held());
    assert_eq!(
        a.held() - held,
        12 * MB - least.expect("a block"),
        "all of it, for the one that had the least"
    );
    assert_eq!(a.count.again, a.held() - held);
    // a longer one needs a block of its own
    a.reserve(VERTEX_BLOCK, false, 6, true).expect("a new block");
    assert_eq!(a.memory.given.len(), runs + 1);
    a.free(mesh);
}

/// The run with the least left first, and none that kept half of its memory.
#[test]
fn the_one_with_the_least_left_gets_its_memory_again() {
    let mut a = arena();
    let start = Instant::now();
    a.set_pressure(1);
    a.without_bones(start);
    // three blocks in eighths, of which five, two and one stay
    let part = VERTEX_BLOCK / 8;
    let mut block = |stay: usize| {
        let parts: Vec<_> = (0..8).map(|_| a.reserve(part, false, 6, false).expect("room")).collect();
        parts[stay..].to_vec()
    };
    let gone = [5, 2, 1].map(&mut block);
    gone.iter().flatten().for_each(|mesh| a.free(*mesh));
    a.squeezed_whole(start + ARRIVING + EVERY_ONE);
    let backed = |a: &Arena| [0, 1, 2].map(|n| 8 * plain(a, n).backed() / (12 * MB));
    assert_eq!(backed(&a), [5, 2, 1]);
    for then in [[5, 2, 8], [5, 8, 8]] {
        a.reserve(6 * part, false, 6, true).expect("room again");
        assert_eq!(backed(&a), then);
    }
    let runs = a.memory.given.len();
    a.reserve(3 * part, false, 6, true).expect("a new block");
    assert_eq!((backed(&a), a.memory.given.len()), ([5, 8, 8], runs + 1));
}

#[test]
fn a_squeeze_that_the_card_refuses_changes_nothing() {
    let mut a = arena();
    let start = Instant::now();
    a.set_pressure(2);
    let _stay = half_empty(&mut a, start);
    let now = start + ARRIVING + EVERY_ONE;
    let (held, before) = (a.held(), a.available());
    a.memory.left = Some(0);
    a.frame(now);
    assert!(a.available().vertices < before.vertices, "nothing goes to those pages from then on");
    a.frame(now);
    assert_eq!((a.available(), a.held(), a.bytes()), (before, held, held));
    assert!(
        matches!(a.squeeze, Squeeze::Rest(next) if next == now + Duration::from_secs(5)),
        "later"
    );
    assert!(plain(&a, 0).holes.is_empty() && plain(&a, 0).change.is_none());
    // room for the indices and for one run of vertices, not for the others
    a.memory.left = Some(3 * MB);
    let now = now + Duration::from_secs(5);
    a.squeezed_whole(now);
    let squeezed = a.vertices.open.iter().filter(|o| !o.holes.is_empty()).count();
    assert!(squeezed == 1 && a.held() < held, "{squeezed} squeezed");
    assert_eq!(a.bytes(), a.held());
    // refused its memory when it needs it again, that one stays as it is
    a.memory.left = Some(0);
    let one = a.vertices.open.iter().find(|o| !o.holes.is_empty()).expect("just seen");
    let (len, bytes) = (one.longest_empty(), a.bytes());
    assert!(len > a.available().vertex_span);
    assert!(a.reserve(len, false, 6, true).is_none());
    assert_eq!((a.bytes(), a.held()), (bytes, bytes));
    assert!(a.vertices.open.iter().all(|o| o.change.is_none()));
}

#[test]
fn a_run_on_its_way_neither_leaves_nor_fills() {
    let mut a = arena();
    let start = Instant::now();
    a.set_pressure(2);
    let stay = half_empty(&mut a, start);
    let now = start + ARRIVING + EVERY_ONE;
    a.frame(now);
    let Squeeze::Asked(runs) = &a.squeeze else { panic!("time for one") };
    assert!(runs.len() > 1);
    let len = plain(&a, 0).longest_empty();
    stay.into_iter().for_each(|mesh| a.free(mesh));
    // empty for long, but not before both sets are the same again
    let later = now + Duration::from_secs(9);
    let mut left = a.frame(later);
    assert!(left.iter().all(|run| a.vertices.open.iter().all(|o| o.run != *run)));
    assert!(a.vertices.open.iter().any(|o| o.change == Some(Change::Squeeze)));
    assert!(!a.fill(Kind::Plain, len, UNITS), "nor does it get anything");
    a.memory.settle();
    left.extend(a.frame(later));
    assert!(a.vertices.open.iter().chain(&a.indices.open).all(|o| o.used() > 0), "then they do");
    a.went_back(&left);
    a.listen(later);
    assert_eq!((a.bytes(), a.held()), (0, 0));
}

#[test]
fn what_a_frame_copies_is_bounded_and_the_emptiest_come_first() {
    let mut a = arena();
    let start = Instant::now();
    a.set_pressure(1);
    a.without_bones(start);
    // ten blocks, of which one part of ten to nine of ten stays
    let blocks: Vec<Vec<_>> = (0..10)
        .map(|_| {
            (0..8)
                .map(|_| a.reserve(VERTEX_BLOCK / 8, false, 6, false).expect("room"))
                .collect()
        })
        .collect();
    for (n, block) in blocks.iter().enumerate() {
        block[..1 + n % 7].iter().for_each(|mesh| a.free(*mesh));
    }
    let mut now = start + ARRIVING;
    let (mut before, mut last) = (a.held(), u64::MAX);
    for _ in 0..8 {
        now += EVERY_ONE;
        a.frame(now);
        let Squeeze::Asked(runs) = &a.squeeze else { break };
        let copied: u64 = runs.iter().map(|m| bytes_of(&m.kept)).sum();
        assert!(copied <= 32 * MB, "{} MB", copied / MB);
        a.squeezed_whole(now);
        let gain = (before - a.held()) * 1024 / copied;
        assert!(gain <= last, "each gives back less than the one before");
        (before, last) = (a.held(), gain);
    }
    assert_eq!(a.held(), a.bytes());
    assert!(a.held() - a.used_bytes() < PAGE, "the end of the page of the indices");
}

#[test]
fn it_is_for_the_cards_that_are_short_of_memory() {
    assert_eq!([None, Some("1"), Some("0")].map(squeeze::wanted), [Some(1), Some(0), None]);
    let small = [(Some(1), 0, false, false), (Some(1), 1, false, true)];
    let larger = [(Some(1), 0, true, true), (Some(1), 2, true, true)];
    let asked = [(Some(0), 0, false, true), (None, 2, true, false)];
    for (from, pressure, short, squeezes) in [small, larger, asked].concat() {
        let mut a = arena();
        a.squeezes_from = from;
        a.set_pressure(pressure);
        a.set_short(short);
        let start = Instant::now();
        let _stay = half_empty(&mut a, start);
        a.frame(start + ARRIVING + EVERY_ONE);
        assert_eq!(matches!(a.squeeze, Squeeze::Asked(_)), squeezes, "{from:?} at {pressure}, {short}");
    }
}

#[test]
fn the_second_stream_goes_with_the_first() {
    let mut a = arena();
    let start = Instant::now();
    a.set_pressure(2);
    let stay: Vec<_> = (0..8).map(|_| a.reserve(60_000, true, 6, false).expect("room")).collect();
    let (first, rest) = stay.split_first().expect("eight");
    rest[..6].iter().for_each(|mesh| a.free(*mesh));
    a.squeezed_whole(start + ARRIVING + EVERY_ONE);
    let open = a.vertices.open.iter().find(|o| o.run.kind == Kind::Skinned).expect("open");
    let of = |stream| open.holes.iter().filter(|h| h.0 == stream).map(|h| h.2).sum::<u64>();
    // six meshes of 60,000 side by side, less the pages at their ends
    let (vertices, skin) = (of(Stream::Vertices), of(Stream::Skin));
    assert!(vertices > 360_000 * 24 - 2 * PAGE && skin > 360_000 * 12 - 2 * PAGE);
    assert_eq!(
        open.held_len,
        open.run.elements() - open.used() - open.ranges.holes().map(|h| h.1).sum::<u32>()
    );
    for (n, mesh) in [first, &rest[6]].into_iter().enumerate() {
        a.memory.write(n as u32, *mesh, true);
        assert!(a.memory.has(n as u32, *mesh, true));
    }
}

/// Whatever comes and goes, two meshes never share a range, each lies in
/// memory of its kind, where the frames find what was written, and what is
/// counted is what is held.
#[test]
fn any_order_of_arrivals_and_departures() {
    let mut squeezes = 0;
    for seed in 0..90u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut draw = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) % n
        };
        let mut a = InPlace::new(Card::default(), 24, 24).expect("memory");
        if seed % 3 == 0 {
            a.memory.left = Some(90 * MB);
        }
        // (short of memory all along, for one of two)
        let short = seed % 2 == 0;
        if short {
            a.set_pressure(2);
        }
        let mut now = Instant::now();
        let mut live: Vec<(u32, MeshAlloc, bool)> = Vec::new();
        let mut back: Vec<Vec<Run>> = Vec::new();
        for name in 0..900u32 {
            match draw(24) {
                0..=8 => {
                    let long = draw(60) == 0;
                    let vertices = 1 + draw(if long { 1_200_000 } else { 65_536 }) as u32;
                    let skinned = draw(3) == 0;
                    let mesh = a.reserve(vertices, skinned, 3 + draw(300_000) as u32, draw(2) == 0);
                    if let Some(mesh) = mesh {
                        a.memory.write(name, mesh, skinned);
                        live.push((name, mesh, skinned));
                    }
                }
                9..=14 if !live.is_empty() => {
                    let (_, mesh, _) = live.swap_remove(draw(live.len() as u64) as usize);
                    a.free(mesh);
                }
                15 if draw(4) == 0 => live.drain(..).for_each(|(_, mesh, _)| a.free(mesh)),
                16 if !short => a.set_pressure(draw(3) as u8),
                17 => now += Duration::from_millis(draw(9_000)),
                18 if !back.is_empty() => {
                    let runs = back.remove(0);
                    a.went_back(&runs);
                }
                19 | 20 if matches!(a.squeeze, Squeeze::Over(_)) && !a.memory.squeezed.is_empty() => {
                    a.memory.settle();
                    squeezes += 1;
                }
                _ => {
                    now += Duration::from_millis(draw(400));
                    let left = a.end_frame(now);
                    back.push(left);
                    if let Some(parts) = a.go_over() {
                        a.memory.go_over(parts);
                    }
                    if draw(3) > 0 {
                        a.memory.answers();
                    }
                }
            }
            // counted as the meshes that live
            let (v, i) = live.iter().fold((0, 0), |(v, i), (_, m, _)| {
                (v + u64::from(m.vertex_count), i + u64::from(m.index_alloc_len()))
            });
            assert_eq!(a.used(), (v, i), "seed {seed}");
            // each in memory of its own, that was given and not taken back
            let mut ranges: Vec<_> = live.iter().map(|(_, m, _)| (m.vertex_offset, m.vertex_count)).collect();
            ranges.sort_unstable();
            assert!(ranges.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0), "seed {seed}");
            ranges.clear();
            ranges.extend(
                live.iter()
                    .map(|(_, m, _)| (m.index_offset, m.index_alloc_len()))
                    .filter(|&(_, len)| len > 0),
            );
            ranges.sort_unstable();
            assert!(ranges.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0), "padded indices, seed {seed}");
            let gone = |run: &Run| back.iter().flatten().any(|b| b == run);
            for (_, mesh, skinned) in &live {
                for (indices, mut at, len) in [
                    (false, mesh.vertex_offset, mesh.vertex_count),
                    (true, mesh.index_offset, mesh.index_alloc_len()),
                ] {
                    let end = at + len;
                    let mut kind = None;
                    while at < end {
                        let run = a
                            .memory
                            .given
                            .iter()
                            .find(|r| (r.kind == Kind::Indices) == indices && r.start() <= at && at < r.start() + r.elements())
                            .unwrap_or_else(|| panic!("seed {seed}: a mesh with no memory"));
                        assert!(indices || !skinned || run.kind == Kind::Skinned, "seed {seed}");
                        assert_eq!(*kind.get_or_insert(run.kind), run.kind, "seed {seed}: mixed streams");
                        assert!(!gone(run), "seed {seed}: on its way back to the driver");
                        at = run.start() + run.elements();
                    }
                }
            }
            // and still has what was written
            if name % 4 == 0 {
                let lost = live.iter().find(|&&(name, mesh, skinned)| !a.memory.has(name, mesh, skinned));
                assert!(lost.is_none(), "seed {seed}, step {name}: {lost:?} is lost");
            }
        }
        // all said and done, the count is right
        for runs in back.drain(..) {
            a.went_back(&runs);
        }
        a.memory.answers();
        a.listen(now);
        if matches!(a.squeeze, Squeeze::Ready(_)) {
            let parts = a.go_over().expect("ready");
            a.memory.go_over(parts);
        }
        if matches!(a.squeeze, Squeeze::Over(_)) {
            a.memory.settle();
        }
        a.listen(now);
        assert_eq!(a.bytes(), a.held(), "seed {seed}");
        let all = |f: fn(&Open) -> u64| a.vertices.open.iter().chain(&a.indices.open).map(f).sum::<u64>();
        assert_eq!(all(Open::backed), a.held(), "seed {seed}");
    }
    assert!(squeezes > 300, "{squeezes} squeezes");
}
