//! Measure of texture loading (the AV plan, leaving JPEG2000 after the
//! download): what the decode jobs cost, and one log line
//! per loading episode — from the first disk read, fetch or decode until
//! nothing is left to do — with its duration, its decodes, the bytes
//! downloaded and the disk cache hits. That line is the "time until
//! everything is loaded" compared between builds, and with Firestorm at the
//! same place.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// An episode ends once nothing has been fetched, read, decoded or waiting
/// for the GPU for this long (a retry delay or the next wave of objects
/// does not cut it in two).
const IDLE_ENDS: Duration = Duration::from_secs(2);
/// Episodes below both are not worth a line: a few textures appearing as
/// the camera turns.
const WORTH_DECODES: u64 = 200;
const WORTH_TIME: Duration = Duration::from_secs(5);
/// A progress line this often while an episode runs.
const PROGRESS_EVERY: Duration = Duration::from_secs(10);

/// Totals since the start. The decode fields come from the jobs
/// ([`DecodeMeter`]); the others are counted by the main thread.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LoadTotals {
    /// Decodes by discard level actually applied (0 = full resolution).
    pub by_discard: [u64; 6],
    /// Decodes of a texture that was already shown at a coarser level.
    pub again: u64,
    /// Pixels of the decoded levels (before the mips).
    pub pixels: u64,
    /// From when a worker takes a texture (the read of its record included), or
    /// ended the one before if that is later, to its pixels, their mips and
    /// their BC7 blocks. A large one that several workers share counts once.
    pub make_us: u64,
    /// Decodes whose texture went to the GPU as BC7 blocks.
    pub compressed: u64,
    /// Pick mask and CPU-side staging, including waits for a mapped region
    /// and its write lock. GPU copies run later.
    pub stage_us: u64,
    pub fetched_bytes: u64,
    pub replies: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    /// Decodes of a record of the disk cache, which take several times less
    /// than those of the file.
    pub kept: u64,
    /// Decodes of a file that began with what its record had of the size under
    /// the one wanted (`Shop::earlier`).
    pub resumed: u64,
    /// Decodes of a texture that showed nothing, made smaller than wanted to
    /// begin with (texture_turn.rs). Another one of each follows.
    pub small: u64,
    /// Downloaded textures that showed their first pixels, and the time
    /// each waited for them since its first request, in milliseconds.
    pub first_shown: u64,
    pub first_wait_ms: u64,
    /// First requests sent before the size on screen was known: at the
    /// same rank as every other, and for the smallest range.
    pub first_blind: u64,
    /// The same weighted by the area each covers on screen, in pixels: how
    /// long a pixel of a new texture stays without its picture.
    pub first_area: u64,
    pub first_area_wait: u64,
    /// First pictures that could be made of textures that nothing showed
    /// (`TextureStreamer::unseen`); those made once something did, and the
    /// time that each took from there, in milliseconds; those made because the
    /// workers had nothing else to do.
    pub first_waited: u64,
    pub first_woken: u64,
    pub first_woken_ms: u64,
    pub first_let_out: u64,
}

impl LoadTotals {
    pub fn decodes(&self) -> u64 {
        self.by_discard.iter().sum()
    }

    fn since(&self, start: &LoadTotals) -> LoadTotals {
        let mut by_discard = self.by_discard;
        for (d, s) in by_discard.iter_mut().zip(start.by_discard) {
            *d -= s;
        }
        LoadTotals {
            by_discard,
            again: self.again - start.again,
            pixels: self.pixels - start.pixels,
            make_us: self.make_us - start.make_us,
            compressed: self.compressed - start.compressed,
            stage_us: self.stage_us - start.stage_us,
            fetched_bytes: self.fetched_bytes - start.fetched_bytes,
            replies: self.replies - start.replies,
            cache_hits: self.cache_hits - start.cache_hits,
            cache_misses: self.cache_misses - start.cache_misses,
            kept: self.kept - start.kept,
            resumed: self.resumed - start.resumed,
            small: self.small - start.small,
            first_shown: self.first_shown - start.first_shown,
            first_wait_ms: self.first_wait_ms - start.first_wait_ms,
            first_blind: self.first_blind - start.first_blind,
            first_area: self.first_area - start.first_area,
            first_area_wait: self.first_area_wait - start.first_area_wait,
            first_waited: self.first_waited - start.first_waited,
            first_woken: self.first_woken - start.first_woken,
            first_woken_ms: self.first_woken_ms - start.first_woken_ms,
            first_let_out: self.first_let_out - start.first_let_out,
        }
    }

    /// A texture whose first picture waited shows it, `wait` after something
    /// showed the texture.
    pub fn woken(&mut self, wait: Duration) {
        self.first_woken += 1;
        self.first_woken_ms += wait.as_millis() as u64;
    }

    /// A downloaded texture covering `px` pixels on screen showed its first
    /// pixels `wait` after its first request.
    pub fn first_pixels(&mut self, wait: Duration, px: f32) {
        let ms = wait.as_millis() as u64;
        let side = px.clamp(16.0, 2048.0) as u64;
        self.first_shown += 1;
        self.first_wait_ms += ms;
        self.first_area += side * side;
        self.first_area_wait += side * side * ms;
    }

    /// The log line of an episode (`running`: still under way) that took
    /// `took` and left `loaded` of `total` textures loaded.
    pub fn describe(&self, took: Duration, running: bool, (loaded, total): (usize, usize)) -> String {
        let s = |us: u64| us as f64 / 1e6;
        format!(
            "texture load{}: {:.1} s, {loaded}/{total} textures loaded; {} decodes ({} of a texture already shown, {} made small first, {} compressed to BC7; discard 0..5: {:?}), \
             {:.1} Mpx; decode jobs {:.1} s (staging {:.1}); \
             downloaded {:.1} MB in {} replies; disk cache {} hits / {} misses, {} made from their record, {} begun with that of a smaller size; \
             first pixels of {} downloaded textures {:.2} s after their request on average, {:.2} s weighted by their size on screen \
             ({} asked before that size was known); \
             first pictures put off as nothing showed their texture: {}, of which {} made {:.2} s on average after something did, \
             {} when the workers had nothing else to do",
            if running { " (running)" } else { "" },
            took.as_secs_f64(),
            self.decodes(),
            self.again,
            self.small,
            self.compressed,
            self.by_discard,
            self.pixels as f64 / 1e6,
            s(self.make_us + self.stage_us),
            s(self.stage_us),
            self.fetched_bytes as f64 / 1e6,
            self.replies,
            self.cache_hits,
            self.cache_misses,
            self.kept,
            self.resumed,
            self.first_shown,
            self.first_wait_ms as f64 / 1e3 / self.first_shown.max(1) as f64,
            self.first_area_wait as f64 / 1e3 / self.first_area.max(1) as f64,
            self.first_blind,
            self.first_waited,
            self.first_woken,
            self.first_woken_ms as f64 / 1e3 / self.first_woken.max(1) as f64,
            self.first_let_out,
        )
    }
}

/// What the decode jobs spent, summed since the start; shared with them.
#[derive(Default)]
pub struct DecodeMeter {
    by_discard: [AtomicU64; 6],
    pixels: AtomicU64,
    make_us: AtomicU64,
    compressed: AtomicU64,
    stage_us: AtomicU64,
    kept: AtomicU64,
    resumed: AtomicU64,
}

impl DecodeMeter {
    /// One finished decode job: the level it decoded, the time its picture
    /// and then its staging took, and whether the texture leaves as BC7
    /// blocks.
    pub fn add(&self, discard: u8, pixels: u64, make: Duration, stage: Duration, compressed: bool) {
        let us = |d: Duration| d.as_micros() as u64;
        self.by_discard[usize::from(discard.min(5))].fetch_add(1, Ordering::Relaxed);
        self.pixels.fetch_add(pixels, Ordering::Relaxed);
        self.make_us.fetch_add(us(make), Ordering::Relaxed);
        self.compressed.fetch_add(u64::from(compressed), Ordering::Relaxed);
        self.stage_us.fetch_add(us(stage), Ordering::Relaxed);
    }

    /// One of them was of a record of the disk cache.
    pub fn of_a_record(&self) {
        self.kept.fetch_add(1, Ordering::Relaxed);
    }

    /// One of them begins with a record ([`LoadTotals::resumed`]).
    pub fn begins_with_a_record(&self) {
        self.resumed.fetch_add(1, Ordering::Relaxed);
    }

    /// How many were ([`LoadTotals::kept`]).
    pub fn kept(&self) -> u64 {
        self.kept.load(Ordering::Relaxed)
    }

    /// The jobs' part of `totals`.
    pub fn read_into(&self, totals: &mut LoadTotals) {
        for (t, a) in totals.by_discard.iter_mut().zip(&self.by_discard) {
            *t = a.load(Ordering::Relaxed);
        }
        totals.pixels = self.pixels.load(Ordering::Relaxed);
        totals.make_us = self.make_us.load(Ordering::Relaxed);
        totals.compressed = self.compressed.load(Ordering::Relaxed);
        totals.stage_us = self.stage_us.load(Ordering::Relaxed);
        totals.kept = self.kept();
        totals.resumed = self.resumed.load(Ordering::Relaxed);
    }
}

/// What [`LoadWatch`] has to say about the episode under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadReport {
    /// From the first busy frame to the first idle one (to now while it runs).
    pub took: Duration,
    /// What the episode added to the totals.
    pub added: LoadTotals,
    /// The episode is over; else this is a progress line.
    pub done: bool,
}

/// Follows the loading episodes, frame after frame.
#[derive(Default)]
pub struct LoadWatch {
    started: Option<(Instant, LoadTotals)>,
    idle_since: Option<Instant>,
    /// Last progress line of the episode under way (its start before any).
    reported: Option<Instant>,
}

impl LoadWatch {
    /// `busy`: something is being read, fetched, decoded or waits for the
    /// GPU. Returns the line to log, if any: the progress of the episode
    /// under way every [`PROGRESS_EVERY`] (a busy region never comes to
    /// rest: a few downloads are always in flight), or a finished episode
    /// worth a line. `totals` is only read for those and when an episode
    /// starts.
    pub fn step(&mut self, now: Instant, busy: bool, totals: impl FnOnce() -> LoadTotals) -> Option<LoadReport> {
        if busy {
            self.idle_since = None;
            let Some((start, at_start)) = &self.started else {
                self.started = Some((now, totals()));
                self.reported = Some(now);
                return None;
            };
            if self.reported.is_some_and(|t| now.duration_since(t) < PROGRESS_EVERY) {
                return None;
            }
            self.reported = Some(now);
            return Some(LoadReport {
                took: now.duration_since(*start),
                added: totals().since(at_start),
                done: false,
            });
        }
        self.started.as_ref()?;
        let idle = *self.idle_since.get_or_insert(now);
        if now.duration_since(idle) < IDLE_ENDS {
            return None;
        }
        self.end(idle, totals)
    }

    /// Ends the episode under way at `now`, if there is one: the arrival in
    /// another region starts a new one, with its own counts.
    pub fn cut(&mut self, now: Instant, totals: impl FnOnce() -> LoadTotals) -> Option<LoadReport> {
        let last_busy = self.idle_since.unwrap_or(now);
        self.end(last_busy, totals)
    }

    fn end(&mut self, last_busy: Instant, totals: impl FnOnce() -> LoadTotals) -> Option<LoadReport> {
        self.idle_since = None;
        self.reported = None;
        let (start, at_start) = self.started.take()?;
        let took = last_busy.duration_since(start);
        let added = totals().since(&at_start);
        (added.decodes() >= WORTH_DECODES || took >= WORTH_TIME).then_some(LoadReport { took, added, done: true })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn totals(decodes: u64) -> LoadTotals {
        LoadTotals {
            by_discard: [decodes, 0, 0, 0, 0, 0],
            ..Default::default()
        }
    }

    fn done(took_ms: u64, decodes: u64) -> Option<LoadReport> {
        Some(LoadReport {
            took: Duration::from_millis(took_ms),
            added: totals(decodes),
            done: true,
        })
    }

    #[test]
    fn episode_runs_from_the_first_busy_frame_to_the_last() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = LoadWatch::default();
        assert_eq!(w.step(at(0), false, || totals(0)), None);
        assert_eq!(w.step(at(100), true, || totals(50)), None);
        assert_eq!(w.step(at(7_000), true, || unreachable!("read for a line only")), None);
        // idle, but not for long enough yet
        assert_eq!(w.step(at(7_100), false, || unreachable!()), None);
        assert_eq!(w.step(at(9_000), false, || unreachable!()), None);
        assert_eq!(w.step(at(9_100), false, || totals(1050)), done(7_000, 1000));
        // over: nothing more until the next busy frame
        assert_eq!(w.step(at(20_000), false, || unreachable!()), None);
    }

    #[test]
    fn a_short_pause_does_not_cut_an_episode() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = LoadWatch::default();
        w.step(at(0), true, || totals(0));
        assert_eq!(w.step(at(1_000), false, || unreachable!()), None);
        assert_eq!(w.step(at(2_500), true, || unreachable!()), None);
        assert_eq!(w.step(at(6_000), false, || unreachable!()), None);
        assert_eq!(w.step(at(8_000), false, || totals(10)), done(6_000, 10));
    }

    #[test]
    fn small_episodes_are_not_reported() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = LoadWatch::default();
        w.step(at(0), true, || totals(0));
        w.step(at(500), false, || unreachable!());
        assert_eq!(w.step(at(2_500), false, || totals(12)), None);
        // many decodes in a short time are
        w.step(at(3_000), true, || totals(12));
        w.step(at(3_400), false, || unreachable!());
        assert_eq!(w.step(at(5_400), false, || totals(12 + WORTH_DECODES)), done(400, WORTH_DECODES));
    }

    #[test]
    fn a_region_that_never_rests_gets_progress_lines() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let running = |took_ms: u64, decodes: u64| {
            Some(LoadReport {
                took: Duration::from_millis(took_ms),
                added: totals(decodes),
                done: false,
            })
        };
        let mut w = LoadWatch::default();
        w.step(at(0), true, || totals(100));
        assert_eq!(w.step(at(9_900), true, || unreachable!()), None);
        assert_eq!(w.step(at(10_000), true, || totals(600)), running(10_000, 500));
        assert_eq!(w.step(at(19_000), true, || unreachable!()), None);
        assert_eq!(w.step(at(20_500), true, || totals(900)), running(20_500, 800));
        // the next episode counts its own ten seconds
        assert_eq!(w.step(at(23_000), false, || totals(900)), None);
        assert_eq!(w.step(at(25_000), false, || totals(900)), done(23_000, 800));
        w.step(at(26_000), true, || totals(900));
        assert_eq!(w.step(at(31_000), true, || unreachable!()), None);
    }

    #[test]
    fn an_arrival_ends_the_episode_under_way() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = LoadWatch::default();
        assert_eq!(w.cut(at(0), || unreachable!()), None);
        w.step(at(0), true, || totals(0));
        w.step(at(4_000), true, || unreachable!());
        assert_eq!(w.cut(at(6_000), || totals(700)), done(6_000, 700));
        // idle when the cut comes: up to the first idle frame
        w.step(at(7_000), true, || totals(700));
        w.step(at(13_000), false, || unreachable!());
        assert_eq!(w.cut(at(14_000), || totals(705)), done(6_000, 5));
        assert_eq!(w.cut(at(15_000), || unreachable!()), None);
    }

    #[test]
    fn meter_and_line() {
        let m = DecodeMeter::default();
        let ms = Duration::from_millis;
        m.add(0, 1 << 20, ms(140), ms(30), true);
        m.add(9, 1 << 10, ms(20), ms(10), false);
        let mut totals = LoadTotals {
            again: 1,
            small: 4,
            fetched_bytes: 2_500_000,
            replies: 3,
            cache_hits: 1,
            cache_misses: 1,
            first_waited: 9,
            first_let_out: 5,
            ..Default::default()
        };
        for _ in 0..7 {
            m.of_a_record();
        }
        m.begins_with_a_record();
        m.read_into(&mut totals);
        totals.woken(ms(100));
        totals.woken(ms(300));
        // a small texture shown at once, a large one after two round trips
        totals.first_pixels(Duration::from_millis(200), 100.0);
        totals.first_pixels(Duration::from_millis(600), 300.0);
        assert_eq!(totals.by_discard, [1, 0, 0, 0, 0, 1]);
        assert_eq!((totals.make_us, totals.stage_us), (160_000, 40_000));
        assert_eq!(
            totals.describe(Duration::from_millis(12_340), false, (2, 3)),
            "texture load: 12.3 s, 2/3 textures loaded; 2 decodes (1 of a texture already shown, 4 made small first, 1 compressed to BC7; discard 0..5: [1, 0, 0, 0, 0, 1]), \
             1.0 Mpx; decode jobs 0.2 s (staging 0.0); \
             downloaded 2.5 MB in 3 replies; disk cache 1 hits / 1 misses, 7 made from their record, 1 begun with that of a smaller size; \
             first pixels of 2 downloaded textures 0.40 s after their request on average, 0.56 s weighted by their size on screen \
             (0 asked before that size was known); \
             first pictures put off as nothing showed their texture: 9, of which 2 made 0.20 s on average after something did, \
             5 when the workers had nothing else to do"
        );
        assert!(
            totals
                .describe(Duration::ZERO, true, (0, 0))
                .starts_with("texture load (running): 0.0 s, ")
        );
    }
}
