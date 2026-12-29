//! What photo the viewer was drawing, for the crash report: five reports
//! lost an NVIDIA card in a photo's frame of 10 s or more and none said
//! which photo (#6687, #7002, #6646, #6832, #6916).
//!
//! Written to `photo.txt` in the session folder by the main thread, before
//! each part's frame is asked of the renderer, so that a card that never
//! comes back, or a render thread held by it, finds the part already on
//! disk; then again when the photo ends and when the card's time for a part
//! is known. A few hundred bytes a part. The last photo and the last preview
//! are kept apart: the photo window draws its preview again right after a
//! photo. At the loss that begins a run of losses the file is copied
//! ([`keep_at_loss`]), as the state is (`super::STATE_AT_LOSS`).
//!
//! Numbers and fixed words only: never a place, a person or a path. What is
//! read back is parsed whole, and the rows are written from the parsed
//! values.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use aurora_render::SnapshotTime;

use super::summary::state_value;

/// The last photo and the last preview.
const PHOTO: &str = "photo.txt";
/// The same as they stood at the loss that began the last run of losses,
/// after a line `at=<Unix seconds>`.
const PHOTO_AT_LOSS: &str = "photo-at-loss.txt";
/// A photo that ended longer before the loss or the end is not told.
const JUST_ENDED_S: u64 = 120;
/// Between two tries of a write that failed while nothing changes: it is
/// the main thread's.
const RETRY: Duration = Duration::from_secs(1);

/// Defines an enum written to the file by a fixed word.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $word:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($(#[$vdoc])* $variant),+ }
        impl $name {
            #[cfg(test)]
            const ALL: &[$name] = &[$($name::$variant),+];
            fn word(self) -> &'static str {
                match self { $($name::$variant => $word),+ }
            }
            fn read(word: &str) -> Option<Self> {
                match word { $($word => Some($name::$variant),)+ _ => None }
            }
        }
    };
}

words! {
    /// What the photo is for.
    Kind {
        Disk = "disk",
        Freeze = "freeze-frame",
        Inventory = "inventory",
        Profile = "profile",
        Postcard = "postcard",
        Outfit = "outfit",
        Portrait = "portrait",
        /// The six faces of a 360° snapshot, then its panorama.
        Pano = "360",
        /// The photo window's preview.
        Preview = "preview",
        PortraitPreview = "portrait-preview",
        /// An attachable item's automatic picture.
        InventoryImage = "inventory-image",
        /// Its preview in the picture editor.
        InventoryImagePreview = "inventory-image-preview",
    }
}

impl Kind {
    fn preview(self) -> bool {
        matches!(
            self,
            Kind::Preview | Kind::PortraitPreview | Kind::InventoryImagePreview
        )
    }

    fn text(self) -> &'static str {
        match self {
            Kind::Disk => "photo to disk",
            Kind::Freeze => "freeze frame",
            Kind::Inventory => "photo to the inventory",
            Kind::Profile => "photo to the profile",
            Kind::Postcard => "photo by e-mail",
            Kind::Outfit => "outfit picture",
            Kind::Portrait => "outfit portrait",
            Kind::Pano => "360 snapshot",
            Kind::Preview => "the photo window's preview",
            Kind::PortraitPreview => "the outfit portrait's preview",
            Kind::InventoryImage => "an item's automatic picture",
            Kind::InventoryImagePreview => "its preview",
        }
    }
}

words! {
    /// How a photo ended.
    End {
        Drawn = "drawn",
        /// Given up as the card was found lost: it was under way.
        Lost = "lost",
        Memory = "memory",
        Late = "late",
        NoPicture = "no-picture",
        /// Given up by the user or the window (a 360° snapshot), or another
        /// photo took its place (a preview).
        Abandoned = "abandoned",
        /// Waits for the 3D drawing, paused: nothing of it is on the card.
        Waiting = "waiting",
    }
}

/// The frame of the photo asked of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The whole photo drawn small first, for the depth its parts share.
    Depth,
    /// Part (or face) `n` of the photo's, from 1.
    Part(u32),
    /// The panorama of a 360° snapshot, made from its faces.
    Panorama,
}

/// A photo, with what it was planned on.
#[derive(Debug, Clone, PartialEq)]
pub struct Photo {
    /// [`new_id`]: what a photo's GPU times come back with, and what tells
    /// it from another begun in the same second.
    pub id: u32,
    pub kind: Kind,
    /// The picture's size (a 360° snapshot's panorama).
    pub size: (u32, u32),
    /// Drawn at this many times that size.
    pub supersample: u32,
    /// How many times taller it is than the view's image of it
    /// (`snapshot::viewfinder_scale`), in hundredths: the contact shadows
    /// take as many times more samples a pixel.
    pub scale: u32,
    pub parts: u32,
    pub step: Step,
    /// Times it was planned again in smaller parts, one having come back
    /// black or not at all.
    pub again: u32,
    /// The pixels the step draws, its guard bands included.
    pub pass: (u32, u32),
    /// The GPU time that step is estimated to take from the frames before
    /// (ms; None: the card gives no times), and what a part is planned
    /// within.
    pub planned_ms: Option<u32>,
    pub limit_ms: Option<u32>,
    /// What costs in it, as `State::effects` words.
    pub effects: String,
    /// The photo quality raises the graphics settings.
    pub quality: bool,
    /// The driver's budget less what the viewer used, before the photo
    /// (negative past the budget), and what the step's targets are
    /// expected to take (MB).
    pub free_mb: Option<i64>,
    pub need_mb: Option<u64>,
}

impl Photo {
    /// The step's size, and what it is estimated to take: `per_pixel` bytes
    /// of video memory a pixel, `cost` a pixel's GPU time.
    pub fn set_pass(&mut self, pass: (u32, u32), per_pixel: u64, cost: &crate::snapshot::GpuCost) {
        let pixels = u64::from(pass.0) * u64::from(pass.1);
        self.pass = pass;
        self.planned_ms = cost.pass_ms(pixels).map(|ms| ms.round() as u32);
        self.need_mb = Some(pixels.saturating_mul(per_pixel) >> 20);
    }
}

/// A photo as noted: its times and its last measure.
#[derive(Debug, Clone, PartialEq)]
struct Noted {
    photo: Photo,
    /// When its first step was asked, and this one (Unix seconds).
    began: u64,
    step_began: u64,
    ended: Option<(u64, End)>,
    /// The card's time for the last of its steps measured (ms), and the
    /// size that step drew.
    took: Option<(u32, (u32, u32))>,
}

#[derive(Debug, Default)]
struct Notes {
    photo: Option<Noted>,
    preview: Option<Noted>,
    /// The last time read: the renderer repeats it until the next.
    read: Option<SnapshotTime>,
    /// The file could not be written then: tried again [`RETRY`] later.
    unsaved: Option<Instant>,
}

static NOTES: Mutex<Notes> = Mutex::new(Notes {
    photo: None,
    preview: None,
    read: None,
    unsaved: None,
});

impl Notes {
    fn slot(&mut self, preview: bool) -> &mut Option<Noted> {
        if preview { &mut self.preview } else { &mut self.photo }
    }

    /// `first`: the photo's first step, or it starts over.
    fn step(&mut self, photo: Photo, first: bool, now: u64) {
        let preview = photo.kind.preview();
        let slot = self.slot(preview);
        let before = slot.take().filter(|_| !first);
        *slot = Some(Noted {
            photo,
            began: before.as_ref().map_or(now, |b| b.began),
            step_began: now,
            ended: None,
            took: before.and_then(|b| b.took),
        });
    }

    /// Whether anything changed.
    fn end(&mut self, preview: bool, end: End, now: u64) -> bool {
        match self.slot(preview) {
            // (one that waited, then was given up, ended then)
            Some(noted) if noted.ended.is_none_or(|(_, was)| was == End::Waiting && end != End::Waiting) => {
                noted.ended = Some((now, end));
                true
            }
            _ => false,
        }
    }

    /// Whether it is news of the photo: a time not read yet, of one of its
    /// own frames (not a preview's, a film's nor an earlier photo's).
    fn measured(&mut self, reading: SnapshotTime) -> bool {
        if self.read.replace(reading) == Some(reading) {
            return false;
        }
        match &mut self.photo {
            Some(noted) if noted.photo.id == reading.id && reading.ms.is_finite() => {
                noted.took = Some((reading.ms.max(0.0).round() as u32, reading.size));
                true
            }
            _ => false,
        }
    }

    /// Writes them when they `changed`, always at once (a step's frame is
    /// asked next), or when the last write failed [`RETRY`] ago: the file
    /// would go on telling a photo that ended as under way.
    fn save(&mut self, dir: &Path, changed: bool, now: Instant) {
        if changed || self.unsaved.is_some_and(|at| now.saturating_duration_since(at) >= RETRY) {
            self.unsaved = (!write(dir, PHOTO, &self.text())).then_some(now);
        }
    }

    fn text(&self) -> String {
        [&self.photo, &self.preview]
            .into_iter()
            .flatten()
            .map(|noted| noted.line() + "\n")
            .collect()
    }
}

/// A number no other photo of the session has; 0 is nobody's.
pub fn new_id() -> u32 {
    static LAST: AtomicU32 = AtomicU32::new(0);
    LAST.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}

/// Before the frame of a photo's step is asked of the renderer.
pub fn step(photo: Photo, first: bool) {
    change(|notes| {
        notes.step(photo, first, super::unix_now());
        true
    });
}

/// The photo, or the preview, under way ended or waits. Nothing for one
/// that ended before.
pub fn ended(preview: bool, end: End) {
    change(|notes| notes.end(preview, end, super::unix_now()));
}

/// The GPU time of the last photo frame measured (`RenderStats::gpu_snapshot`),
/// given every frame.
pub fn measured(reading: Option<SnapshotTime>) {
    change(|notes| reading.is_some_and(|reading| notes.measured(reading)));
}

fn change(apply: impl FnOnce(&mut Notes) -> bool) {
    let Ok(mut notes) = NOTES.lock() else { return };
    let changed = apply(&mut notes);
    if let Some(session) = super::SESSION.get() {
        notes.save(&session.dir, changed, Instant::now());
    }
}

/// Written apart then renamed, as `alive.txt`: never read half written.
/// Whether it was.
fn write(dir: &Path, name: &str, text: &str) -> bool {
    let pending = dir.join("photo.pending");
    std::fs::write(&pending, text).is_ok() && std::fs::rename(pending, dir.join(name)).is_ok()
}

/// A loss begins a run of losses: the photo as it stands is this loss's,
/// in place of an earlier run's.
pub(super) fn keep_at_loss(dir: &Path, now: u64) {
    let _ = std::fs::remove_file(dir.join(PHOTO_AT_LOSS));
    if let Ok(text) = super::read_limited(&dir.join(PHOTO), 4096) {
        write(dir, PHOTO_AT_LOSS, &format!("at={now}\n{text}"));
    }
}

fn pair((w, h): (u32, u32)) -> String {
    format!("{w}x{h}")
}

fn read_pair(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

impl Noted {
    /// One line of `key=value`, the keys of what is not known left out.
    fn line(&self) -> String {
        use std::fmt::Write;
        let p = &self.photo;
        let step = match p.step {
            Step::Depth => "depth".to_owned(),
            Step::Part(n) => n.to_string(),
            Step::Panorama => "panorama".to_owned(),
        };
        let mut out = format!(
            "kind={} id={} size={} supersample={} scale={} parts={} step={step} again={} pass={} quality={} began={} step_began={}",
            p.kind.word(),
            p.id,
            pair(p.size),
            p.supersample,
            p.scale,
            p.parts,
            p.again,
            pair(p.pass),
            u8::from(p.quality),
            self.began,
            self.step_began,
        );
        let mut optional = |key: &str, value: Option<String>| {
            if let Some(value) = value {
                let _ = write!(out, " {key}={value}");
            }
        };
        optional("planned_ms", p.planned_ms.map(|v| v.to_string()));
        optional("limit_ms", p.limit_ms.map(|v| v.to_string()));
        optional("free_mb", p.free_mb.map(|v| v.to_string()));
        optional("need_mb", p.need_mb.map(|v| v.to_string()));
        optional("effects", (!p.effects.is_empty()).then(|| p.effects.clone()));
        optional("took_ms", self.took.map(|(ms, _)| ms.to_string()));
        optional("took_pass", self.took.map(|(_, size)| pair(size)));
        optional("ended", self.ended.map(|(at, _)| at.to_string()));
        optional("end", self.ended.map(|(_, end)| end.word().to_owned()));
        out
    }

    /// None for a line that does not hold every value in its own shape.
    fn read(line: &str) -> Option<Self> {
        let values: Vec<(&str, &str)> = line.split(' ').map(|part| part.split_once('=')).collect::<Option<_>>()?;
        let text = |key: &str| values.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
        fn number<T: std::str::FromStr>(value: Option<&str>) -> Option<Option<T>> {
            match value {
                Some(v) => v.parse().ok().map(Some),
                None => Some(None),
            }
        }
        Some(Noted {
            photo: Photo {
                id: number(text("id"))??,
                kind: Kind::read(text("kind")?)?,
                size: read_pair(text("size")?)?,
                supersample: number(text("supersample"))??,
                scale: number(text("scale"))??,
                parts: number(text("parts"))??,
                step: match text("step")? {
                    "depth" => Step::Depth,
                    "panorama" => Step::Panorama,
                    n => Step::Part(n.parse().ok()?),
                },
                again: number(text("again"))??,
                pass: read_pair(text("pass")?)?,
                planned_ms: number(text("planned_ms"))?,
                limit_ms: number(text("limit_ms"))?,
                effects: match text("effects") {
                    Some(words) => state_value(words)?,
                    None => String::new(),
                },
                quality: text("quality")? == "1",
                free_mb: number(text("free_mb"))?,
                need_mb: number(text("need_mb"))?,
            },
            began: number(text("began"))??,
            step_began: number(text("step_began"))??,
            took: match (text("took_ms"), text("took_pass")) {
                (Some(ms), Some(pass)) => Some((ms.parse().ok()?, read_pair(pass)?)),
                _ => None,
            },
            ended: match (text("ended"), text("end")) {
                (Some(at), Some(end)) => Some((at.parse().ok()?, End::read(end)?)),
                _ => None,
            },
        })
    }

    /// Under way at `at`, or ended just before.
    fn told(&self, at: Option<u64>) -> bool {
        match (self.ended, at) {
            // (still to be drawn, however long it has waited)
            (Some((_, End::Waiting)), _) => true,
            (Some((ended, _)), Some(at)) => at.saturating_sub(ended) <= JUST_ENDED_S,
            _ => true,
        }
    }

    /// What the photo was and where it stood at `at`, `when` in words.
    fn what(&self, at: Option<u64>, when: &str) -> String {
        let p = &self.photo;
        let one = if p.kind == Kind::Pano { "face" } else { "part" };
        let mut out = format!("{}, {} x {}", p.kind.text(), p.size.0, p.size.1);
        if p.supersample > 1 {
            out.push_str(&format!(" (drawn at {} times that size)", p.supersample));
        }
        if p.again > 0 {
            out.push_str(&format!(
                ", planned again {} time(s) after a {one} came back black or not at all",
                p.again
            ));
        }
        let step = match p.step {
            Step::Depth => format!("the whole photo's depth, before its {} {one}(s)", p.parts),
            Step::Part(n) => format!("{one} {n} of {}", p.parts),
            Step::Panorama => format!("the panorama, after its {} {one}s", p.parts),
        };
        let ago = |since: u64| at.map_or(String::new(), |at| format!(" {} s", at.saturating_sub(since)));
        out.push_str(&match self.ended {
            None => format!(": {step} under way, asked{} before {when}", ago(self.step_began)),
            Some((_, End::Lost)) => format!(
                ": {step} under way when the card was lost, asked{} before {when}",
                ago(self.step_began)
            ),
            Some((ended, End::Drawn)) => format!(
                ": drawn in {} {one}(s) and {} s, ended{} before {when}",
                p.parts,
                ended.saturating_sub(self.began),
                ago(ended)
            ),
            Some((ended, end)) => {
                let why = match end {
                    End::Memory => "given up, the video memory was full",
                    End::Late => "given up, no answer in time",
                    End::Abandoned => "given up before its end",
                    End::Waiting => "waiting for the paused 3D drawing",
                    _ => "given up, no picture came back",
                };
                format!(": {why} at {step},{} before {when}", ago(ended))
            }
        });
        out
    }

    /// What it was planned to cost, and what a part of it cost.
    fn cost(&self) -> String {
        let p = &self.photo;
        let megapixels = |(w, h): (u32, u32)| f64::from(w) * f64::from(h) / 1e6;
        let mut out = format!(
            "{} x {} drawn at once ({:.1} Mpx), {:.2} times the height of the view",
            p.pass.0,
            p.pass.1,
            megapixels(p.pass),
            f64::from(p.scale) / 100.0
        );
        out.push_str(&match (p.planned_ms, p.limit_ms) {
            (Some(ms), Some(limit)) => format!("; GPU time estimated {ms} ms, parts planned within {limit} ms"),
            (Some(ms), None) => format!("; GPU time estimated {ms} ms"),
            (None, _) => "; GPU time not estimated".to_owned(),
        });
        out.push_str(&match self.took {
            Some((ms, pass)) => format!("; the last one measured took {ms} ms ({:.1} Mpx)", megapixels(pass)),
            // (a preview's own time is not followed)
            None if p.kind.preview() => String::new(),
            None => "; none measured yet".to_owned(),
        });
        if !p.effects.is_empty() {
            out.push_str(&format!("; {}", p.effects));
        }
        out.push_str(if p.quality { "; photo quality on" } else { "; photo quality off" });
        out
    }

    fn memory(&self) -> Option<String> {
        let p = &self.photo;
        let free = p.free_mb.map(|mb| format!("{mb} free before the photo"));
        let need = p.need_mb.map(|mb| format!("about {mb} needed for what is drawn at once"));
        match (free, need) {
            (Some(free), Some(need)) => Some(format!("{free}, {need}")),
            (free, need) => free.or(need),
        }
    }

    /// The three in one row, for a preview or a second photo.
    fn whole(&self, at: Option<u64>, when: &str) -> String {
        let memory = self.memory().map(|m| format!("; video memory (MB): {m}")).unwrap_or_default();
        format!("{}; {}{memory}", self.what(at, when), self.cost())
    }
}

/// The photo and the preview of a file, and the time of its `at=` line.
#[derive(Debug, Default, PartialEq)]
struct Read {
    photo: Option<Noted>,
    preview: Option<Noted>,
    at: Option<u64>,
}

fn read(dir: &Path, name: &str) -> Read {
    let mut out = Read::default();
    for line in super::read_limited(&dir.join(name), 8192).unwrap_or_default().lines() {
        if let Some(at) = line.strip_prefix("at=") {
            out.at = at.parse().ok();
        } else if let Some(noted) = Noted::read(line) {
            let slot = if noted.photo.kind.preview() {
                &mut out.preview
            } else {
                &mut out.photo
            };
            *slot = Some(noted);
        }
    }
    out
}

/// The report's rows. `ended_lost`: the session ended on a loss, so the
/// photo at the loss that began the last run of losses comes first, as the
/// "GPU work at the loss" row; the last photo follows when it is a later
/// one. `end`: when the session ended.
pub(super) fn rows(dir: &Path, ended_lost: bool, end: Option<u64>) -> Vec<(&'static str, String)> {
    const AT_LOSS: &str = "the loss was noticed";
    const AT_END: &str = "the end";
    let last = read(dir, PHOTO);
    let at_loss = if ended_lost { read(dir, PHOTO_AT_LOSS) } else { Read::default() };
    let told = |noted: Option<Noted>, at: Option<u64>| noted.filter(|n| n.told(at));
    let mut rows = Vec::new();
    for (at_first, latest, later_row) in [
        (at_loss.photo, last.photo, "Photo after that loss"),
        (at_loss.preview, last.preview, "Photo preview after that loss"),
    ] {
        let first = told(at_first, at_loss.at);
        let later = told(latest, end).filter(|n| first.as_ref().is_none_or(|f| f.photo.id != n.photo.id));
        let (main, at, when) = match &first {
            Some(first) => (Some(first), at_loss.at, AT_LOSS),
            None => (later.as_ref(), end, AT_END),
        };
        match main {
            Some(main) if main.photo.kind.preview() => rows.push(("Photo preview", main.whole(at, when))),
            Some(main) => {
                rows.push(("Photo", main.what(at, when)));
                rows.push(("Photo cost", main.cost()));
                if let Some(memory) = main.memory() {
                    rows.push(("Photo video memory (MB)", memory));
                }
            }
            None => {}
        }
        if first.is_some()
            && let Some(later) = &later
        {
            rows.push((later_row, later.whole(end, AT_END)));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(kind: Kind) -> Photo {
        Photo {
            id: 0,
            kind,
            size: (3840, 2160),
            supersample: 2,
            scale: 241,
            parts: 6,
            step: Step::Part(3),
            again: 0,
            pass: (2688, 2304),
            planned_ms: Some(480),
            limit_ms: Some(500),
            effects: "contact-shadows,aa-msaa8,blend-exact4".into(),
            quality: true,
            free_mb: Some(3030),
            need_mb: Some(1205),
        }
    }

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-crash-photo-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn a_photo_under_way_is_read_back_from_its_file_as_it_was_noted() {
        for &kind in Kind::ALL {
            for step in [Step::Depth, Step::Part(3), Step::Panorama] {
                for ended in std::iter::once(None).chain(End::ALL.iter().map(|&end| Some((1010, end)))) {
                    let noted = Noted {
                        photo: Photo {
                            id: 41,
                            step,
                            ..photo(kind)
                        },
                        began: 1000,
                        step_began: 1005,
                        ended,
                        took: Some((512, (2688, 2304))),
                    };
                    assert_eq!(Noted::read(&noted.line()), Some(noted.clone()), "{}", noted.line());
                }
            }
        }
        // a card that gives neither times nor memory
        let bare = Noted {
            photo: Photo {
                planned_ms: None,
                limit_ms: None,
                effects: String::new(),
                quality: false,
                free_mb: None,
                need_mb: None,
                ..photo(Kind::Disk)
            },
            began: 1,
            step_began: 1,
            ended: None,
            took: None,
        };
        assert_eq!(Noted::read(&bare.line()), Some(bare.clone()));
        assert_eq!(bare.memory(), None);
        assert!(bare.cost().contains("GPU time not estimated; none measured yet; photo quality off"));
    }

    #[test]
    fn a_line_with_anything_else_in_it_is_not_published() {
        let line = Noted {
            photo: photo(Kind::Disk),
            began: 1,
            step_began: 1,
            ended: None,
            took: None,
        }
        .line();
        assert!(Noted::read(&line).is_some());
        for (from, to) in [
            ("kind=disk", "kind=C:\\Users\\Private\\photo.png"),
            ("size=3840x2160", "size=Private"),
            ("effects=contact-shadows", "effects=Private-Region"),
            ("step=3", "step=Private"),
            ("free_mb=3030", "free_mb=Private"),
            ("parts=6", "parts=6 Private"),
        ] {
            assert_eq!(Noted::read(&line.replace(from, to)), None, "{to}");
        }
    }

    #[test]
    fn the_preview_drawn_after_a_photo_leaves_the_photo_told() {
        let mut notes = Notes::default();
        notes.step(photo(Kind::Freeze), true, 100);
        assert!(notes.end(false, End::Drawn, 112));
        notes.step(photo(Kind::Preview), true, 113);
        assert_eq!(notes.photo.as_ref().unwrap().ended, Some((112, End::Drawn)));
        assert_eq!(notes.text().lines().count(), 2);
        // the second end of a photo is no news, nor one with none under way
        assert!(!notes.end(false, End::Lost, 120));
        assert!(!Notes::default().end(false, End::Lost, 120));
    }

    #[test]
    fn a_photo_that_waits_goes_on_or_is_given_up() {
        let mut notes = Notes::default();
        notes.step(photo(Kind::Disk), true, 100);
        assert!(notes.end(false, End::Waiting, 105));
        assert!(!notes.end(false, End::Waiting, 106), "said once, not every frame");
        notes.step(photo(Kind::Disk), false, 110);
        let noted = notes.photo.clone().unwrap();
        assert_eq!((noted.began, noted.step_began, noted.ended), (100, 110, None));
        notes.end(false, End::Waiting, 111);
        assert!(notes.end(false, End::Lost, 112));
        assert_eq!(notes.photo.unwrap().ended, Some((112, End::Lost)));
    }

    fn time(id: u32, ms: f32) -> SnapshotTime {
        SnapshotTime {
            id,
            size: (2688, 2304),
            ms,
        }
    }

    #[test]
    fn only_the_photo_s_own_frames_give_its_time() {
        let own = |id| Photo { id, ..photo(Kind::Disk) };
        let mut notes = Notes::default();
        notes.step(own(7), true, 100);
        assert!(!notes.measured(time(6, 90.0)), "the photo's before it, of the same size");
        assert!(!notes.measured(time(0, 3.0)), "a film's");
        assert!(notes.measured(time(7, 12_312.3)));
        assert_eq!(notes.photo.as_ref().unwrap().took, Some((12_312, (2688, 2304))));
        assert!(!notes.measured(time(7, 12_312.3)), "written once");
        // kept from one part to the next, and read just after the end
        notes.step(own(7), false, 101);
        assert!(notes.photo.as_ref().unwrap().took.is_some());
        notes.end(false, End::Drawn, 102);
        assert!(notes.measured(time(7, 300.0)));
        // not kept from one photo to the next
        notes.step(own(8), true, 103);
        assert_eq!(notes.photo.as_ref().unwrap().took, None);
        assert!(!notes.measured(time(7, 301.0)));
    }

    #[test]
    fn a_loss_in_a_photo_names_it_and_the_later_photo_of_the_recovery() {
        let dir = scratch();
        assert!(rows(&dir, true, Some(2000)).is_empty(), "no photo, no row");
        let mut notes = Notes::default();
        notes.step(photo(Kind::Preview), true, 990);
        notes.end(true, End::Abandoned, 1000);
        notes.step(photo(Kind::Disk), true, 1000);
        notes.measured(time(0, 512.4));
        notes.end(false, End::Lost, 1011);
        write(&dir, PHOTO, &notes.text());
        keep_at_loss(&dir, 1011);
        let mut told = rows(&dir, true, Some(1015));
        let preview = told.split_off(3);
        assert_eq!(
            told,
            vec![
                (
                    "Photo",
                    "photo to disk, 3840 x 2160 (drawn at 2 times that size): part 3 of 6 under way when the card was lost, \
                     asked 11 s before the loss was noticed"
                        .to_owned()
                ),
                (
                    "Photo cost",
                    "2688 x 2304 drawn at once (6.2 Mpx), 2.41 times the height of the view; GPU time estimated 480 ms, \
                     parts planned within 500 ms; the last one measured took 512 ms (6.2 Mpx); \
                     contact-shadows,aa-msaa8,blend-exact4; photo quality on"
                        .to_owned()
                ),
                (
                    "Photo video memory (MB)",
                    "3030 free before the photo, about 1205 needed for what is drawn at once".to_owned()
                ),
            ]
        );
        assert_eq!((preview[0].0, preview.len()), ("Photo preview", 1));
        assert!(
            preview[0]
                .1
                .contains("given up before its end at part 3 of 6, 11 s before the loss was noticed"),
            "{preview:?}"
        );
        // after the recovery, another photo until the end
        let numbered = |id, kind| Photo { id, ..photo(kind) };
        notes.step(numbered(1, Kind::Preview), true, 1030);
        notes.end(true, End::Drawn, 1031);
        // (the clock set back: it begins in the second the lost one did)
        notes.step(numbered(2, Kind::Freeze), true, 1000);
        notes.step(numbered(2, Kind::Freeze), false, 1040);
        write(&dir, PHOTO, &notes.text());
        let told = rows(&dir, true, Some(1050));
        assert!(told[0].1.starts_with("photo to disk"), "{told:?}");
        let after = told
            .iter()
            .find(|(field, _)| *field == "Photo after that loss")
            .expect("the later photo");
        assert!(after.1.starts_with("freeze frame, 3840 x 2160"), "{after:?}");
        assert!(after.1.contains("part 3 of 6 under way, asked 10 s before the end"), "{after:?}");
        let after = &told.last().unwrap();
        assert_eq!(after.0, "Photo preview after that loss");
        assert!(after.1.contains("ended 19 s before the end"), "{after:?}");
        // a session that ended otherwise tells its last photo only
        let told = rows(&dir, false, Some(1050));
        assert!(told[0].1.starts_with("freeze frame"), "{told:?}");
        assert!(told.iter().all(|(field, _)| !field.ends_with("after that loss")));
        // a later run of losses with no photo drops this one's
        std::fs::remove_file(dir.join(PHOTO)).unwrap();
        keep_at_loss(&dir, 5000);
        assert!(rows(&dir, true, Some(5001)).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_photo_ended_long_before_the_end_is_not_told() {
        let dir = scratch();
        let mut notes = Notes::default();
        notes.step(photo(Kind::Pano), true, 1000);
        notes.end(false, End::Drawn, 1009);
        write(&dir, PHOTO, &notes.text());
        let told = rows(&dir, false, Some(1020));
        assert!(
            told[0].1.ends_with("drawn in 6 face(s) and 9 s, ended 11 s before the end"),
            "{told:?}"
        );
        assert!(rows(&dir, false, Some(1009 + JUST_ENDED_S + 1)).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_photo_still_waiting_is_told_however_long_it_waited() {
        let dir = scratch();
        let mut notes = Notes::default();
        notes.step(photo(Kind::Disk), true, 1000);
        notes.end(false, End::Waiting, 1000);
        write(&dir, PHOTO, &notes.text());
        let told = rows(&dir, false, Some(1000 + 10 * JUST_ENDED_S));
        assert!(told[0].1.contains("waiting for the paused 3D drawing at part 3 of 6"), "{told:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_write_that_failed_is_tried_again() {
        let dir = scratch();
        let gone = dir.join("not-there-yet");
        let start = Instant::now();
        let mut notes = Notes::default();
        notes.step(photo(Kind::Disk), true, 1000);
        notes.end(false, End::Drawn, 1009);
        notes.save(&gone, true, start);
        std::fs::create_dir(&gone).unwrap();
        notes.save(&gone, false, start + RETRY / 2);
        assert!(!gone.join(PHOTO).exists(), "not at every frame");
        notes.save(&gone, false, start + RETRY);
        assert_eq!(std::fs::read_to_string(gone.join(PHOTO)).unwrap(), notes.text());
        // once written, no more
        std::fs::remove_file(gone.join(PHOTO)).unwrap();
        notes.save(&gone, false, start + 9 * RETRY);
        assert!(!gone.join(PHOTO).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
