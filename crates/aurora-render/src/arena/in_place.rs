//! The ranges of the geometry arena where its memory grows in place
//! (geometry_memory.rs): buffers as large as they may ever be, whose memory
//! comes and goes by blocks. What is drawn never moves and nothing is copied,
//! so a growth holds no frame; and what a region no longer needs goes back to
//! the driver a few seconds after it was left.
//!
//! The meshes that fill the second stream of the vertices (those with bones,
//! and the terrain, whose frames lie there) have blocks of their own. The
//! others have no memory in that stream: a third of what a vertex takes.
//!
//! A long mesh gets several blocks at once. Where memory is short, runs
//! can be smaller than a block so even a full card can give some back
//! without a copy. A mesh may span a run and its neighbour:
//! the addresses are contiguous even when their backing memory is not.
//! Each run keeps its own ranges and can give back its empty pages (squeeze.rs).

use super::{MeshAlloc, MeshSpace, RangeAllocator, SKIN_SIZE, VERTEX_SIZE};
use crate::gpu_alloc::Backoff;
use squeeze::{Count, Squeeze, Squeezed};
use std::time::{Duration, Instant};

pub(crate) mod squeeze;

/// Vertices in a block: 12 MB, and 6 more in the second stream.
pub(crate) const VERTEX_BLOCK: u32 = 1 << 19;
/// Indices in a block: 8 MB.
pub(crate) const INDEX_BLOCK: u32 = 1 << 22;
/// The finest division that leaves whole pages in every stream. One
/// unit of the 6 MiB second stream covers three 64 KiB pages.
const UNITS: u32 = 32;
/// Under pressure a quarter comes at a time (3, 4.5 or 2 MiB). For a
/// mesh already waiting, a few runs per buffer can be smaller still.
/// They can empty even when no whole quarter does, leaving the driver
/// room for the first copy of a squeeze.
const QUARTER: u32 = UNITS / 4;
const FINE_RUNS: usize = 8;
/// Limit the extra Vulkan allocations. A run can own two allocations
/// after a refill, and the renderer also needs room for other buffers.
const SMALL_RUNS: usize = 384;
/// The memory of a buffer comes by pages of this size at most on the cards
/// that have it (what Vulkan's standard sparse blocks take): a block is a
/// whole number of them in each buffer.
pub(crate) const PAGE: u64 = 64 << 10;

/// How long a mesh that can come back later waits for a block: 3 ms are
/// enough on the two cards measured (GTX 660, RTX 3090), 16 on one that is
/// nearly full.
const SHORT_WAIT: Duration = Duration::from_millis(50);
/// The same for one that would not be drawn at all: a refusal is answered at
/// once, only a driver that hangs takes that long.
const LONG_WAIT: Duration = Duration::from_secs(1);
/// A block where nothing lies any more leaves after this long, and sooner
/// where video memory is short.
const EMPTY: Duration = Duration::from_secs(5);
const EMPTY_WHEN_SHORT: Duration = Duration::from_secs(1);
/// Meshes of a kind are arriving: the last one came less than this ago.
const ARRIVING: Duration = Duration::from_secs(2);

/// AURORA_PROFILE: how often the log says what the blocks hold, and the sizes
/// that it counts the free parts by: a block, its half and so on.
const TELL: Duration = Duration::from_secs(10);
const PIECES: usize = 8;

/// What lies in a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// Vertices with nothing in the second stream.
    Plain,
    /// Vertices with their second stream.
    Skinned,
    Indices,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Plain, Kind::Skinned, Kind::Indices];

    /// Elements in one block.
    pub fn block(self) -> u32 {
        match self {
            Kind::Plain | Kind::Skinned => VERTEX_BLOCK,
            Kind::Indices => INDEX_BLOCK,
        }
    }

    fn unit(self) -> u32 {
        self.block() / UNITS
    }

    /// The buffers where it lies.
    fn streams(self) -> &'static [Stream] {
        match self {
            Kind::Plain => &[Stream::Vertices],
            Kind::Skinned => &[Stream::Vertices, Stream::Skin],
            Kind::Indices => &[Stream::Indices],
        }
    }

    /// Bytes that one element takes, in all its streams.
    fn element(self) -> u64 {
        self.streams().iter().map(|stream| stream.element()).sum()
    }
}

/// The buffers that the blocks lie in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stream {
    Vertices,
    /// The second stream of the vertices.
    Skin,
    Indices,
}

impl Stream {
    /// Bytes that one element takes there.
    fn element(self) -> u64 {
        match self {
            Stream::Vertices => VERTEX_SIZE,
            Stream::Skin => SKIN_SIZE,
            Stream::Indices => 2,
        }
    }
}

/// A part of a buffer: from which byte, and how many.
pub(crate) type Part = (Stream, u64, u64);

pub(crate) fn bytes_of(parts: &[Part]) -> u64 {
    parts.iter().map(|&(_, _, len)| len).sum()
}

/// A contiguous range that comes and goes together. Its size may vary,
/// but the units of its address stay the same as the pressure changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Run {
    pub kind: Kind,
    /// The first unit, counted from the start of the buffers.
    pub first: u32,
    pub units: u32,
}

impl Run {
    /// Its memory, in all the streams of its kind.
    pub fn bytes(self) -> u64 {
        u64::from(self.elements()) * self.kind.element()
    }

    /// Where its memory lies, buffer by buffer.
    pub fn parts(self) -> impl Iterator<Item = Part> {
        let (first, len) = (u64::from(self.start()), u64::from(self.elements()));
        let part = move |stream: &Stream| (*stream, first * stream.element(), len * stream.element());
        self.kind.streams().iter().map(part)
    }

    /// The first element.
    fn start(self) -> u32 {
        self.first * self.kind.unit()
    }

    fn elements(self) -> u32 {
        self.units * self.kind.unit()
    }
}

/// What becomes of a run.
#[derive(Debug)]
pub(crate) enum Answer {
    /// Its memory is there, all of it.
    Open(Run),
    /// The driver gives none, or no more than it had, and why.
    Refused(Run, String),
    /// Its memory went back to the driver: so many bytes.
    Gone(Run, u64),
    /// Of the runs to squeeze, those that have memory of their size behind the
    /// buffers that no frame uses.
    Squeezed(Vec<Run>),
    /// They have it behind the others too, and nothing else any more.
    Settled,
}

/// Who gives the blocks their memory; another one stands in for it in the
/// tests. Nothing here waits, but for [`Self::hear`].
pub(crate) trait Memory {
    /// Memory for this run.
    fn ask(&mut self, run: Run);
    /// Memory again behind these parts of it.
    fn fill(&mut self, run: Run, holes: Vec<Part>);
    /// Memory of their size for these runs, behind the buffers that no frame
    /// uses.
    fn squeeze(&mut self, runs: Vec<Squeezed>);
    /// The next answer, waited for that long at most.
    fn hear(&mut self, within: Duration) -> Option<Answer>;
}

/// What the driver is doing with the memory of an open run, that nothing else
/// may change meanwhile.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Squeeze,
    /// It gets again what a squeeze took.
    Fill,
}

/// A run with its memory, and what lies in it.
struct Open {
    run: Run,
    /// Free where a mesh can go: where there is memory.
    ranges: RangeAllocator,
    /// The longest range free, kept here: every mesh looks at every run.
    longest: u32,
    empty_since: Option<Instant>,
    /// Its pages that have no memory (squeeze.rs), and the elements that touch
    /// them, taken in `ranges` with nothing in them.
    holes: Vec<Part>,
    held: Vec<(u32, u32)>,
    held_len: u32,
    change: Option<Change>,
}

impl Open {
    fn new(run: Run, now: Instant) -> Self {
        Open {
            run,
            ranges: RangeAllocator::new(run.elements()),
            longest: run.elements(),
            empty_since: Some(now),
            holes: Vec::new(),
            held: Vec::new(),
            held_len: 0,
            change: None,
        }
    }

    /// What counts as room for the meshes to come: the few vertices left at
    /// the end of a block would only hide that the next one is needed.
    fn room(&self) -> u32 {
        let longest = if self.change == Some(Change::Fill) {
            self.longest_empty()
        } else {
            self.longest
        };
        if longest >= self.run.kind.block() / 8 { longest } else { 0 }
    }
}

/// The blocks of the vertices, or those of the indices.
struct Space {
    /// Virtual addresses reserved by runs that are pending, open or on
    /// their way back to the driver. Index the gaps as we do for meshes.
    addresses: RangeAllocator,
    /// Runs smaller than a block, and those smaller than a quarter.
    /// Both include pending requests and runs on their way back.
    small: usize,
    fine: usize,
    /// In their order in the buffers.
    open: Vec<Open>,
    asked: Vec<Run>,
}

impl Space {
    fn new(blocks: u32) -> Self {
        Space {
            addresses: RangeAllocator::new(blocks * UNITS),
            small: 0,
            fine: 0,
            open: Vec::new(),
            asked: Vec::new(),
        }
    }

    /// The free tail and the span it makes with the next head. Both
    /// runs must cover the same streams at consecutive addresses. Only
    /// real ranges count, never a page out for a squeeze.
    fn joined(a: &Open, b: &Open, need: u32) -> Option<(u32, u32)> {
        if a.longest == 0
            || b.longest == 0
            || a.longest + b.longest < need
            || a.run.kind != b.run.kind
            || a.run.first + a.run.units != b.run.first
        {
            return None;
        }
        let tail = a.ranges.free_tail();
        if tail == 0 {
            return None;
        }
        let span = (tail + b.ranges.free.get(&0)?).min(a.run.kind.block());
        (span >= need).then_some((tail, span))
    }

    /// A retry should not evict a mesh for a face that fits across a join.
    fn available(&self, pack: bool) -> (u32, u32) {
        let (mut free, mut longest) = (0, 0);
        let mut previous: Option<&Open> = None;
        for open in &self.open {
            free += open.run.elements() - open.ranges.used();
            longest = longest.max(open.longest);
            if pack
                && open.longest > 0
                && let Some(a) = previous
                && let Some((_, span)) = Self::joined(a, open, longest + 1)
            {
                longest = span;
            }
            previous = Some(open);
        }
        (free, longest)
    }

    /// The lowest room available, including a tail that joins the
    /// next run when packing. Look for both in a single walk.
    fn take(&mut self, kind: Kind, len: u32, pack: bool) -> Option<u32> {
        let join = pack && len <= kind.block();
        let (i, tail) = self.open.iter().enumerate().find_map(|(i, a)| {
            if a.longest == 0 || a.run.kind != kind {
                return None;
            }
            if a.longest >= len {
                return Some((i, 0));
            }
            if !join {
                return None;
            }
            let (tail, _) = Self::joined(a, self.open.get(i + 1)?, len)?;
            Some((i, tail))
        })?;
        if tail == 0 {
            let open = &mut self.open[i];
            let at = open.ranges.alloc(len)?;
            open.longest = open.ranges.largest();
            open.empty_since = None;
            return Some(open.run.start() + at);
        }
        let [a, b] = &mut self.open[i..=i + 1] else { unreachable!() };
        a.ranges.take_at(a.run.elements() - tail, tail);
        b.ranges.take_at(0, len - tail);
        a.longest = a.ranges.largest();
        b.longest = b.ranges.largest();
        a.empty_since = None;
        b.empty_since = None;
        Some(b.run.start() - tail)
    }

    /// What lay there is freed; its kind.
    fn give(&mut self, offset: u32, len: u32, now: Instant) -> Option<Kind> {
        let after = self.open.partition_point(|o| o.run.start() <= offset);
        let first = after.checked_sub(1)?;
        let kind = self.open[first].run.kind;
        let mut start = offset;
        let end = offset + len;
        for open in &mut self.open[first..] {
            debug_assert_eq!(kind, open.run.kind);
            let stop = end.min(open.run.start() + open.run.elements());
            open.ranges.free(start - open.run.start(), stop - start);
            open.longest = open.ranges.largest();
            if open.used() == 0 {
                open.empty_since = Some(now);
            }
            if stop == end {
                return Some(kind);
            }
            start = stop;
        }
        unreachable!("a mesh always has its runs")
    }

    fn find(&mut self, run: Run) -> Option<&mut Open> {
        let found = self.open.iter_mut().find(|o| o.run == run);
        debug_assert!(found.is_some(), "{run:?} is not open");
        found
    }

    /// Whether room for that many elements side by side is on its way.
    fn coming(&self, kind: Kind, len: u32) -> Option<Run> {
        self.asked
            .iter()
            .copied()
            .find(|r| r.kind == kind && r.elements() >= len)
            .or_else(|| {
                self.open
                    .iter()
                    .find(|o| o.run.kind == kind && o.change == Some(Change::Fill) && o.longest_empty() >= len)
                    .map(|o| o.run)
            })
    }

    /// The lowest place for that many units side by side, starting at
    /// a preferred address. Gaps in this virtual space cost no memory.
    fn place_from(&self, start: u32, units: u32) -> Option<u32> {
        self.addresses.holes().find_map(|(first, len)| {
            let at = start.max(first);
            (at + units <= first + len).then_some(at)
        })
    }

    /// This run is no longer waited for; whether it was.
    fn answered(&mut self, run: Run) -> bool {
        let asked = self.asked.len();
        self.asked.retain(|&asked| asked != run);
        self.asked.len() < asked
    }

    fn mark(&mut self, run: Run, taken: bool) {
        if taken {
            self.addresses.take_at(run.first, run.units);
        } else {
            self.addresses.free(run.first, run.units);
        }
        let count = |n: usize| if taken { n + 1 } else { n - 1 };
        if run.units < UNITS {
            self.small = count(self.small);
        }
        if run.units < QUARTER {
            self.fine = count(self.fine);
        }
    }

    /// Elements that the meshes of a kind can still take, those of the runs
    /// asked for included.
    fn room(&self, kind: Kind) -> u64 {
        let open = self.open.iter().filter(|o| o.run.kind == kind).map(|o| u64::from(o.room()));
        let asked = self.asked.iter().filter(|r| r.kind == kind).map(|r| u64::from(r.elements()));
        open.chain(asked).sum()
    }
}

/// Only an answer to the growth that ran past a streamed upload's
/// deadline can bring a retry forward. A refusal invalidates both ends.
#[derive(Default)]
enum LateBlock {
    #[default]
    None,
    Waiting(Run, Instant),
    Opened(Instant),
}

/// The ranges of an arena that grows in place.
pub(super) struct InPlace<M> {
    pub(super) memory: M,
    vertices: Space,
    indices: Space,
    /// Elements that lie in the blocks of each kind.
    used: [u64; 3],
    /// When the last mesh of each kind came.
    came: [Option<Instant>; 3],
    /// Bytes of memory held.
    bytes: u64,
    /// Those that came since [`Self::take_grown`].
    grown: u64,
    /// As told, and as it counts ([`Self::pressure`]).
    pressure: u8,
    short: bool,
    /// The driver gave no memory: when to ask again.
    backoff: Backoff,
    /// The last refusal or the first grant after it. Keep
    /// growth small across streams even when one has already succeeded.
    recovery_since: Option<Instant>,
    /// Someone waited for it in vain: nobody does again until it has
    /// answered, or each mesh of a frame would in its turn.
    silent: bool,
    late: LateBlock,
    /// An expired wait of the last failed face, taken by its caller.
    missed: Option<Instant>,
    /// No place was found for a block: said once.
    full: bool,
    squeeze: Squeeze,
    squeezed_at: Instant,
    /// A large squeeze could not start. Return even empty runs kept
    /// ahead of arrivals until the driver has room for a copy.
    release_ahead: bool,
    /// The pressure from which on runs are squeezed; None for never.
    squeezes_from: Option<u8>,
    /// The last [`Self::tell`], and what was squeezed since.
    told: Option<Instant>,
    count: Count,
}

impl<M: Memory> InPlace<M> {
    /// With one block of each kind. None when the memory does not come: the
    /// arena then grows by copies.
    pub fn new(memory: M, vertex_blocks: u32, index_blocks: u32) -> Option<Self> {
        let now = Instant::now();
        let mut new = InPlace {
            memory,
            vertices: Space::new(vertex_blocks),
            indices: Space::new(index_blocks),
            used: [0; 3],
            came: [None; 3],
            bytes: 0,
            grown: 0,
            pressure: 0,
            short: false,
            backoff: Backoff::default(),
            recovery_since: None,
            silent: false,
            late: LateBlock::None,
            missed: None,
            full: false,
            squeeze: Squeeze::Rest(now),
            squeezed_at: now,
            release_ahead: false,
            squeezes_from: squeeze::wanted(std::env::var("AURORA_GEOMETRY_SQUEEZE").ok().as_deref()),
            told: None,
            count: Count::default(),
        };
        for kind in Kind::ALL {
            if !new.ask(kind, 1, now) {
                return None;
            }
        }
        for _ in Kind::ALL {
            match new.memory.hear(2 * LONG_WAIT)? {
                Answer::Refused(..) => return None,
                answer => new.told(answer, now),
            }
        }
        Some(new)
    }

    fn of(&self, kind: Kind) -> &Space {
        match kind {
            Kind::Plain | Kind::Skinned => &self.vertices,
            Kind::Indices => &self.indices,
        }
    }

    fn space(&mut self, kind: Kind) -> &mut Space {
        match kind {
            Kind::Plain | Kind::Skinned => &mut self.vertices,
            Kind::Indices => &mut self.indices,
        }
    }

    /// As [`super::GeometryArena::set_pressure`].
    pub fn set_pressure(&mut self, pressure: u8) {
        self.pressure = pressure;
    }

    /// As [`super::GeometryArena::set_short`].
    pub fn set_short(&mut self, short: bool) {
        self.short = short;
    }

    fn pressure(&self) -> u8 {
        self.pressure.max(u8::from(self.short))
    }

    /// Bytes of video memory held.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn take_grown(&mut self) -> u64 {
        std::mem::take(&mut self.grown)
    }

    /// Vertices and indices in use.
    pub fn used(&self) -> (u64, u64) {
        let [plain, skinned, indices] = self.used;
        (plain + skinned, indices)
    }

    /// Bytes in use, the second stream counted where there is one.
    pub fn used_bytes(&self) -> u64 {
        Kind::ALL.iter().zip(self.used).map(|(kind, used)| kind.element() * used).sum()
    }

    /// Bytes where nothing lies, by whole blocks, by halves of one, by quarters
    /// and so on: what the driver would get back from blocks of that size, the
    /// meshes left where they are.
    fn empty_pieces(&self) -> [u64; PIECES] {
        std::array::from_fn(|n| {
            let empty = |open: &Open| {
                let piece = open.run.kind.block() >> n;
                let whole = |(at, len): (u32, u32)| ((at + len) / piece).saturating_sub(at.div_ceil(piece));
                let pieces: u32 = open.ranges.holes().map(whole).sum();
                u64::from(pieces) * u64::from(piece) * open.run.kind.element()
            };
            self.vertices.open.iter().chain(&self.indices.open).map(empty).sum()
        })
    }

    /// What the blocks hold, for the log, now and then.
    pub fn tell(&mut self, now: Instant) -> Option<String> {
        if self.told.is_some_and(|at| now.saturating_duration_since(at) < TELL) {
            return None;
        }
        self.told = Some(now);
        let mb = |bytes: u64| bytes >> 20;
        let empty = self.empty_pieces().map(|bytes| mb(bytes).to_string()).join(" ");
        let squeezed = std::mem::take(&mut self.count);
        Some(format!(
            "{} MB, {} used, empty by whole blocks, halves and so on to 1/{}: {empty}; squeezed {} times since, {} MB to {}, {} given again, {} stalled, {} MB returned empty",
            mb(self.bytes()),
            mb(self.used_bytes()),
            1 << (PIECES - 1),
            squeezed.times,
            mb(squeezed.from),
            mb(squeezed.to),
            mb(squeezed.again),
            squeezed.stalled,
            mb(squeezed.returned)
        ))
    }

    /// Vertices and indices that have memory.
    pub fn capacity(&self) -> (u32, u32) {
        let of = |space: &Space| space.open.iter().map(|o| o.run.elements() - o.ranges.used() + o.used()).sum();
        (of(&self.vertices), of(&self.indices))
    }

    /// What is free in the blocks that have their memory, whatever the kind:
    /// more than one mesh may find there, never less.
    pub fn available(&self) -> MeshSpace {
        let pack = self.pressure() > 0;
        let (vertices, vertex_span) = self.vertices.available(pack);
        let (indices, index_span) = self.indices.available(pack);
        MeshSpace {
            vertices,
            indices,
            vertex_span,
            index_span,
        }
    }

    /// Nothing more than [`Self::available`] for now: a refusal is being
    /// waited out, or one of the buffers has no block left. What waits for
    /// room would otherwise be prepared over and over for nothing.
    pub fn refused(&self, now: Instant) -> bool {
        let left = |space: &Space| space.addresses.largest() >= self.minimum(space, false) || space.open.iter().any(Open::refillable);
        !(self.backoff.ready(now) && left(&self.vertices) && left(&self.indices))
    }

    /// A refusal may still be in the answers. Read it before checking
    /// that no newer failure followed the release.
    pub(super) fn targets_returned(&mut self, now: Instant, current: impl FnOnce() -> bool) -> bool {
        self.listen(now);
        // A grant of indices can already have cleared a vertex delay.
        self.recovering(now) && current() && (!self.backoff.waiting() || self.backoff.advance_first(now))
    }

    pub fn take_missed_wait(&mut self) -> Option<Instant> {
        self.missed.take()
    }

    pub fn late_grant(&self) -> Option<Instant> {
        if let LateBlock::Opened(start) = self.late {
            Some(start)
        } else {
            None
        }
    }

    /// Ranges for a mesh of `vertices`, that fills the second stream or not,
    /// and of `indices`. `retryable`: the caller can come back with it.
    pub fn reserve(&mut self, vertices: u32, skinned: bool, indices: u32, retryable: bool) -> Option<MeshAlloc> {
        self.missed = None;
        let now = Instant::now();
        self.listen(now);
        let kind = if skinned { Kind::Skinned } else { Kind::Plain };
        let padded = (indices + 1) & !1;
        let vertex_offset = self.take(kind, vertices, retryable, now)?;
        let Some(index_offset) = self.take(Kind::Indices, padded, retryable, now) else {
            self.give(kind, vertex_offset, vertices, now);
            return None;
        };
        Some(MeshAlloc {
            vertex_offset,
            vertex_count: vertices,
            index_offset,
            index_count: indices,
        })
    }

    pub fn free(&mut self, m: MeshAlloc) {
        let now = Instant::now();
        self.give(Kind::Plain, m.vertex_offset, m.vertex_count, now);
        self.give(Kind::Indices, m.index_offset, m.index_alloc_len(), now);
    }

    /// (`kind` only says which buffers: the block knows what it holds)
    fn give(&mut self, kind: Kind, offset: u32, len: u32, now: Instant) {
        if len > 0
            && let Some(kind) = self.space(kind).give(offset, len, now)
        {
            self.used[kind as usize] -= u64::from(len);
        }
    }

    fn take(&mut self, kind: Kind, len: u32, retryable: bool, now: Instant) -> Option<u32> {
        if len == 0 {
            return Some(0);
        }
        self.came[kind as usize] = Some(now);
        let pack = self.pressure() > 0;
        let beside = |a: &mut Self| {
            let at = (kind == Kind::Plain).then(|| a.vertices.take(Kind::Skinned, len, pack));
            at.flatten().map(|at| (Kind::Skinned, at))
        };
        let mut found = self.space(kind).take(kind, len, pack).map(|at| (kind, at));
        // A plain mesh can use room in a skinned block. In that case
        // its own block is only for the meshes that follow. It must not
        // spend the first growth attempt after a refusal.
        if found.is_none() && kind == Kind::Plain {
            found = beside(self);
            if found.is_some() && self.prefetch_ready(now) && self.of(kind).coming(kind, len).is_none() {
                self.ask(kind, len, now);
            }
        }
        if found.is_none() {
            let until = now + if retryable { SHORT_WAIT } else { LONG_WAIT };
            found = self.wait_for(kind, len, until, retryable).map(|at| (kind, at));
        }
        // (one with a second stream may have come meanwhile)
        let (kind, at) = found.or_else(|| beside(self))?;
        // Taking a second stream after timing out is still a success.
        self.missed = None;
        self.used[kind as usize] += u64::from(len);
        Some(at)
    }

    /// No block has the room: one comes, or as many as it takes.
    fn wait_for(&mut self, kind: Kind, len: u32, until: Instant, retryable: bool) -> Option<u32> {
        loop {
            let now = Instant::now();
            if self.of(kind).coming(kind, len).is_none() && !self.ask(kind, len, now) {
                return None;
            }
            let within = if self.silent {
                Duration::ZERO
            } else {
                until.saturating_duration_since(now)
            };
            let Some(answer) = self.memory.hear(within) else {
                if retryable
                    && !within.is_zero()
                    && let Some(run) = self.of(kind).coming(kind, len)
                {
                    let timeout = Instant::now();
                    self.missed = Some(timeout);
                    self.late = LateBlock::Waiting(run, timeout);
                }
                self.silent = true;
                return None;
            };
            self.told(answer, now);
            let pack = self.pressure() > 0;
            if let Some(at) = self.space(kind).take(kind, len, pack) {
                return Some(at);
            }
        }
    }

    /// Smallest grant allowed even in the last gap in a buffer. An
    /// advance request must leave space large enough to count as room.
    fn minimum(&self, space: &Space, ahead: bool) -> u32 {
        if self.vertices.small + self.indices.small >= SMALL_RUNS {
            UNITS
        } else if ahead || space.fine >= FINE_RUNS {
            QUARTER
        } else {
            1
        }
    }

    /// Ask for that many elements together, or a run ahead when len is zero.
    /// Keep a full block as the normal increment. The smaller increments
    /// change only new runs, never the addresses of meshes already drawn.
    fn ask(&mut self, kind: Kind, len: u32, now: Instant) -> bool {
        if !self.backoff.ready(now) {
            return false;
        }
        let space = self.of(kind);
        let minimum = self.minimum(space, len == 0);
        // A refusal is more recent than the pressure estimate. Keep
        // growth small throughout the first retries, even when a grant
        // to the other stream has already cleared the delay.
        let retry = len != 0 && !self.prefetch_ready(now);
        let step = if retry || self.pressure() >= 2 { minimum } else { UNITS };
        let need = len.div_ceil(kind.unit()).max(minimum);
        let units = need.next_multiple_of(step);
        // Interleaving plain and skinned runs prevents both from using
        // their neighbours' tails. On a tight card start new plain runs
        // halfway up the address space, still letting either use it all.
        let high = kind == Kind::Plain && self.pressure() > 0;
        let place = |units| {
            let middle = space.addresses.capacity() / (2 * UNITS) * UNITS;
            let preferred = high.then(|| space.place_from(middle, units)).flatten();
            preferred
                .or_else(|| space.place_from(0, units))
                .map(|first| Run { kind, first, units })
        };
        // A return to full blocks can leave only shorter gaps between runs.
        let run = place(units).or_else(|| if need < units { place(need) } else { None });
        let limit = run.map_or(if len == 0 { step } else { UNITS }, |r| r.units);
        if self.fill(kind, len, limit) {
            return true;
        }
        let Some(run) = run else {
            if !std::mem::replace(&mut self.full, true) {
                log::warn!(
                    "geometry memory: no place left at {} MB, in the largest buffers of this GPU: the meshes that do not fit wait",
                    self.bytes >> 20
                );
            }
            return false;
        };
        let space = self.space(kind);
        space.mark(run, true);
        space.asked.push(run);
        self.memory.ask(run);
        true
    }

    fn listen(&mut self, now: Instant) {
        while let Some(answer) = self.memory.hear(Duration::ZERO) {
            self.told(answer, now);
        }
    }

    fn told(&mut self, answer: Answer, now: Instant) {
        self.silent = false;
        match answer {
            Answer::Open(run) => {
                if let LateBlock::Waiting(expected, since) = self.late
                    && run == expected
                {
                    self.late = LateBlock::Opened(since);
                }
                // The two streams can arrive on opposite sides of the
                // retry deadline. Protect both from the first grant,
                // without extending the interval on every success.
                if self.backoff.waiting() {
                    self.recovery_since = Some(now);
                }
                self.backoff.succeeded();
                let more = if self.space(run.kind).answered(run) {
                    let space = self.space(run.kind);
                    let at = space.open.partition_point(|o| o.run.first < run.first);
                    space.open.insert(at, Open::new(run, now));
                    run.bytes()
                } else {
                    let again = self.filled(run, true);
                    self.count.again += again;
                    again
                };
                self.bytes += more;
                self.grown += more;
                log::debug!("geometry memory: {} MB, {} of them more in {run:?}", self.bytes >> 20, more >> 20);
            }
            Answer::Refused(run, why) => {
                self.late = LateBlock::None;
                self.recovery_since = Some(now);
                if self.space(run.kind).answered(run) {
                    self.space(run.kind).mark(run, false);
                } else {
                    self.filled(run, false);
                }
                if !self.backoff.waiting() {
                    log::warn!(
                        "geometry memory could not grow past {} MB ({why}): the meshes that do not fit wait",
                        self.bytes >> 20
                    );
                }
                // (once for all those asked for together)
                if self.backoff.ready(now) {
                    self.backoff.failed(now);
                }
            }
            Answer::Gone(run, bytes) => {
                self.bytes -= bytes;
                self.count.returned += bytes;
                self.space(run.kind).mark(run, false);
                // A failed squeeze may now have room for its first copy.
                self.room_returned(now);
                log::debug!("geometry memory: {} MB, {run:?} given back", self.bytes >> 20);
            }
            Answer::Squeezed(runs) => self.squeezed(&runs, now),
            Answer::Settled => self.settled(now),
        }
    }

    fn arriving(&self, kind: Kind, now: Instant) -> bool {
        self.came[kind as usize].is_some_and(|at| now.saturating_duration_since(at) < ARRIVING)
    }

    /// The room kept ahead of the meshes while they arrive, so that none
    /// waits for its block.
    fn ahead(&self, kind: Kind) -> u64 {
        let block = u64::from(kind.block());
        match self.pressure() {
            0 => 2 * block,
            1 => block,
            _ if self.release_ahead => 0,
            // A full face and part of the next. With quarter blocks
            // asking only at the last face makes uploads wait more often.
            _ => 3 * block / 16,
        }
    }

    fn recovering(&self, now: Instant) -> bool {
        self.recovery_since
            .is_some_and(|at| now.saturating_duration_since(at) < Backoff::FIRST)
    }

    /// Pressure readings can lag behind a refusal. Leave the first
    /// retry interval to meshes even if the card looks empty or a small
    /// request (often just indices) succeeded in the meantime.
    fn prefetch_ready(&self, now: Instant) -> bool {
        !self.backoff.waiting() && !self.recovering(now)
    }

    /// Once a frame, its meshes placed: the blocks that those to come will
    /// need are asked for, and the runs where nothing lies any more leave.
    /// Their memory may only go back once the GPU is through with this frame:
    /// the caller sees to it. Then to [`Self::go_over`].
    pub fn end_frame(&mut self, now: Instant) -> Vec<Run> {
        self.listen(now);
        let mut left = Vec::new();
        for kind in Kind::ALL {
            let arriving = self.arriving(kind, now);
            let ahead = self.ahead(kind);
            let prefetch = arriving && ahead != 0 && self.prefetch_ready(now);
            while prefetch && self.space(kind).room(kind) < ahead && self.ask(kind, 0, now) {}
            let keep = match self.pressure() {
                _ if arriving => ahead,
                0 => u64::from(kind.block()),
                _ => 0,
            };
            self.leave(kind, keep, now, &mut left);
        }
        self.squeeze(now);
        left
    }

    /// The runs of a kind empty for long enough, as long as `keep` elements
    /// stay free without them. The highest first: what stays gathers in the
    /// lowest.
    fn leave(&mut self, kind: Kind, keep: u64, now: Instant, left: &mut Vec<Run>) {
        let long = if self.pressure() >= 2 { EMPTY_WHEN_SHORT } else { EMPTY };
        let space = self.space(kind);
        let mut room = None;
        for n in (0..space.open.len()).rev() {
            let open = &space.open[n];
            let empty = open.empty_since.is_some_and(|at| now.saturating_duration_since(at) >= long);
            if open.run.kind != kind || !empty || open.change.is_some() {
                continue;
            }
            if keep != 0 && open.room() != 0 {
                let available = room.get_or_insert_with(|| space.room(kind));
                let after = *available - u64::from(open.room());
                if after < keep {
                    // A smaller empty run may still be returned.
                    continue;
                }
                *available = after;
            }
            left.push(space.open.remove(n).run);
        }
    }
}

#[cfg(test)]
mod tests;
