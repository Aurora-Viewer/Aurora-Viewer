// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/lltexturefetch.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! A texture goes from the network to the staging memory without waiting for
//! a frame: its reply is handed to a worker as its last byte arrives, which
//! joins it to what was held, reads its size, chooses the level that its size
//! on screen asks and decodes it. The frame is told, and only has the copy to
//! the card left to record.
//!
//! A texture that waits is shown from what has come of it, by a provisional
//! picture (texture_early.rs): of the part that is there of a reply that
//! takes its time (`Shop::grows`), or of what was held when the rest is late
//! (`Shop::show_held`). So is one that already shows a coarser one, when a
//! worker has nothing else to do.

use super::*;
use crate::scene::decode_queue::{Next, Reach};
use crate::scene::jobs::CommonWork;
use aurora_net::{Growing, Tap};
use crossbeam_channel::{Receiver, Sender};
use std::sync::OnceLock;
use std::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64};

/// A picture is made of a reply on its way when the rest of it takes longer
/// than this to come, in seconds: to be made, then seen a few frames.
const SEEN: f32 = 0.1;

/// The pace of a reply is known after this time. Until then, that of the
/// ones before it.
const SURE: Duration = Duration::from_millis(50);

/// What is asked for is late after this time: then what is held is shown. On
/// the grid three replies in four take less than 40 ms, and those that have
/// not come after 150 take 200 ms more.
pub(super) const LATE: Duration = Duration::from_millis(150);

/// A worker with blocks in hand does them before it reads a record on a disk
/// that takes longer than this for one, in seconds: a hard disk.
const SLOW: f32 = 0.001;

/// Bytes after which such a reply is looked at again, at least (else a
/// quarter of what has come).
const LOOK_EVERY: usize = 2048;

/// How a texture is seen, for the workers: `settle` keeps it up to date.
pub(super) struct View {
    /// Pixels it covers on screen, and those that decide its rank (`f32`).
    px: AtomicU32,
    rank: AtomicU32,
    /// `Entry::limit`, 0 for none.
    limit: AtomicU32,
    want: AtomicU8,
    /// The picture on the card (`Picture::to_word`).
    shown: AtomicU64,
    /// The frame does not want a decode, or one is under way. (Not one of a
    /// reply on its way: `Way::under_way` knows it sooner.)
    busy: AtomicBool,
    /// `Entry::ahead`.
    ahead: AtomicBool,
}

impl View {
    pub fn of(e: &Entry) -> Self {
        let view = Self {
            px: AtomicU32::new(0),
            rank: AtomicU32::new(0),
            limit: AtomicU32::new(0),
            want: AtomicU8::new(0),
            shown: AtomicU64::new(0),
            busy: AtomicBool::new(false),
            ahead: AtomicBool::new(false),
        };
        view.follow(e);
        view
    }

    pub fn follow(&self, e: &Entry) {
        self.px.store(e.px_now().to_bits(), Relaxed);
        self.rank.store(e.cache_rank().to_bits(), Relaxed);
        self.limit.store(e.limit().unwrap_or(0), Relaxed);
        self.want.store(e.want, Relaxed);
        self.shown.store(Picture::to_word(e.shown()), Relaxed);
        // (that of what nothing shows waits: `TextureStreamer::unseen`)
        let busy = (e.decoding && !e.growing) || e.refresh || e.refs == 0 || e.unseen();
        self.busy.store(busy, Relaxed);
        self.ahead.store(e.ahead(), Relaxed);
    }

    /// The level wanted of a file whose size is known only now
    /// (`Entry::want_for_its_size`).
    pub(super) fn wanted(&self, info: &J2kInfo, keep_pixels: bool) -> u8 {
        let (px, before) = (f32::from_bits(self.px.load(Relaxed)), self.want.load(Relaxed));
        if keep_pixels {
            return before;
        }
        let want = discard_for(info.width.max(info.height) as f32, px, Some(info.levels));
        let want = match self.limit.load(Relaxed) {
            0 => want,
            limit => texture_level::limited_discard(want, info.width, info.height, info.levels, limit),
        };
        if px > 0.0 { want } else { want.min(before) }
    }

    /// The best picture of it: the one on the card, or `made` since.
    fn shown(&self, made: Option<Picture>) -> Option<Picture> {
        let shown = Picture::from_word(self.shown.load(Relaxed));
        made.filter(|made| made.beats(shown)).or(shown)
    }

    /// What to decode now from the first bytes of a file, as
    /// `TextureStreamer::update` would choose it: the picture that they give
    /// of the size wanted, when it may be shown `early`. Else the level
    /// wanted, or the finest one held on the way to it while nothing is
    /// shown.
    fn picture(&self, held: (&J2kInfo, &[u8], bool), made: Option<Picture>, keep_pixels: bool, early: Option<Moment>) -> Option<Picture> {
        let (info, data, complete) = held;
        if self.busy.load(Relaxed) {
            return None;
        }
        let want = self.wanted(info, keep_pixels);
        let shown = self.shown(made);
        let len = data.len();
        if let Some(moment) = early
            && let Some(held) = Held::of(info, data, len, complete)
        {
            return held.next(want, shown, moment);
        }
        let enough = complete || (want > 0 && len >= aurora_assets::bytes_for_discard(info, want));
        let first = shown.is_none() && len >= aurora_assets::bytes_for_discard(info, aurora_assets::j2k::MAX_DISCARD_LEVEL);
        let picture = if complete {
            Picture::finished(want)
        } else {
            usual_picture(info, len, want)
        };
        let finer = shown.is_none_or(|shown| picture.level < shown.level);
        ((enough || first) && (finer || keep_pixels)).then_some(picture)
    }

    /// Its turn, for a decode of that `cost`.
    fn turn(&self, cost: u64) -> Turn {
        Turn {
            ahead: self.ahead.load(Relaxed),
            first: self.shown(None).is_none(),
            pixels: f32::from_bits(self.rank.load(Relaxed)),
            cost,
            seq: 0,
        }
    }

    /// It shows nothing, and what it shows first may be a small picture.
    fn may_be_small_first(&self, made: Option<Picture>) -> bool {
        self.shown(made).is_none() && !self.ahead.load(Relaxed)
    }
}

/// A texture whose download is under way: what a worker needs to go on with
/// its reply.
pub(super) struct Ticket {
    pub id: Uuid,
    /// `Entry::epoch`.
    pub epoch: u32,
    pub asked: Instant,
    pub held: Arc<Vec<u8>>,
    pub info: Option<J2kInfo>,
    pub view: Arc<View>,
    pub keep_pixels: bool,
    /// `Entry::may_show_early`.
    pub early: bool,
    pub bc7: bool,
    pub harmed: bool,
    pub nonblocking_rgba: bool,
    /// Where to keep what a decode reads in the file.
    pub cache: Option<Arc<Pack>>,
    pub way: Way,
}

/// What was made of a reply on its way.
#[derive(Default)]
pub(super) struct Way {
    /// When its first bytes came, and how many they were (the network's
    /// thread alone asks).
    began: OnceLock<(Instant, usize)>,
    /// A picture of it waits for a worker, or a worker makes it. Nobody's
    /// business any more once the whole reply is there.
    under_way: AtomicBool,
    /// The last picture made of it (`Picture::to_word`). Whoever made
    /// `under_way` true writes it, then the `OnItsWay` that ends that: never
    /// two at once.
    picture: AtomicU64,
}

/// Held by the decode of a part of a reply, until the frame has its result
/// or nobody makes it any more.
pub(super) struct OnItsWay {
    ticket: Arc<Ticket>,
    /// The picture made before this one.
    before: Option<Picture>,
    /// The frame has it. Else the last one made is again `before`: the same
    /// bytes may be worth a picture later.
    made: bool,
}

impl Drop for OnItsWay {
    fn drop(&mut self) {
        // (nothing here waits: the frame may be the one that drops it)
        let way = &self.ticket.way;
        if !self.made {
            way.picture.store(Picture::to_word(self.before), Relaxed);
        }
        way.under_way.store(false, Release);
    }
}

/// A picture is made of a reply on its way.
pub struct Grows {
    id: Uuid,
    epoch: u32,
    info: J2kInfo,
    level: u8,
    number: u64,
}

/// A reply that a worker took.
pub struct Arrived {
    key: u64,
    /// All the bytes now held, and their size.
    data: Arc<Vec<u8>>,
    info: Option<J2kInfo>,
    complete: bool,
    /// Bytes of the reply; `whole`: they replace what was held.
    bytes: usize,
    whole: bool,
    /// What a worker decodes.
    decoding: Option<Picture>,
    /// It is a smaller one than wanted, to begin with (`small_first`).
    small: bool,
    number: u64,
    /// The decode of a part of it was taken back: this one replaces it.
    withdrew: bool,
}

/// Seconds, on average over the latest replies.
struct Mean(AtomicU32);

impl Mean {
    /// `start`: until replies tell.
    fn new(start: f32) -> Self {
        Self(AtomicU32::new(start.to_bits()))
    }

    fn saw(&self, seconds: f32) {
        let before = self.get();
        // (of two replies at once, one may not count)
        self.0.store((before + (seconds - before) / 8.0).to_bits(), Relaxed);
    }

    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
}

/// What the workers share with the frame and the network's thread.
pub(super) struct Shop {
    pub queue: DecodeQueue<DecodeWork, (Arc<Ticket>, FetchResult)>,
    /// What the workers finish goes to `TextureStreamer::take_finished`.
    finished: Sender<JobResult>,
    tickets: Mutex<HashMap<u64, Arc<Ticket>>>,
    /// Numbers the decodes filed here, from 1: the frame may not have heard
    /// yet of one that it sees in the queue (`Entry::filed`).
    filed: AtomicU64,
    /// What a byte takes to come while a reply arrives.
    pace: Mean,
    /// What a reply takes to be there once it is asked for, its turn at the
    /// fetcher included.
    trip: Mean,
    /// What reading a record takes.
    reading: Mean,
    jobs: Jobs,
    meter: Arc<DecodeMeter>,
    dir: Arc<PathBuf>,
    /// (never the last to hold it: jobs.rs, `finish_with_mesh_saves`)
    pool: Mutex<Weak<StagingPool>>,
    /// How many times it was given another one.
    pools: AtomicU64,
    /// Where the workers make the textures: a large one together, the small
    /// ones of each in the same lanes.
    workshop: workshop::Workshop,
    /// Those that it makes, by the number it knows them by.
    making: Mutex<HashMap<u64, Making>>,
    made: AtomicU64,
    /// The disk of the records answers nothing.
    #[cfg(test)]
    pub mute: AtomicBool,
}

/// A texture in the workshop.
struct Making {
    id: Uuid,
    /// Its staging memory ([`Filed::bytes`]).
    bytes: u64,
    work: DecodeWork,
    began: Began,
}

impl Shop {
    /// And the frame's end of what its workers finish.
    pub fn new(jobs: &Jobs, meter: &Arc<DecodeMeter>, dir: &Arc<PathBuf>) -> (Arc<Self>, Receiver<JobResult>) {
        let (finished, results) = crossbeam_channel::unbounded();
        let shop = Self {
            queue: DecodeQueue::default(),
            finished,
            tickets: Mutex::default(),
            filed: AtomicU64::new(0),
            // (as on a slow line, both)
            pace: Mean::new(1e-6),
            trip: Mean::new(2.0 * LATE.as_secs_f32()),
            reading: Mean::new(0.0),
            jobs: jobs.clone(),
            meter: meter.clone(),
            dir: dir.clone(),
            pool: Mutex::default(),
            pools: AtomicU64::new(0),
            workshop: workshop::Workshop::new(),
            making: Mutex::default(),
            made: AtomicU64::new(0),
            #[cfg(test)]
            mute: AtomicBool::new(false),
        };
        let shop = Arc::new(shop);
        let common: Weak<Self> = Arc::downgrade(&shop);
        jobs.share_with(common);
        (shop, results)
    }

    pub fn finish(&self, result: JobResult) {
        // (nobody takes it any more once the scene is gone)
        let _ = self.finished.send(result);
    }

    /// Whether the disk of the records answers, as far as is known.
    pub fn disk_answers(&self, pack: &Pack) -> bool {
        #[cfg(test)]
        if self.mute.load(Relaxed) {
            return false;
        }
        pack.answers()
    }

    /// The staging memory from now on: at the start, and once more after
    /// each loss of the device.
    pub fn stage_in(&self, pool: Option<&Arc<StagingPool>>) {
        let mut held = self.pool.lock().unwrap_or_else(|e| e.into_inner());
        *held = pool.map_or_else(Weak::new, Arc::downgrade);
        self.pools.fetch_add(1, Release);
    }

    /// The staging memory of now, and its number.
    fn staging(&self) -> (Option<Arc<StagingPool>>, u64) {
        let held = self.pool.lock().unwrap_or_else(|e| e.into_inner());
        (held.upgrade(), self.pools.load(Acquire))
    }

    pub fn expect(&self, key: u64, ticket: Ticket) {
        self.tickets.lock().unwrap_or_else(|e| e.into_inner()).insert(key, Arc::new(ticket));
    }

    /// The network's thread has a reply. Gives back what the frame has to
    /// see to: failures, cancellations, and what is not a texture.
    pub fn take(self: &Arc<Self>, r: FetchResult) -> Option<FetchResult> {
        if r.key & (0xF << 60) != FETCH_KIND_TEXTURE {
            return Some(r);
        }
        let ticket = self.tickets.lock().unwrap_or_else(|e| e.into_inner()).remove(&r.key);
        let bytes = r.data.as_ref().map_or(0, Vec::len);
        let Some(ticket) = ticket.filter(|_| !r.cancelled) else {
            return Some(r);
        };
        if r.data.is_err() {
            // (it is asked for again in some seconds, or in minutes)
            let filed = self.picture_of_what_was_held(&ticket);
            self.file(filed.into_iter().collect());
        }
        if bytes == 0 {
            return Some(r);
        }
        // (one that takes seconds is late, no more)
        self.trip.saw(ticket.asked.elapsed().min(2 * LATE).as_secs_f32());
        if let Some(&(began, first)) = ticket.way.began.get()
            && bytes > first
        {
            self.pace.saw(began.elapsed().as_secs_f32() / (bytes - first) as f32);
        }
        let calls = self.queue.arrive((ticket, r), self.reach());
        self.call(calls);
        None
    }

    /// The network's thread has a part of a reply, and more will come.
    /// Returns how long it is to be when it is looked at again.
    pub fn grows(self: &Arc<Self>, part: &Growing<'_>) -> usize {
        if part.key & (0xF << 60) != FETCH_KIND_TEXTURE {
            return usize::MAX;
        }
        let ticket = self.tickets.lock().unwrap_or_else(|e| e.into_inner()).get(&part.key).cloned();
        let Some(ticket) = ticket.filter(|ticket| ticket.early) else {
            return usize::MAX;
        };
        super::super::jobs::caught(|| self.look(&ticket, part));
        part.body.len() + (part.body.len() / 4).max(LOOK_EVERY)
    }

    /// Makes a picture of the part of a reply that has come, when the rest
    /// takes a while.
    fn look(self: &Arc<Self>, ticket: &Arc<Ticket>, part: &Growing<'_>) {
        let &Growing { offset, body, length, .. } = part;
        let now = Instant::now();
        let &(began, first) = ticket.way.began.get_or_init(|| (now, body.len()));
        let (came, took) = (body.len().saturating_sub(first), now - began);
        let pace = if came > 0 && took >= SURE {
            took.as_secs_f32() / came as f32
        } else {
            self.pace.get()
        };
        let soon = length.is_some_and(|length| pace * (length.saturating_sub(body.len()) as f32) < SEEN);
        if soon || ticket.way.under_way.load(Acquire) {
            return;
        }
        // the file from its start: what was held of it, then this
        let continues = part.status == 206 && !(ticket.held.is_empty() && offset == 0);
        // (a part that leaves a gap gives nothing: `join` refuses the whole of it)
        if continues && offset > ticket.held.len() as u64 {
            return;
        }
        let (head, len) = if continues {
            (&ticket.held[..], (offset as usize).saturating_add(body.len()))
        } else {
            (body, body.len())
        };
        let Some(info) = ticket.info.filter(|_| continues).or_else(|| aurora_assets::j2k_info(head)) else {
            return;
        };
        let filed = self.show(ticket, info, head, len, || {
            let mut data = Vec::with_capacity(len);
            if continues {
                data.extend_from_slice(head);
                if !merge_reply(&mut data, offset, body) {
                    return None;
                }
            } else {
                data.extend_from_slice(body);
            }
            Some(Arc::new(data))
        });
        self.file(filed.into_iter().collect());
    }

    /// What was asked for `LATE` ago has not come: the decode of what was
    /// held of that texture, if the reply is still awaited. For the frame,
    /// which files it with its own (`file_soon`).
    #[must_use = "the texture is told that it is decoding"]
    pub fn show_held(&self, key: u64) -> Option<Filed<DecodeWork>> {
        let ticket = self.tickets.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
        self.picture_of_what_was_held(&ticket?)
    }

    fn picture_of_what_was_held(&self, ticket: &Arc<Ticket>) -> Option<Filed<DecodeWork>> {
        let info = ticket.info.filter(|_| ticket.early)?;
        let held = &ticket.held;
        self.show(ticket, info, held, held.len(), || Some(held.clone()))
    }

    /// The decode of the picture that the first `len` bytes of a texture
    /// give, when nothing as good is shown or on its way: the frame has been
    /// told of it. `head` begins them, `data` gathers them.
    fn show(
        &self,
        ticket: &Arc<Ticket>,
        info: J2kInfo,
        head: &[u8],
        len: usize,
        data: impl FnOnce() -> Option<Arc<Vec<u8>>>,
    ) -> Option<Filed<DecodeWork>> {
        // (the network's thread or the frame, one at a time)
        if ticket.view.busy.load(Relaxed) || ticket.way.under_way.swap(true, AcqRel) {
            return None;
        }
        let before = Picture::from_word(ticket.way.picture.load(Relaxed));
        // (it ends that when nothing is made)
        let way = OnItsWay {
            ticket: ticket.clone(),
            before,
            made: false,
        };
        let shown = ticket.view.shown(before);
        let moment = Moment {
            late: true,
            ..self.moment()
        };
        if shown.is_some() && (moment.busy || !moment.rests) {
            return None;
        }
        let want = ticket.view.wanted(&info, false);
        let picture = Held::of(&info, head, len, false).and_then(|held| held.next(want, shown, moment))?;
        let data = data()?;
        ticket.way.picture.store(Picture::to_word(Some(picture)), Relaxed);
        let number = self.number();
        self.finish(JobResult::TextureGrows(Box::new(Grows {
            id: ticket.id,
            epoch: ticket.epoch,
            info,
            level: picture.level,
            number,
        })));
        let keep = early::enough(&info, &data, false, picture.level);
        Some(Self::decode_of(ticket, info, picture, (data, keep), number, Some(way)))
    }

    fn number(&self) -> u64 {
        self.filed.fetch_add(1, Relaxed) + 1
    }

    /// The replies so far came at this pace, in seconds a byte, and were
    /// there after `trip` seconds.
    #[cfg(test)]
    pub fn on_a_line(&self, pace: f32, trip: f32) {
        self.pace.0.store(pace.to_bits(), Relaxed);
        self.trip.0.store(trip.to_bits(), Relaxed);
    }

    /// The time that the disk took to answer so far.
    #[cfg(test)]
    pub fn on_a_disk_of(&self, seconds: f32) {
        self.reading.0.store(seconds.to_bits(), Relaxed);
    }

    /// The decode of a reply, or of a part of it, that the frame has been
    /// told of: its bytes, and whether what it reads there goes to the disk
    /// cache.
    fn decode_of(
        ticket: &Ticket,
        info: J2kInfo,
        picture: Picture,
        (data, keep): (Arc<Vec<u8>>, bool),
        number: u64,
        way: Option<OnItsWay>,
    ) -> Filed<DecodeWork> {
        let Picture { level, from } = picture;
        let id = ticket.id;
        trace::mark(trace::Step::Queued, &id, level, data.len() as u64);
        let kept = ticket.cache.as_ref().filter(|_| keep);
        Filed {
            turn: ticket.view.turn(decode_cost(Some(&info), level, ticket.bc7, data.len())),
            id,
            level,
            bytes: staging_bytes(Some(&info), level, ticket.bc7),
            on_disk: false,
            work: DecodeWork {
                job: DecodeJob {
                    id,
                    discard: level,
                    from,
                    keep_pixels: ticket.keep_pixels,
                    bc7: ticket.bc7,
                    harmed: ticket.harmed,
                    nonblocking_rgba: ticket.nonblocking_rgba,
                    cache: kept.cloned().map(|pack| (info, pack)),
                },
                source: DecodeSource::File(data),
                epoch: ticket.epoch,
                retry: false,
                number,
                way,
            },
        }
    }

    fn file(self: &Arc<Self>, new: Vec<Filed<DecodeWork>>) {
        let calls = self.queue.file(new, self.reach());
        self.call(calls);
    }

    /// Decodes that the frame wants, and workers for those that wait. Gives
    /// back what the next frame is to file (`DecodeQueue::file_soon`).
    #[must_use = "they are counted on"]
    pub fn file_soon(self: &Arc<Self>, new: Vec<Filed<DecodeWork>>) -> Vec<Filed<DecodeWork>> {
        match self.queue.file_soon(new, self.reach()) {
            Ok(calls) => {
                self.call(calls);
                Vec::new()
            }
            Err(new) => new,
        }
    }

    /// More decodes wait than there are workers.
    fn decodes_wait(&self) -> bool {
        self.queue.len() > self.jobs.workers()
    }

    /// For the textures whose rest is to be asked for now.
    pub fn moment(&self) -> Moment {
        Moment {
            busy: self.decodes_wait(),
            late: self.trip.get() >= LATE.as_secs_f32(),
            rests: self.jobs.spare_workers() > 0,
        }
    }

    /// Workers on textures at once: half of them while other jobs wait. The
    /// meshes of an arrival are as much missed as its textures.
    fn most(&self) -> usize {
        // (no more than processors for them: a texture that several share
        // waits for the slowest)
        let processors = crate::sys_probe::cores::background_processors().unwrap_or(usize::MAX);
        self.jobs.crew(self.jobs.workers().min(processors))
    }

    fn reach(&self) -> Reach {
        Reach {
            most: self.most(),
            lent: self.jobs.texture_worker_is_free(),
        }
    }

    /// Up to `n` more workers for a texture under way.
    fn invite(self: &Arc<Self>, n: usize) {
        let calls = self.queue.invite(n, self.most());
        self.call(calls);
    }

    fn call(self: &Arc<Self>, calls: usize) {
        if calls > 0 {
            let shop = self.clone();
            self.jobs.call_workers(calls, move |crew| {
                shop.queue.come();
                shop.work(crew);
            });
        }
    }

    /// A worker takes the replies, then the decodes that wait, the most
    /// urgent first, until there is nothing for it: no more, no staging
    /// memory for the next one, or other jobs wait.
    fn work(self: &Arc<Self>, crew: &Crew) {
        let _counted = Counted(&self.queue);
        loop {
            let (pool, number) = self.staging();
            let hands = Hands {
                shop: self,
                crew,
                pool,
                number,
                took: AtomicBool::new(false),
                left: AtomicBool::new(false),
                ended: Mutex::default(),
            };
            self.workshop.work(&hands, &hands);
            if hands.left.load(Relaxed) || (!hands.outdated() && self.queue.leave(|| hands.room())) {
                return;
            }
        }
    }

    /// Its workers help from now on with the pictures that the windows, the
    /// bakes and the bumps ask for one at a time.
    pub fn help_others(self: &Arc<Self>) {
        aurora_assets::j2k::share_with(Arc::new(Help(Arc::downgrade(self))));
    }

    /// Sees to a reply.
    fn open(self: &Arc<Self>, ticket: &Arc<Ticket>, reply: FetchResult) {
        let key = reply.key;
        if super::super::jobs::caught(|| self.join(ticket, reply)).is_none() {
            self.finish(JobResult::TextureReply(Box::new(FetchResult {
                key,
                status: 0,
                complete: false,
                offset: 0,
                total: None,
                data: Err("its reply could not be read".to_owned()),
                cancelled: false,
            })));
        }
    }

    /// Gives the frame what the workshop made of a texture, then its record to
    /// the disk cache.
    fn end(&self, making: Making, mut made: Result<workshop::Made, aurora_j2k::picture::Error>, pool: Option<&StagingPool>) {
        let Making { id, bytes, work, began } = making;
        let DecodeWork {
            job,
            source,
            epoch,
            retry,
            mut way,
            number: _,
        } = work;
        let mut handed = false;
        let mut hand = |mut result: JobResult| {
            if std::mem::replace(&mut handed, true) {
                return;
            }
            self.queue.staged(bytes);
            if let JobResult::TextureFailed { rejection, .. } = &mut result {
                match &source {
                    // Only a failed retry confirms a rejection. A range error
                    // before or during a first decode cannot count as a decode.
                    DecodeSource::File(data) if retry => *rejection = Some(CacheWrites::record_rejection(&self.dir, id, data)),
                    DecodeSource::File(_) => {}
                    DecodeSource::Record(kept) => {
                        kept.lose();
                        let why = Missed::Damaged;
                        result = JobResult::TextureLost { id, why };
                    }
                }
            }
            self.finish(JobResult::TextureMade {
                id,
                epoch,
                made: Box::new(result),
            });
            // (not before: what the whole reply files comes after it)
            if let Some(mut way) = way.take() {
                way.made = true;
            }
        };
        super::super::jobs::caught(|| {
            super::handed(job, &source, made.as_mut().map_err(|e| &*e), pool, &self.meter, began, &mut hand);
        });
        hand(JobResult::TextureFailed { id, rejection: None });
    }

    /// The part of a record that gives a level. None: it is there no more.
    fn read(&self, id: &Uuid, kept: &Kept, level: u8) -> Result<workshop::Bytes, Missed> {
        #[cfg(test)]
        if self.mute.load(Relaxed) && !kept.in_memory() {
            return Err(Missed::Silence);
        }
        trace::mark(trace::Step::Looking, id, level, 0);
        let started = Instant::now();
        let record = super::super::jobs::caught(|| kept.read(level)).unwrap_or_else(|| {
            // (never read again and again)
            kept.lose();
            Err(Missed::Damaged)
        });
        self.reading.saw(started.elapsed().as_secs_f32());
        let bytes = record.as_ref().map_or(0, |record| (**record).as_ref().len());
        trace::mark(trace::Step::Looked, id, level, bytes as u64);
        record
    }

    /// The camera comes closer: the record of the size under this one, and how
    /// many bytes of the file it was made from. The blocks that were whole there
    /// are not decoded again. For the two largest sizes, the others gain nothing.
    fn earlier(&self, job: &DecodeJob, file: &[u8]) -> Option<(workshop::Bytes, usize)> {
        let (_, pack) = job.cache.as_ref().filter(|_| job.discard < 2)?;
        let kept = texture_pack::ask(pack, &job.id, &[]).ok()??;
        // (a decode that has its file never waits for a disk)
        let at_hand = kept.in_memory() || (self.disk_answers(pack) && self.reading.get() <= SLOW);
        if kept.head.finest != job.discard + 1 || !at_hand {
            return None;
        }
        let from = kept.begins(file)?;
        let record = self.read(&job.id, &kept, kept.head.finest).ok()?;
        Some((record, from))
    }

    /// The record that a decode was to read gives nothing.
    fn lost(&self, id: Uuid, bytes: u64, epoch: u32, why: Missed) {
        self.queue.staged(bytes);
        self.finish(JobResult::TextureMade {
            id,
            epoch,
            made: Box::new(JobResult::TextureLost { id, why }),
        });
    }

    /// Joins a reply to what was held of its texture, tells the frame, and
    /// files the decode of the level that is wanted now.
    fn join(self: &Arc<Self>, ticket: &Arc<Ticket>, reply: FetchResult) {
        let FetchResult {
            key,
            status,
            complete,
            offset,
            total,
            data: Ok(body),
            ..
        } = reply
        else {
            return;
        };
        let bytes = body.len();
        // (LLTextureFetchWorker::callbackHttpGet / WAIT_HTTP_REQ, as
        // `on_fetch`: a 200 is the whole asset, a 206 continues our data)
        let whole = status != 206;
        let data = if whole || (ticket.held.is_empty() && offset == 0) {
            body
        } else {
            let mut data = Vec::with_capacity(ticket.held.len() + bytes);
            data.extend_from_slice(&ticket.held);
            if !merge_reply(&mut data, offset, &body) {
                let data = Ok(body);
                self.finish(JobResult::TextureReply(Box::new(FetchResult {
                    key,
                    status,
                    complete,
                    offset,
                    total,
                    data,
                    cancelled: false,
                })));
                return;
            }
            data
        };
        let complete = complete || whole;
        // (what a record says of a file that nothing is held of is not that
        // file)
        let info = ticket.info.filter(|_| !whole && !ticket.held.is_empty());
        let info = info.or_else(|| aurora_assets::j2k_info(&data));
        trace::mark(trace::Step::Taken, &ticket.id, 0, bytes as u64);
        // A picture of a part of it still waits: this one takes its place.
        // When a worker is at it already, the frame files the last one with
        // its result.
        let of_a_part = |filed: &Filed<DecodeWork>| filed.work.way.as_ref().is_some_and(|way| Arc::ptr_eq(&way.ticket, ticket));
        let withdrew = ticket.way.under_way.load(Acquire) && self.queue.withdraw(of_a_part).is_some();
        // (and the frame makes none of a part from now on)
        let at_it = ticket.way.under_way.swap(true, AcqRel);
        // (the record of a picture made small first is that of the next one)
        let (mut keep, mut small) = (false, false);
        let decoding = info.filter(|_| !at_it).and_then(|info| {
            let made = Picture::from_word(ticket.way.picture.load(Relaxed));
            let early = ticket.early.then(|| self.moment());
            let wanted = ticket.view.picture((&info, &data, complete), made, ticket.keep_pixels, early)?;
            let picture = if ticket.view.may_be_small_first(made) && !ticket.keep_pixels {
                small_first(wanted, &info, ticket.bc7, (self.queue.cost(), self.jobs.workers()))
            } else {
                wanted
            };
            small = picture.level > wanted.level;
            keep = !small && early::enough(&info, &data, complete, picture.level);
            Some(picture)
        });
        let data = Arc::new(data);
        let number = self.number();
        self.finish(JobResult::TextureArrived(Box::new(Arrived {
            key,
            data: data.clone(),
            info,
            complete,
            bytes,
            whole,
            decoding,
            small,
            number,
            withdrew,
        })));
        if let Some((picture, info)) = decoding.zip(info) {
            self.file(vec![Self::decode_of(ticket, info, picture, (data, keep), number, None)]);
        }
    }
}

/// What waits here goes before the other jobs while fewer than its part of
/// the workers are at it.
impl CommonWork for Shop {
    fn take_in(&self, part: usize) -> bool {
        let room = || self.staging().0.map_or(u64::MAX, |pool| pool.room());
        self.queue.take_in(part, room)
    }

    fn help(self: Arc<Self>, crew: &Crew) {
        self.work(crew);
    }
}

/// A worker that the queue counts on. It says itself when it leaves
/// (`leave`, `leave_above`): here only when a panic takes it away.
struct Counted<'a>(&'a DecodeQueue<DecodeWork, (Arc<Ticket>, FetchResult)>);

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.lose();
        }
    }
}

/// The workers of the scene's textures, for a picture that somebody else
/// waits for: they make it before any other.
struct Help(Weak<Shop>);

impl aurora_assets::j2k::Workers for Help {
    fn make(&self, order: &workshop::Order) -> Option<Result<workshop::Made, aurora_j2k::picture::Error>> {
        let shop = self.0.upgrade()?;
        Some(shop.workshop.one(order.clone(), &Free(&shop)))
    }
}

/// Those with nothing to do.
struct Free<'a>(&'a Arc<Shop>);

impl workshop::Crowd for Free<'_> {
    fn idle(&self) -> usize {
        self.0.jobs.idle()
    }

    fn invite(&self, n: usize) {
        self.0.invite(n);
    }
}

/// The network's threads hand the replies to the workers.
pub(super) struct Reception(pub Arc<Shop>);

impl Tap for Reception {
    fn take(&self, reply: FetchResult) -> Option<FetchResult> {
        self.0.take(reply)
    }

    fn grows(&self, part: &Growing<'_>) -> usize {
        self.0.grows(part)
    }
}

/// A worker at the workshop: it brings what the queue gives and takes away
/// what is made.
struct Hands<'a> {
    shop: &'a Arc<Shop>,
    crew: &'a Crew,
    /// The staging memory, and its number (`Shop::staging`).
    pool: Option<Arc<StagingPool>>,
    number: u64,
    /// It has taken a decode.
    took: AtomicBool,
    /// Counted out of the crew: it hands over what it has begun.
    left: AtomicBool,
    /// When it ended its last texture ([`Began::no_earlier_than`]). Nobody else
    /// asks: the lock never waits.
    ended: Mutex<Option<Instant>>,
}

impl Hands<'_> {
    fn room(&self) -> u64 {
        self.pool.as_ref().map_or(u64::MAX, |p| p.room())
    }

    /// Counted out of the crew, now or before: others wait for a worker, and
    /// the textures have more than their share. Asked before every block: the
    /// queue is looked at only when too many are at it.
    fn is_too_many(&self) -> bool {
        if self.left.load(Relaxed) {
            return true;
        }
        let most = if self.crew.closing() {
            0
        } else if self.crew.others_wait() {
            // (a turn each: never without a decode done)
            self.crew.share().max(usize::from(!self.took.load(Relaxed)))
        } else {
            return false;
        };
        let leaves = self.shop.queue.crew() > most && self.shop.queue.leave_above(most);
        if leaves {
            self.left.store(true, Relaxed);
        }
        leaves
    }

    /// The device was lost: what is staged in this memory is of no use. It
    /// goes on with the new one.
    fn outdated(&self) -> bool {
        self.shop.pools.load(Acquire) != self.number
    }
}

impl workshop::Source for Hands<'_> {
    fn next(&self) -> Option<(u64, workshop::Order)> {
        loop {
            if self.outdated() || self.is_too_many() {
                return None;
            }
            match self.shop.queue.next(|| self.room())? {
                Next::Arrival((ticket, reply)) => self.shop.open(&ticket, reply),
                Next::Decode(filed) => {
                    let Filed {
                        id,
                        mut level,
                        bytes,
                        mut work,
                        ..
                    } = filed;
                    self.took.store(true, Relaxed);
                    trace::mark(trace::Step::Started, &id, level, 0);
                    let began = Began::now();
                    // (the decoder counts what comes out, once halved, and finds its way
                    // in a header damaged at its start: it would make these, whose size
                    // the frame takes for unknown)
                    if work.source.info().is_none_or(|info| !info.is_of_a_texture()) {
                        let refused = Err(aurora_j2k::picture::Error::TooLarge);
                        self.shop.end(Making { id, bytes, work, began }, refused, self.pool.as_deref());
                        continue;
                    }
                    let source: workshop::Bytes = match &work.source {
                        DecodeSource::File(data) => data.clone(),
                        DecodeSource::Record(kept) => {
                            level = kept.head.level(level);
                            match self.shop.read(&id, kept, level) {
                                Ok(record) => record,
                                Err(why) => {
                                    self.shop.lost(id, bytes, work.epoch, why);
                                    continue;
                                }
                            }
                        }
                    };
                    work.job.discard = level;
                    let mut order = workshop::Order {
                        want: super::want_of(&mut work.job, self.pool.is_some()),
                        ..workshop::Order::new(source, level.into())
                    };
                    if let DecodeSource::File(file) = &work.source
                        && let Some((record, from)) = self.shop.earlier(&work.job, file)
                    {
                        order = order.after_part(record, from);
                        self.shop.meter.begins_with_a_record();
                    }
                    let making = Making { id, bytes, work, began };
                    let number = self.shop.made.fetch_add(1, Relaxed);
                    self.shop.making.lock().unwrap_or_else(|e| e.into_inner()).insert(number, making);
                    return Some((number, order));
                }
            }
        }
    }

    fn over(&self, number: u64, made: Result<workshop::Made, aurora_j2k::picture::Error>) {
        let making = self.shop.making.lock().unwrap_or_else(|e| e.into_inner()).remove(&number);
        if let Some(mut making) = making {
            // (that of a lost device is of no use)
            let now = self.pool.as_ref().filter(|_| self.outdated()).map(|_| self.shop.staging().0);
            let pool = now.unwrap_or_else(|| self.pool.clone());
            let ended = || self.ended.lock().unwrap_or_else(|e| e.into_inner());
            making.began = making.began.no_earlier_than(*ended());
            self.shop.end(making, made, pool.as_deref());
            // (not before: its staging is in its own time)
            *ended() = Some(Instant::now());
        }
    }

    /// (when the viewer closes, all of them end together what is begun)
    fn leaves(&self) -> bool {
        !self.crew.closing() && self.is_too_many()
    }

    fn slow(&self) -> bool {
        self.shop.queue.reads_next() && self.shop.reading.get() > SLOW
    }
}

impl workshop::Crowd for Hands<'_> {
    fn idle(&self) -> usize {
        self.crew.idle()
    }

    fn invite(&self, n: usize) {
        self.shop.invite(n);
    }
}

impl TextureStreamer {
    /// Takes what the workers finished, for `budget` at most and at least
    /// one: with the other results of the frame, and once more just before
    /// the copies, which what was finished meanwhile then joins.
    pub fn take_finished(&mut self, budget: Duration) {
        let started = Instant::now();
        loop {
            let Some(Ok(result)) = self.finished.as_ref().map(Receiver::try_recv) else {
                return;
            };
            self.on_job(result);
            if started.elapsed() >= budget {
                return;
            }
        }
    }

    /// Something waits for `take_finished`.
    pub fn results_wait(&self) -> bool {
        self.finished.as_ref().is_some_and(|finished| !finished.is_empty())
    }

    /// A worker makes a picture of a reply on its way.
    pub fn on_growth(&mut self, g: Grows) {
        self.decodes += 1;
        // (of before a refresh: `TextureMade` drops its picture as well)
        let Some(e) = self.entries.get_mut(&g.id).filter(|e| e.epoch == g.epoch) else {
            return;
        };
        if e.info.is_none() {
            e.info = Some(g.info);
            e.want_for_its_size();
        }
        (e.decoding, e.making) = (true, g.level);
        e.growing = true;
        e.filed = g.number;
        // (its failure would say nothing of the file)
        e.decode_attempt = DecodeAttempt::Superseded;
        self.load.again += u64::from(e.decoded.is_some());
        Self::settle(&mut self.todo, &mut self.counts, g.id, e);
    }

    /// A worker took a reply, and decodes from it when `decoding` says so.
    pub fn on_arrival(&mut self, a: Arrived) {
        self.decodes = self.decodes.saturating_sub(usize::from(a.withdrew)) + usize::from(a.decoding.is_some());
        let Some(id) = self.by_fetch_key.remove(&a.key) else { return };
        let Some(e) = self.entries.get_mut(&id) else { return };
        e.fetching = false;
        e.fetch_key = 0;
        e.cancelled = false;
        self.load.fetched_bytes += a.bytes as u64;
        self.load.replies += 1;
        if a.withdrew {
            e.decode_over();
        }
        if a.whole || a.data.len() != e.data.len() {
            e.source_changed();
        }
        e.complete = a.complete;
        let old = std::mem::replace(&mut e.data, a.data);
        if let Ok(old) = Arc::try_unwrap(old)
            && !old.is_empty()
        {
            self.trash.push(old);
        }
        if !e.refresh {
            BakeWatch::notify(&mut self.bake_watch, &id);
        }
        if a.whole || e.info.is_none() || (a.info.is_some() && a.info != e.info) {
            e.info = a.info;
            e.want_for_its_size();
        }
        if let Some(picture) = a.decoding {
            (e.decoding, e.making) = (true, picture.level);
            e.filed = a.number;
            self.load.again += u64::from(e.decoded.is_some());
            self.load.small += u64::from(a.small);
        }
        e.file_came();
        e.failures = 0;
        if !e.dirty_cache {
            e.dirty_cache = true;
            self.dirty.push(id);
        }
        e.last_error = None;
        e.error_logged = false;
        e.gone = false;
        Self::settle(&mut self.todo, &mut self.counts, id, e);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::entry;
    use super::*;

    const KEY: u64 = FETCH_KIND_TEXTURE | 5;

    /// A texture of 512 pixels whose download is under way, and one worker.
    struct Bench {
        s: TextureStreamer,
        shop: Arc<Shop>,
        jobs: Jobs,
        _results: Receiver<JobResult>,
        dir: PathBuf,
        id: Uuid,
        file: Vec<u8>,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Bench {
        /// `held` bytes of it were there already.
        fn new(held: usize) -> Self {
            Self::with(held, Jobs::single_worker())
        }

        fn with(held: usize, (jobs, _results): (Jobs, Receiver<JobResult>)) -> Self {
            let pixels: Vec<u8> = (0..512 * 512 * 3)
                .map(|i: u32| (i / 7 % 200) as u8 + (i.wrapping_mul(2_654_435_761) >> 27) as u8)
                .collect();
            let file = aurora_assets::j2k::encode_texture_j2k(512, 512, 3, &pixels, false).expect("a texture");
            let dir = std::env::temp_dir().join(format!("aurora-arrival-{}", Uuid::new_v4()));
            let mut s = TextureStreamer::new(dir.clone());
            let (shop, finished) = Shop::new(&jobs, &s.meter, &s.cache_dir);
            // (a slow line: whatever is missing is late)
            shop.on_a_line(1e-4, 60.0);
            s.shop = Some(shop.clone());
            s.finished = Some(finished);
            let id = Uuid::from_u128(77);
            let mut e = entry(None, 600.0);
            e.data = Arc::new(file[..held].to_vec());
            e.info = aurora_assets::j2k_info(&e.data);
            e.fetching = true;
            e.fetch_key = KEY;
            e.view = Some(Arc::new(View::of(&e)));
            shop.expect(KEY, Self::ticket(id, &e));
            s.by_fetch_key.insert(KEY, id);
            s.entries.insert(id, e);
            Self {
                s,
                shop,
                jobs,
                _results,
                dir,
                id,
                file,
            }
        }

        fn ticket(id: Uuid, e: &Entry) -> Ticket {
            Ticket {
                id,
                epoch: e.epoch,
                asked: Instant::now(),
                held: e.data.clone(),
                info: e.info,
                view: e.view.clone().expect("a view"),
                keep_pixels: e.keep_pixels,
                early: !e.keep_pixels,
                bc7: true,
                harmed: false,
                nonblocking_rgba: true,
                cache: None,
                way: Default::default(),
            }
        }

        fn entry(&self) -> &Entry {
            &self.s.entries[&self.id]
        }

        /// The bytes up to `end` have come, of a reply that begins at `from`.
        fn grows(&self, from: usize, end: usize) -> usize {
            self.shop.grows(&Growing {
                key: KEY,
                status: 206,
                offset: from as u64,
                body: &self.file[from..end],
                length: Some(self.file.len() - from),
            })
        }

        /// The whole reply, for the bytes up to `end`.
        fn comes(&self, from: usize, end: usize) {
            let reply = FetchResult {
                key: KEY,
                status: 206,
                complete: end == self.file.len(),
                offset: from as u64,
                total: None,
                data: Ok(self.file[from..end].to_vec()),
                cancelled: false,
            };
            assert!(self.shop.take(reply).is_none());
        }

        fn ends(&self, from: usize) {
            self.comes(from, self.file.len());
        }

        /// Its reply is late: the frame files the decode of what is held.
        fn is_late(&self) {
            self.files(self.shop.show_held(KEY).into_iter().collect());
        }

        /// The frame files them all, though a worker may have the queue.
        fn files(&self, mut filed: Vec<Filed<DecodeWork>>) {
            while !filed.is_empty() {
                filed = self.shop.file_soon(filed);
            }
        }

        /// The server refuses what was asked for.
        fn fails(&mut self, cancelled: bool) {
            let reply = FetchResult {
                key: KEY,
                status: 404,
                complete: false,
                offset: 0,
                total: None,
                data: Err("status 404".to_owned()),
                cancelled,
            };
            let reply = self.shop.take(reply).expect("the frame sees to it");
            self.s.on_fetch(reply);
            assert!(!self.entry().fetching);
        }

        /// The frame takes the next result: its name, and what the picture
        /// was made from.
        fn frame(&mut self) -> (&'static str, usize) {
            let finished = self.s.finished.as_ref().expect("a shop");
            let result = finished.recv_timeout(Duration::from_secs(60)).expect("a result");
            let told = match &result {
                JobResult::TextureGrows(_) => ("grows", 0),
                JobResult::TextureArrived(a) => ("arrived", usize::from(a.withdrew)),
                JobResult::TextureMade { made, .. } => match &**made {
                    JobResult::Texture { from, .. } => ("picture", *from),
                    _ => ("nothing", 0),
                },
                _ => ("something else", 0),
            };
            self.s.on_job(result);
            told
        }

        fn nothing_more(&self) {
            let until = Instant::now() + Duration::from_secs(60);
            while self.jobs.pending() > 0 && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(self.s.finished.as_ref().is_some_and(|f| f.is_empty()));
            assert_eq!((self.s.decodes, self.entry().decoding), (0, false));
        }

        /// The only worker, and the one lent to the textures, wait until the
        /// sender is dropped.
        fn hold_the_workers(&self) -> Sender<()> {
            let (started, at_work) = crossbeam_channel::bounded(2);
            let (gate, closed) = crossbeam_channel::bounded::<()>(0);
            self.jobs.call_workers(2, move |_| {
                started.send(()).unwrap();
                let _ = closed.recv();
            });
            // (a decode filed before they begin would go first)
            for _ in 0..2 {
                at_work.recv_timeout(Duration::from_secs(60)).expect("a worker has it");
            }
            gate
        }

        /// One of them, once it has come.
        fn hold_a_worker(&self) -> Sender<()> {
            let (started, at_work) = crossbeam_channel::bounded(1);
            let (gate, closed) = crossbeam_channel::bounded::<()>(0);
            self.jobs.call_workers(1, move |_| {
                started.send(()).unwrap();
                let _ = closed.recv();
            });
            at_work.recv_timeout(Duration::from_secs(60)).expect("a worker has it");
            gate
        }

        /// A decode of the whole file, as the frame files it.
        fn decode(&self, id: u128) -> Filed<DecodeWork> {
            Filed {
                turn: Turn {
                    first: true,
                    ..Default::default()
                },
                id: Uuid::from_u128(id),
                level: 3,
                bytes: 0,
                on_disk: false,
                work: DecodeWork {
                    job: DecodeJob {
                        id: Uuid::from_u128(id),
                        discard: 3,
                        from: FINISHED,
                        keep_pixels: false,
                        bc7: true,
                        harmed: false,
                        nonblocking_rgba: true,
                        cache: None,
                    },
                    source: DecodeSource::File(Arc::new(self.file.clone())),
                    epoch: 0,
                    retry: false,
                    number: 0,
                    way: None,
                },
            }
        }
    }

    /// Those of a worker, with the staging memory of now.
    fn hands<'a>(shop: &'a Arc<Shop>, crew: &'a Crew) -> Hands<'a> {
        let (pool, number) = shop.staging();
        Hands {
            shop,
            crew,
            pool,
            number,
            took: AtomicBool::new(false),
            left: AtomicBool::new(false),
            ended: Mutex::default(),
        }
    }

    #[test]
    fn a_download_shows_what_has_come_of_it_then_its_last_picture() {
        let mut b = Bench::new(0);
        let part = b.file.len() / 4;
        assert!(b.grows(0, part) > part);
        assert_eq!(b.frame(), ("grows", 0));
        assert!(b.entry().decoding && b.entry().info.is_some_and(|i| i.width == 512));
        assert_eq!(b.s.decodes, 1);
        assert_eq!(b.frame(), ("picture", part));
        assert!(!b.entry().decoding && b.entry().fetching);
        // a few bytes more give nothing better
        b.grows(0, part + 50);
        b.nothing_more();
        b.ends(0);
        assert_eq!(b.frame(), ("arrived", 0));
        assert!(b.entry().complete && !b.entry().fetching && b.entry().data.len() == b.file.len());
        assert_eq!(b.frame(), ("picture", FINISHED));
        b.nothing_more();
    }

    /// What nothing shows has its bytes, and no picture: the frame has it wait.
    /// Once it has a size, the reply makes it at once.
    #[test]
    fn nothing_is_made_of_a_reply_that_nothing_shows() {
        type Way = fn(&mut TextureStreamer, &Uuid);
        let ways: [Way; 3] = [
            |s, id| s.note_usage(id, 600.0),
            |s, id| s.note_usage_fixed(id, 600.0),
            |s, id| s.note_usage_boosted(id, 600.0),
        ];
        let mut b = Bench::new(0);
        b.s.entries.get_mut(&b.id).unwrap().need_px = 0.0;
        b.s.recompute_wants();
        let part = b.file.len() / 4;
        b.grows(0, part);
        b.is_late();
        b.nothing_more();
        b.ends(0);
        assert_eq!(b.frame(), ("arrived", 0));
        b.nothing_more();
        assert!(b.entry().complete && b.entry().unseen() && b.entry().has_work());
        for shows in ways {
            let mut b = Bench::new(0);
            b.s.entries.get_mut(&b.id).unwrap().need_px = 0.0;
            b.s.recompute_wants();
            shows(&mut b.s, &b.id);
            b.ends(0);
            assert_eq!(b.frame(), ("arrived", 0));
            assert_eq!(b.frame(), ("picture", FINISHED));
            b.nothing_more();
        }
    }

    #[test]
    fn the_last_picture_takes_the_place_of_one_that_nobody_has_begun() {
        let mut b = Bench::new(0);
        let gate = b.hold_the_workers();
        b.grows(0, b.file.len() / 4);
        assert_eq!(b.frame(), ("grows", 0));
        // (one at a time)
        b.grows(0, b.file.len() / 2);
        assert_eq!(b.shop.queue.len(), 1);
        b.ends(0);
        drop(gate);
        assert_eq!(b.frame(), ("arrived", 1));
        assert_eq!((b.s.decodes, b.entry().decoding, b.entry().growing), (1, true, false));
        assert_eq!(b.frame(), ("picture", FINISHED));
        b.nothing_more();
    }

    /// Its picture at its size is then the business of the next frame.
    #[test]
    fn a_whole_reply_behind_much_work_is_shown_small_first() {
        for (waiting, level) in [(1 << 30, 2), (0, 0)] {
            let mut b = Bench::new(0);
            let gate = b.hold_the_workers();
            let mut other = b.decode(9);
            other.turn = Turn {
                cost: waiting,
                ..Default::default()
            };
            b.shop.file(vec![other]);
            b.ends(0);
            drop(gate);
            for _ in 0..3 {
                b.frame();
            }
            b.nothing_more();
            let e = b.entry();
            let made = |level| b.s.uploads.covers(&b.id, e.epoch, level);
            assert!(made(level) && (level == 0 || !made(level - 1)), "level {level}");
            assert_eq!((b.s.load.small, e.needs_decode(0)), (u64::from(level > 0), true));
        }
    }

    #[test]
    fn the_part_that_has_come_continues_what_was_held() {
        let held = 700;
        let mut b = Bench::new(held);
        let end = b.file.len() / 3;
        // (the byte asked again)
        b.grows(held - 1, end);
        assert_eq!(b.frame(), ("grows", 0));
        assert_eq!(b.frame(), ("picture", end));
        // (its worker lets go of the reply just after the frame has the picture)
        b.nothing_more();
        b.ends(held - 1);
        assert_eq!(b.frame(), ("arrived", 0));
        assert_eq!(*b.entry().data, b.file);
        assert_eq!(b.frame(), ("picture", FINISHED));
        b.nothing_more();
    }

    /// Where a part begins is what the server says, not what was asked.
    #[test]
    fn a_part_that_leaves_a_gap_shows_nothing_and_takes_no_memory() {
        let held = Bench::new(0).file.len() / 4;
        let b = Bench::new(held);
        b.shop.grows(&Growing {
            key: KEY,
            status: 206,
            offset: 1 << 62,
            body: &b.file[held..held + 600],
            length: Some(60_000),
        });
        b.nothing_more();
    }

    #[test]
    fn a_pass_never_takes_back_a_decode_that_the_frame_has_not_heard_of() {
        let mut b = Bench::new(0);
        let gate = b.hold_the_workers();
        b.grows(0, b.file.len() / 4);
        // it knows of another one only, whose result it has not taken yet
        let e = b.s.entries.get_mut(&b.id).unwrap();
        (e.decoding, e.filed, e.refs) = (true, 0, 0);
        b.s.recompute_wants();
        assert_eq!(b.shop.queue.len(), 1);
        b.s.entries.get_mut(&b.id).unwrap().decoding = false;
        assert_eq!(b.frame(), ("grows", 0));
        // now it does, and nothing uses the texture any more
        b.s.recompute_wants();
        assert_eq!((b.shop.queue.len(), b.s.decodes, b.entry().decoding), (0, 0, false));
        // seen again: another picture may be made
        b.s.entries.get_mut(&b.id).unwrap().refs = 1;
        b.s.note_usage(&b.id, 700.0);
        b.s.recompute_wants();
        b.grows(0, b.file.len() / 2);
        assert_eq!(b.shop.queue.len(), 1);
        drop(gate);
        assert_eq!(b.frame(), ("grows", 0));
        assert_eq!(b.frame(), ("picture", b.file.len() / 2));
        b.nothing_more();
    }

    #[test]
    fn nothing_is_made_of_a_download_that_ends_at_once_or_is_not_waited_for() {
        let b = Bench::new(0);
        let part = b.file.len() / 4;
        b.shop.on_a_line(1e-9, 0.0);
        assert!(b.grows(0, part) < usize::MAX);
        b.nothing_more();
        let mut b = Bench::new(0);
        b.s.entries.get_mut(&b.id).unwrap().refs = 0;
        b.s.recompute_wants();
        b.grows(0, part);
        b.nothing_more();
        // a mesh, and a request that nobody has a ticket for
        for key in [FETCH_KIND_TEXTURE | 6, 3] {
            let part = Growing {
                key,
                status: 200,
                offset: 0,
                body: &b.file[..part],
                length: None,
            };
            assert_eq!(b.shop.grows(&part), usize::MAX);
        }
        b.nothing_more();
    }

    #[test]
    fn a_reply_slower_than_the_others_is_looked_at() {
        let mut b = Bench::new(0);
        b.shop.on_a_line(1e-9, 0.0);
        let part = b.file.len() / 4;
        b.grows(0, part / 8);
        std::thread::sleep(SURE);
        b.grows(0, part);
        assert_eq!(b.frame(), ("grows", 0));
        assert_eq!(b.frame(), ("picture", part));
        b.nothing_more();
    }

    #[test]
    fn a_reply_that_finishes_nothing_is_shown_only_when_the_rest_is_late() {
        for (trip, shown) in [(0.0, false), (1.0, true)] {
            let mut b = Bench::new(0);
            b.shop.on_a_line(1e-4, trip);
            let part = b.file.len() / 4;
            b.comes(0, part);
            assert_eq!(b.frame(), ("arrived", 0));
            assert_eq!(b.entry().data.len(), part);
            if shown {
                assert_eq!(b.frame(), ("picture", part));
            }
            b.nothing_more();
        }
    }

    #[test]
    fn what_was_held_is_shown_while_the_rest_is_awaited() {
        let held = Bench::new(0).file.len() / 4;
        let mut b = Bench::new(held);
        // (however quick the others were)
        b.shop.on_a_line(1e-9, 0.0);
        b.is_late();
        // one at a time
        b.is_late();
        assert_eq!(b.frame(), ("grows", 0));
        assert_eq!(b.frame(), ("picture", held));
        // the same bytes give nothing better
        b.is_late();
        b.nothing_more();
        b.ends(held);
        assert_eq!(b.frame(), ("arrived", 0));
        assert_eq!(b.frame(), ("picture", FINISHED));
        // it has come
        b.is_late();
        b.nothing_more();
    }

    /// A finer picture of what already shows something is for a worker at rest.
    #[test]
    fn what_shows_something_waits_for_its_rest_while_the_workers_are_busy() {
        let held = Bench::new(0).file.len() / 4;
        let mut b = Bench::new(held);
        let part = held + b.file.len() / 4;
        let e = b.s.entries.get_mut(&b.id).unwrap();
        e.decoded = Some(3);
        e.made_from = FINISHED;
        e.view.clone().unwrap().follow(e);
        let gate = b.hold_the_workers();
        b.is_late();
        b.grows(held, part);
        assert_eq!(b.shop.queue.len(), 0);
        drop(gate);
        let until = Instant::now() + Duration::from_secs(60);
        while b.jobs.spare_workers() == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        b.is_late();
        assert_eq!(b.frame(), ("grows", 0));
        assert_eq!(b.frame(), ("picture", held));
        b.nothing_more();
    }

    #[test]
    fn what_was_held_is_shown_when_the_rest_does_not_come() {
        let held = Bench::new(0).file.len() / 4;
        let mut b = Bench::new(held);
        b.shop.on_a_line(1e-9, 0.0);
        b.fails(false);
        assert!(b.entry().retry_at.is_some() && b.entry().gone, "asked again in ten minutes");
        assert_eq!(b.frame(), ("grows", 0));
        assert_eq!(b.frame(), ("picture", held));
        b.nothing_more();
        // given up by the frame: nobody looks at it
        let mut b = Bench::new(held);
        b.fails(true);
        b.nothing_more();
    }

    /// (or its next first picture would follow the usual rule for ever, which
    /// stops too early at a lossless file)
    #[test]
    fn a_good_reply_makes_its_failures_forgotten() {
        let mut b = Bench::new(4096);
        let e = b.s.entries.get_mut(&b.id).expect("an entry");
        (e.failures, e.gone, e.last_error) = (3, true, Some("status 503".to_owned()));
        b.ends(4096);
        assert_eq!(b.frame(), ("arrived", 0));
        let e = b.entry();
        assert_eq!((e.failures, e.gone, &e.last_error), (0, false, &None));
        assert_eq!(b.frame(), ("picture", FINISHED));
        b.nothing_more();
    }

    #[test]
    fn what_was_held_gives_its_place_to_the_whole_reply() {
        let held = Bench::new(0).file.len() / 4;
        let mut b = Bench::new(held);
        let gate = b.hold_the_workers();
        b.is_late();
        assert_eq!(b.shop.queue.len(), 1);
        b.ends(held);
        drop(gate);
        assert_eq!(b.frame(), ("grows", 0));
        assert_eq!(b.frame(), ("arrived", 1));
        assert_eq!(b.frame(), ("picture", FINISHED));
        b.nothing_more();
    }

    #[test]
    fn a_picture_begun_before_a_refresh_is_not_shown() {
        let mut b = Bench::new(0);
        let gate = b.hold_the_workers();
        b.grows(0, b.file.len() / 4);
        // forgotten meanwhile, before the frame hears of it
        let e = b.s.entries.get_mut(&b.id).unwrap();
        e.forget(7);
        e.fetching = false;
        drop(gate);
        assert_eq!(b.frame(), ("grows", 0));
        assert_eq!((b.s.decodes, b.entry().decoding, b.entry().info), (1, false, None));
        assert_eq!(b.frame(), ("picture", b.file.len() / 4));
        b.nothing_more();
        assert!(b.s.uploads.finest.is_empty());
    }

    /// A new card has everything made again: the record of a shape gives it whole
    /// while its file comes, whose first bytes give a coarser one, then.
    #[test]
    fn the_first_bytes_of_a_file_never_blur_the_shape_of_its_record() {
        let mut b = Bench::new(0);
        let e = b.s.entries.get_mut(&b.id).unwrap();
        (e.keep_pixels, e.want) = (true, 0);
        e.view.as_ref().unwrap().follow(e);
        b.shop.expect(KEY, Bench::ticket(b.id, e));
        let shape = |b: &Bench| b.s.sculpt_map(&b.id).map(|map| (map.width, map.height));
        let mut whole = b.decode(b.id.as_u128());
        (whole.level, whole.work.job.discard, whole.work.job.keep_pixels) = (0, 0, true);
        whole.work.epoch = b.entry().epoch;
        b.files(vec![whole]);
        assert_eq!(b.frame(), ("picture", FINISHED));
        assert_eq!((shape(&b), b.entry().decoded), (Some((512, 512)), None), "not on the card yet");
        b.comes(0, b.file.len() / 4);
        assert_eq!(b.frame(), ("arrived", 0));
        assert_eq!(b.frame(), ("picture", FINISHED), "a coarser one");
        assert_eq!(shape(&b), Some((512, 512)));
        b.nothing_more();
    }

    /// Halved once or twice, it would be of a size that the decoder makes. One
    /// whose header cannot be read claims any.
    #[test]
    fn a_file_that_claims_more_than_a_texture_has_is_refused_at_every_level() {
        let nothing = "nothing";
        for (side, starts, made) in [
            (512, 0x4F, "picture"),
            (512, 0x4E, nothing),
            (16_384, 0x4F, nothing),
            (16_384, 0x4E, nothing),
        ] {
            let mut b = Bench::new(0);
            // (the picture, then its tiles)
            for at in [8, 24] {
                for at in [at, at + 4] {
                    b.file[at..at + 4].copy_from_slice(&u32::to_be_bytes(side));
                }
            }
            b.file[1] = starts;
            let read = aurora_assets::j2k_info(&b.file).map(|i| (i.width, i.height));
            assert_eq!(read, (starts == 0x4F).then_some((side, side)));
            b.files(vec![b.decode(1)]);
            assert_eq!(b.frame().0, made, "{side}, {starts:x}");
        }
    }

    #[test]
    fn a_texture_comes_while_other_jobs_have_the_only_worker() {
        let mut b = Bench::new(0);
        let (started, at_work) = crossbeam_channel::bounded(1);
        let (gate, closed) = crossbeam_channel::bounded::<()>(0);
        b.jobs.execute(move || {
            started.send(()).unwrap();
            let _ = closed.recv();
        });
        at_work.recv_timeout(Duration::from_secs(60)).expect("the worker has it");
        b.ends(0);
        assert_eq!(b.frame(), ("arrived", 0));
        assert_eq!(b.frame(), ("picture", FINISHED));
        drop(gate);
        b.nothing_more();
    }

    #[test]
    fn a_texture_comes_though_the_jobs_before_it_keep_every_worker_they_have() {
        let mut b = Bench::with(0, Jobs::with_parallelism(8));
        let wait = Duration::from_secs(60);
        let (began, begun) = crossbeam_channel::bounded(6);
        let (free, busy) = crossbeam_channel::bounded::<()>(0);
        for _ in 0..6 {
            let (began, busy) = (began.clone(), busy.clone());
            b.jobs.run(move || {
                began.send(()).unwrap();
                let _ = busy.recv();
            });
        }
        for _ in 0..6 {
            begun.recv_timeout(wait).expect("a worker has it");
        }
        // as the meshes of a region: they were there before
        let (end, held) = crossbeam_channel::bounded::<()>(0);
        for _ in 0..40 {
            let held = held.clone();
            b.jobs.run(move || {
                let _ = held.recv();
            });
        }
        b.ends(0);
        assert_eq!(b.shop.queue.len(), 0, "called, and not come");
        drop(free);
        // the first workers to come free, with the calls still behind the jobs
        assert_eq!(b.frame(), ("arrived", 0));
        assert_eq!(b.frame(), ("picture", FINISHED));
        b.files((1..9).map(|id| b.decode(id)).collect());
        // (one of these jobs ends: whoever had it does them all)
        end.send(()).unwrap();
        for _ in 0..8 {
            let result = b.s.finished.as_ref().unwrap().recv_timeout(wait).expect("a result");
            assert!(matches!(result, JobResult::TextureMade { .. }));
        }
        drop(end);
        assert!(b.jobs.finish_for_exit(wait));
        assert_eq!(b.shop.queue.len(), 0);
    }

    #[test]
    fn the_only_worker_gives_its_place_to_the_jobs_that_wait() {
        let wait = Duration::from_secs(60);
        // after one decode when nobody else is at them, at once when the
        // worker lent to the textures is
        for (lent_at_work, left) in [(false, 2), (true, 3)] {
            let b = Bench::new(0);
            let pool = b.hold_a_worker();
            let lent = lent_at_work.then(|| {
                assert_eq!(b.shop.queue.invite(1, 1), 1, "one of the crew");
                b.shop.queue.come();
                b.hold_a_worker()
            });
            if lent.is_none() {
                b.jobs.without_texture_worker();
            }
            // the frame files three decodes, and another job comes
            assert!(b.shop.file_soon((1..4).map(|id| b.decode(id)).collect()).is_empty());
            let (done, other) = crossbeam_channel::bounded(1);
            let shop = b.shop.clone();
            b.jobs.execute(move || done.send(shop.queue.len()).unwrap());
            // the pool's worker is free again
            drop(pool);
            assert_eq!(other.recv_timeout(wait).expect("it had its turn"), left);
            if let Some(lent) = lent {
                b.shop.queue.lose();
                drop(lent);
            }
            // the frames call a worker again until nothing waits
            let until = Instant::now() + wait;
            while b.shop.queue.len() > 0 && Instant::now() < until {
                assert!(b.shop.file_soon(Vec::new()).is_empty());
                std::thread::sleep(Duration::from_millis(1));
            }
            for _ in 0..3 {
                let result = b.s.finished.as_ref().unwrap().recv_timeout(wait).expect("a result");
                assert!(matches!(result, JobResult::TextureMade { .. }));
            }
        }
    }

    #[test]
    fn a_reply_does_not_wait_for_a_worker_that_was_called_and_has_not_come() {
        let b = Bench::new(0);
        let wait = Duration::from_secs(60);
        let (pool, lent) = (b.hold_a_worker(), b.hold_a_worker());
        // the pool's worker is called for a decode, and has a job to end
        assert!(b.shop.file_soon(vec![b.decode(1)]).is_empty());
        assert_eq!(b.shop.queue.len(), 1);
        // the one that is lent comes back: it sees to everything
        drop(lent);
        let until = Instant::now() + wait;
        while !b.jobs.texture_worker_is_free() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        b.ends(0);
        let finished = b.s.finished.as_ref().expect("a shop");
        let results: Vec<_> = (0..3).map(|_| finished.recv_timeout(wait).expect("a result")).collect();
        assert!(matches!(results[0], JobResult::TextureArrived(_)), "the reply first");
        assert!(results[1..].iter().all(|made| matches!(made, JobResult::TextureMade { .. })));
        drop(pool);
    }

    #[test]
    fn a_worker_leaves_the_memory_of_a_lost_device() {
        let b = Bench::new(0);
        let filed: Vec<_> = (1..3).map(|id| b.decode(id)).collect();
        assert_eq!(b.shop.queue.file(filed, 1), 1);
        b.shop.queue.come();
        let (jobs, _results) = Jobs::single_worker();
        let (told, heard) = crossbeam_channel::unbounded();
        let shop = b.shop.clone();
        jobs.call_workers(1, move |crew| {
            let tell = |hands: &Hands<'_>| {
                let order = workshop::Source::next(hands);
                told.send((order.is_some(), hands.outdated())).unwrap();
            };
            let hands = hands(&shop, crew);
            tell(&hands);
            // another device: it takes nothing more with that memory
            shop.stage_in(None);
            tell(&hands);
            let (pool, number) = shop.staging();
            tell(&Hands { pool, number, ..hands });
        });
        for expected in [(true, false), (false, true), (true, false)] {
            assert_eq!(heard.recv_timeout(Duration::from_secs(60)), Ok(expected));
        }
    }

    #[test]
    fn a_picture_counts_from_the_end_of_the_one_before_it() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        for is_profiled in [false, true] {
            let both = |secs| (at(secs), is_profiled.then(|| at(secs)));
            let (taken, timer) = both(2);
            for (ended, counts_from) in [(None, 2), (Some(1), 2), (Some(3), 3)] {
                let began = Began { at: taken, timer }.no_earlier_than(ended.map(at));
                assert_eq!((began.at, began.timer), both(counts_from), "after {ended:?}");
            }
        }
    }

    /// (The times of the pictures are parts of the worker's that have nothing in
    /// common: a busy machine makes them longer, and never more than the whole.)
    #[test]
    fn pictures_made_side_by_side_count_no_more_than_their_worker_spent() {
        let b = Bench::new(0);
        let filed = (1..9).map(|id| Filed { level: 0, ..b.decode(id) });
        assert_eq!(b.shop.queue.file(filed, 1), 1);
        b.shop.queue.come();
        let (jobs, _results) = Jobs::single_worker();
        let (told, heard) = crossbeam_channel::bounded(1);
        let shop = b.shop.clone();
        jobs.call_workers(1, move |crew| {
            let hands = hands(&shop, crew);
            let began = Instant::now();
            // all of them are in hand before the first one is over
            let taken: Vec<_> = std::iter::from_fn(|| workshop::Source::next(&hands)).collect();
            for (number, order) in taken {
                let made = shop.workshop.one(order, &workshop::Nobody);
                workshop::Source::over(&hands, number, made);
            }
            let ended = hands.ended.lock().unwrap().expect("the end of the last one");
            told.send(ended - began).unwrap();
        });
        let spent = heard.recv_timeout(Duration::from_secs(60)).expect("what it spent");
        let mut totals = LoadTotals::default();
        b.s.meter.read_into(&mut totals);
        let counted = Duration::from_micros(totals.make_us + totals.stage_us);
        assert_eq!(totals.decodes(), 8);
        assert!(counted <= spent, "{counted:?} counted of {spent:?}");
    }

    /// Taken before the device was there. Whoever ends it may have staging
    /// memory by then, and goes by what its job says.
    #[test]
    fn a_texture_never_tried_in_blocks_is_not_kept_as_harmed_by_them() {
        let (b, kept) = (Bench::new(0), texture_pack::Bench::new());
        let mut filed = Filed { level: 1, ..b.decode(1) };
        filed.work.job.cache = Some((aurora_assets::j2k_info(&b.file).unwrap(), kept.pack()));
        assert_eq!(b.shop.queue.file([filed], 1), 1);
        b.shop.queue.come();
        let (jobs, _results) = Jobs::single_worker();
        let (told, heard) = crossbeam_channel::bounded(1);
        let shop = b.shop.clone();
        jobs.call_workers(1, move |crew| {
            let hands = hands(&shop, crew);
            let (number, order) = workshop::Source::next(&hands).expect("a decode");
            let is_tried = shop.making.lock().unwrap()[&number].work.job.bc7;
            let want = order.want;
            let made = shop.workshop.one(order, &workshop::Nobody);
            workshop::Source::over(&hands, number, made);
            told.send((want.record, want.bc7, is_tried)).unwrap();
        });
        assert_eq!(heard.recv_timeout(Duration::from_secs(60)), Ok((true, false, false)));
        assert!(!kept.kept(Uuid::from_u128(1)).expect("its record").head.harmed);
    }

    #[test]
    fn a_worker_follows_the_usual_rule_as_the_frame_does() {
        let b = Bench::new(0);
        let info = aurora_assets::j2k_info(&b.file).unwrap();
        for (levels, len) in [(5, 3_000), (5, 20_000), (2, 3_000), (2, 20_000), (0, 60_000)] {
            let info = J2kInfo { levels, ..info };
            let mut e = entry(None, 600.0);
            (e.info, e.data) = (Some(info), Arc::new(b.file[..len].to_vec()));
            let view = View::of(&e);
            e.want = view.wanted(&info, false);
            let made = view.picture((&info, &e.data, false), None, false, None);
            assert_eq!(made, Some(e.usual_picture()), "{levels} halvings, {len} bytes");
        }
    }

    /// A texture comes closer: its next picture begins with the record of the
    /// size under it.
    #[test]
    fn a_finer_picture_begins_with_what_the_one_before_read() {
        let (b, kept) = (Bench::new(0), texture_pack::Bench::new());
        let info = aurora_assets::j2k_info(&b.file).unwrap();
        let from = |level, file: &[u8]| {
            let mut job = b.decode(1).work.job;
            (job.discard, job.cache) = (level, Some((info, kept.pack())));
            b.shop.earlier(&job, file).map(|(_, from)| from)
        };
        let id = Uuid::from_u128(1);
        assert_eq!(from(0, &b.file), None, "nothing is kept");
        for (finest, begins) in [
            (1, [true, false, false]),
            (2, [false, true, false]),
            (3, [false; 3]),
            (0, [false; 3]),
        ] {
            // (or one slow read would have the disk left alone from there on)
            b.shop.on_a_disk_of(0.0);
            kept.keep(id, &b.file, finest, false);
            for (level, begins) in begins.into_iter().enumerate() {
                let expected = begins.then_some(b.file.len());
                assert_eq!(from(level as u8, &b.file), expected, "{level} after {finest}");
            }
        }
        // made while the file was shorter, then of a file that is not this one
        let part = b.file.len() / 2;
        kept.keep_of(id, &b.file, (1, false), &b.file[..part]);
        b.shop.on_a_disk_of(0.0);
        assert_eq!(from(0, &b.file), Some(part));
        let mut other = b.file.clone();
        other[part - 1] ^= 1;
        assert_eq!(from(0, &other), None);
        // a slow disk is not waited for, but what is in memory still is there
        b.shop.reading.saw(0.009);
        assert_eq!(from(0, &b.file), None);
        kept.gives(id, &b.file, (1, false), &b.file);
        assert!(from(0, &b.file).is_some() || !kept.kept(id).unwrap().in_memory());
    }

    #[test]
    fn a_record_on_a_slow_disk_waits_for_the_blocks_in_hand() {
        let b = Bench::new(0);
        let (jobs, _results) = Jobs::single_worker();
        let (told, heard) = crossbeam_channel::unbounded();
        let shop = b.shop.clone();
        let mut record = b.decode(1);
        record.on_disk = true;
        let record = Arc::new(Mutex::new(Some(record)));
        jobs.call_workers(1, move |crew| {
            let hands = hands(&shop, crew);
            let tell = || told.send(workshop::Source::slow(&hands)).unwrap();
            // (a disk that has been fast so far)
            let _ = shop.queue.file([record.lock().unwrap().take().unwrap()], 1);
            tell();
            // it takes 9 ms for one, then answers at once again
            shop.reading.saw(0.009);
            tell();
            (0..8).for_each(|_| shop.reading.saw(0.0));
            tell();
            // slow again, but nothing is to be read
            shop.reading.saw(0.009);
            assert!(shop.queue.next(|| u64::MAX).is_some());
            tell();
        });
        for expected in [false, true, false, false] {
            assert_eq!(heard.recv_timeout(Duration::from_secs(60)), Ok(expected));
        }
    }

    #[test]
    fn a_worker_that_others_wait_for_leaves_after_its_turn() {
        let b = Bench::new(0);
        let filed: Vec<_> = (1..4).map(|id| b.decode(id)).collect();
        assert_eq!(b.shop.queue.file(filed, 1), 1);
        b.shop.queue.come();
        let (jobs, _results) = Jobs::single_worker();
        let (told, heard) = crossbeam_channel::unbounded();
        let (go, wait_for_it) = crossbeam_channel::bounded::<()>(0);
        let shop = b.shop.clone();
        jobs.call_workers(1, move |crew| {
            let hands = hands(&shop, crew);
            let tell = || {
                let taken = workshop::Source::next(&hands).is_some();
                told.send((taken, workshop::Source::leaves(&hands), shop.queue.crew())).unwrap();
            };
            tell();
            let _ = wait_for_it.recv();
            // others wait: a second one is not begun, and it is counted out
            // once only
            tell();
            tell();
        });
        assert_eq!(heard.recv_timeout(Duration::from_secs(60)), Ok((true, false, 1)));
        jobs.execute(|| {});
        drop(go);
        for _ in 0..2 {
            assert_eq!(heard.recv_timeout(Duration::from_secs(60)), Ok((false, true, 0)));
        }
        assert_eq!(b.shop.queue.len(), 2);
    }

    #[test]
    fn a_window_has_its_picture_whatever_the_workers_do() {
        let b = Bench::new(0);
        let expected = aurora_assets::decode_j2k(&b.file, 0).expect("a picture");
        let order = workshop::Order::new(Arc::new(b.file.clone()), 0);
        let check = |shop: &Weak<Shop>| {
            let made = aurora_assets::j2k::Workers::make(&Help(shop.clone()), &order)?.expect("a picture");
            let pixels = made.picture().pixels.as_chunks::<4>().0;
            let same = expected.data.as_chunks::<3>().0.iter().zip(pixels).all(|(a, b)| a[..] == b[..3]);
            Some(same && pixels.len() >= expected.data.len() / 3)
        };
        let shop = Arc::downgrade(&b.shop);
        // the worker has nothing else to do
        assert_eq!(workshop::Crowd::idle(&Free(&b.shop)), 1);
        assert!((0..20).all(|_| check(&shop) == Some(true)));
        // it is busy elsewhere, and called all the same
        let gate = b.hold_the_workers();
        assert_eq!(workshop::Crowd::idle(&Free(&b.shop)), 0);
        assert_eq!(check(&shop), Some(true));
        workshop::Crowd::invite(&Free(&b.shop), 3);
        assert_eq!(b.shop.queue.invite(3, b.shop.most()), 0, "all that there are");
        drop(gate);
        // the scene is gone, and its workers with it
        assert_eq!(check(&Weak::new()), None);
    }

    #[test]
    fn a_part_that_cannot_be_read_costs_the_texture_nothing() {
        let mut b = Bench::new(0);
        b.grows(0, 60);
        b.nothing_more();
        // headers, then a stream that says nothing true
        let part = b.file.len() / 4;
        let whole = b.file.clone();
        let start = whole.windows(2).position(|w| w == [0xff, 0x93]).expect("its data") + 2;
        b.file[start..].fill(0xff);
        b.grows(0, part);
        b.file = whole;
        assert_eq!(b.frame(), ("grows", 0));
        b.frame();
        assert_eq!((b.entry().failures, b.entry().retry_at), (0, None));
        b.nothing_more();
        b.ends(0);
        assert_eq!(b.frame(), ("arrived", 0));
        assert_eq!(b.frame(), ("picture", FINISHED));
        b.nothing_more();
    }
}
