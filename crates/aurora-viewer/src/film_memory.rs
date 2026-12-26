//! The video memory of the Director's offline render (`director_render.rs`):
//! whether a film of a size fits beside what this viewer and the other
//! programs hold, and what the render does when the memory runs short under
//! way. Aurora's own: the Second Life viewer and Firestorm have no such
//! render.
//!
//! A render keeps one set of render targets of the film's size beside the
//! window's, from its first frame to its last (`Backend::aside`). Past the
//! card's memory, Windows moves memory out to the system's while the render
//! thread waits: a frame then took over 3 s, and the driver reset the card
//! (#7154).

use crate::director_render::Resolution;
use crate::snapshot::PASS_OUTPUT_BYTES;
use aurora_render::TargetMemory;
use std::time::{Duration, Instant};

const MB: u64 = 1 << 20;

/// Video memory left free beside a render's peak, for what the rest of the
/// viewer and the other programs take meanwhile, and for the estimate: at
/// least this ([`margin`]).
const MARGIN: u64 = 320 * MB;
/// The margin of a render that takes `peak`: an eighth of it when that is
/// more. A pixel's bytes are measured on the window's set, and a smaller set
/// takes more of them (250 at 2560 x 1416 for 225 at 3200 x 1771).
fn margin(peak: u64) -> u64 {
    MARGIN.max(peak / 8)
}

/// Less than this left during a render: its memory has run short. A render
/// that fitted with [`MARGIN`] does not come near it by itself.
const SHORT: u64 = 64 * MB;
/// This much free again: a render short of memory goes on. Its own targets
/// are still held then, so less than [`MARGIN`].
const AGAIN: u64 = 128 * MB;
/// How long a render short of memory waits for room before it stops.
const WAIT: Duration = Duration::from_secs(70);

/// Bytes a pixel of a film drawn with a shutter takes more: the sum of its
/// sub-frames (aurora-render's shutter.rs, Rgba16Float).
const SHUTTER_BYTES: u64 = 8;

/// The card's memory Windows keeps back. With programs asking for more than
/// the card has, and memory already moved out to the system's, its count of
/// what they hold stopped 236 to 252 MB below the card's size (16 GB).
const KEPT_BACK: u64 = 256 * MB;

/// Bytes of video memory free: the card's, less what every program holds
/// and what Windows keeps back, where that is read (`card`: its size and
/// what they hold, Windows); else what the driver grants this viewer less
/// what it uses (`budget`, below 0 past it). The driver's figure does not follow the other programs: with
/// 8 GB of a 16 GB card held by another one it still granted 12 GB. `None`:
/// neither is known, nothing is checked.
pub fn free(card: Option<(u64, u64)>, budget: Option<i64>) -> Option<u64> {
    match card {
        Some((total, held)) => Some(total.saturating_sub(held).saturating_sub(KEPT_BACK)),
        None => budget.map(|free| free.max(0) as u64),
    }
}

/// The bytes a set of render targets takes for each pixel of a film.
/// `measured`: what the renderer found when it made the window's; else
/// `per_pixel` (`snapshot::pass_bytes_per_pixel`). The world of an upscaled
/// window is drawn at fewer pixels than its anti-aliasing, a film's at its
/// own size: each part counts for the pixels it was made for.
pub fn film_pixel(measured: Option<TargetMemory>, per_pixel: u64) -> u64 {
    measured.map_or(per_pixel, |m| {
        (m.world + m.blend_lists).div_ceil(m.world_pixels.max(1)) + m.taa.div_ceil(m.taa_pixels.max(1)) + PASS_OUTPUT_BYTES
    })
}

/// The window's targets as a film's are to be counted: without the lists of
/// the exact blend order when a film of its size can have none (`lists_fit`,
/// `Renderer::blend_lists_fit`), whether the window has them or not.
pub fn film_targets(measured: Option<TargetMemory>, lists_fit: bool) -> Option<TargetMemory> {
    measured.map(|m| TargetMemory {
        blend_lists: if lists_fit { m.blend_lists } else { 0 },
        ..m
    })
}

/// What a render takes beside what the viewer holds, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Need(u64);

impl Need {
    /// `per_pixel`: [`film_pixel`]; `shutter`: the film's motion blur is on.
    pub fn new(film: (u32, u32), per_pixel: u64, shutter: bool) -> Need {
        let pixels = u64::from(film.0) * u64::from(film.1);
        Need(pixels * (per_pixel + if shutter { SHUTTER_BYTES } else { 0 }))
    }

    pub fn bytes(self) -> u64 {
        self.0
    }

    /// What has to be free to start.
    fn room(self) -> u64 {
        self.0 + margin(self.0)
    }

    /// It fits in `free` bytes, or the memory is not known.
    pub fn fits(self, free: Option<u64>) -> bool {
        free.is_none_or(|free| self.room() <= free)
    }
}

/// A size offered: the choice, and its frames' pixels.
pub type Smaller = (Resolution, (u32, u32));

/// What the Output section says of the memory for the size chosen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fit {
    /// There is room, or the memory is not known.
    #[default]
    Whole,
    /// A render under way waits for room.
    Waits,
    /// A render under way waits while the 3D view is paused: behind past the
    /// driver's budget, or in gaming mode.
    WaitsFront,
    /// It does not fit: megabytes needed and free, and the largest smaller
    /// size offered that does.
    TooLarge {
        need_mb: u64,
        free_mb: u64,
        smaller: Option<Smaller>,
    },
}

impl Fit {
    /// For a render of `need`; `others`: the other sizes offered, with what
    /// each takes.
    pub fn of(free: Option<u64>, need: Need, others: &[(Smaller, Need)]) -> Fit {
        if need.fits(free) {
            return Fit::Whole;
        }
        Fit::TooLarge {
            need_mb: need.room().div_ceil(MB),
            free_mb: free.unwrap_or(0) / MB,
            smaller: others
                .iter()
                .filter(|(_, other)| other.0 < need.0 && other.fits(free))
                .max_by_key(|(_, other)| other.0)
                .map(|(choice, _)| *choice),
        }
    }
}

/// What the render does with this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// Film frames may be asked.
    Enough,
    /// None is asked: it waits for room.
    Wait,
    /// The room did not come back: the render stops.
    Stop,
}

/// The memory watched during a render: once it runs short, no film frame is
/// asked until [`AGAIN`] is free.
#[derive(Debug, Default)]
pub struct Watch {
    short_since: Option<Instant>,
}

impl Watch {
    /// The render waits for room.
    pub fn waits(&self) -> bool {
        self.short_since.is_some()
    }

    /// Each frame of the viewer, with the memory free as last read.
    pub fn update(&mut self, free: Option<u64>, now: Instant) -> Room {
        let enough = match self.short_since {
            Some(_) => AGAIN,
            None => SHORT,
        };
        if free.is_none_or(|free| free >= enough) {
            self.short_since = None;
            return Room::Enough;
        }
        let since = *self.short_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= WAIT {
            Room::Stop
        } else {
            Room::Wait
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;
    /// #7154's film, as measured: 863 MB a set.
    const SIZE: (u32, u32) = (2560, 1418);
    const PER_PIXEL: u64 = 249;

    fn need() -> Need {
        Need::new(SIZE, PER_PIXEL, false)
    }

    #[test]
    fn an_upscaled_window_does_not_make_a_film_look_larger() {
        let pixels = 2560 * 1440;
        let window = |ratio: u64| TargetMemory {
            world: 200 * pixels / (ratio * ratio),
            world_pixels: pixels / (ratio * ratio),
            taa: 40 * pixels,
            taa_pixels: pixels,
            blend_lists: 0,
        };
        assert_eq!(film_pixel(Some(window(1)), PER_PIXEL), 240 + PASS_OUTPUT_BYTES);
        // the world at half the window's width and height: the film's frames
        // take as much
        assert_eq!(film_pixel(Some(window(2)), PER_PIXEL), 240 + PASS_OUTPUT_BYTES);
        // the exact blend order's lists count
        let lists = TargetMemory {
            blend_lists: 100 * pixels,
            ..window(1)
        };
        assert_eq!(film_pixel(Some(lists), PER_PIXEL), 340 + PASS_OUTPUT_BYTES);
        // nothing measured, or no targets at all yet
        assert_eq!(film_pixel(None, PER_PIXEL), PER_PIXEL);
        assert_eq!(film_pixel(Some(TargetMemory::default()), PER_PIXEL), PASS_OUTPUT_BYTES);
    }

    #[test]
    fn a_film_too_large_for_the_exact_blend_lists_does_not_count_them() {
        let window = TargetMemory {
            world: 200,
            world_pixels: 1,
            blend_lists: 108,
            ..Default::default()
        };
        let pixel = |fit| film_pixel(film_targets(Some(window), fit), PER_PIXEL);
        assert_eq!(pixel(true), 308 + PASS_OUTPUT_BYTES);
        assert_eq!(pixel(false), 200 + PASS_OUTPUT_BYTES);
        assert_eq!(film_targets(None, true), None);
    }

    #[test]
    fn a_render_takes_one_set_of_the_films_size() {
        assert_eq!(need().bytes() / MB, 862);
        assert!(Need::new((1920, 1080), PER_PIXEL, false).bytes() < need().bytes());
        // the motion blur's sum besides
        assert_eq!(Need::new(SIZE, PER_PIXEL, true).bytes() - need().bytes(), 2560 * 1418 * 8);
    }

    #[test]
    fn a_render_fits_with_its_margin() {
        assert_eq!(margin(GB), MARGIN);
        assert_eq!(margin(8 * GB), GB);
        // the card of #7154: 10 GB, 6.9 held by the viewer, 1.1 by others
        assert!(need().fits(Some(2 * GB)));
        assert!(need().fits(Some(need().room())));
        assert!(!need().fits(Some(need().room() - 1)));
        assert!(!need().fits(Some(0)));
        // the memory not known: as before
        assert!(need().fits(None));
    }

    #[test]
    fn a_size_too_large_names_the_largest_that_fits() {
        let [hd, qhd, uhd] = [
            (Resolution::Hd, (1920, 1080)),
            (Resolution::Qhd, (2560, 1440)),
            (Resolution::Uhd, (3840, 2160)),
        ];
        let sizes = [hd, qhd, uhd].map(|choice| (choice, Need::new(choice.1, PER_PIXEL, false)));
        let need = sizes[2].1;
        assert_eq!(Fit::of(Some(need.room()), need, &sizes), Fit::Whole);
        let too_large = |free: u64| match Fit::of(Some(free), need, &sizes) {
            Fit::TooLarge { need_mb, free_mb, smaller } => {
                assert_eq!((need_mb, free_mb), (need.room().div_ceil(MB), free / MB));
                smaller
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(too_large(sizes[1].1.room()), Some(qhd));
        assert_eq!(too_large(sizes[1].1.room() - 1), Some(hd));
        assert_eq!(too_large(100 * MB), None);
        assert_eq!(Fit::of(None, need, &sizes), Fit::Whole);
    }

    #[test]
    fn what_the_other_programs_hold_counts() {
        // 8 GB held by another program on a 16 GB card, 12 GB by the viewer:
        // the driver still granted it 190 MB more
        assert_eq!(free(Some((16 * GB, 20 * GB)), Some(190 << 20)), Some(0));
        assert_eq!(free(Some((16 * GB, 15 * GB)), Some(5 << 30)), Some(GB - KEPT_BACK));
        assert_eq!(free(None, Some(3 << 30)), Some(3 * GB));
        assert_eq!(free(None, Some(-5)), Some(0), "past the budget");
        assert_eq!(free(None, None), None);
    }

    #[test]
    fn a_card_filled_by_another_program_is_short() {
        // the 16 GB card of the measurement, asked for more than it has
        for held in [15796, 15812] {
            let left = free(Some((16048 * MB, held * MB)), None);
            assert_eq!(Watch::default().update(left, Instant::now()), Room::Wait, "{held} MB held");
        }
    }

    #[test]
    fn the_card_of_the_report_takes_its_film() {
        // #7154: 10051 MB, 6928 held by the viewer and 1146 by others; the
        // highest settings, measured: 392 bytes a pixel, a peak of 1580 MB
        let card = |held: u64| free(Some((10051 * MB, held * MB)), None);
        assert!(Need::new(SIZE, 392, false).fits(card(6928 + 1146)));
        let left = card(6928 + 1146 + 1580);
        assert_eq!(Watch::default().update(left, Instant::now()), Room::Enough);
    }

    #[test]
    fn a_render_short_of_memory_waits_then_goes_on_or_stops() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut watch = Watch::default();
        assert_eq!(watch.update(Some(4 * GB), at(0)), Room::Enough);
        // its own set made: what it left is enough
        assert_eq!(watch.update(Some(SHORT), at(100)), Room::Enough);
        assert_eq!(watch.update(None, at(150)), Room::Enough);
        // another program took the rest
        assert_eq!(watch.update(Some(10 * MB), at(200)), Room::Wait);
        assert!(watch.waits());
        assert_eq!(watch.update(Some(AGAIN - 1), at(900)), Room::Wait, "not enough yet");
        assert_eq!(watch.update(Some(AGAIN), at(1000)), Room::Enough);
        assert!(!watch.waits());
        // short, then no reading: the wait does not go on behind it
        assert_eq!(watch.update(Some(0), at(2500)), Room::Wait);
        assert_eq!(watch.update(None, at(2600)), Room::Enough);
        assert_eq!(watch.update(Some(SHORT), at(100_000)), Room::Enough);
        // short again, and for good
        let short = at(200_000);
        assert_eq!(watch.update(Some(0), short), Room::Wait);
        assert_eq!(watch.update(Some(SHORT), short + WAIT - Duration::from_millis(1)), Room::Wait);
        assert_eq!(watch.update(Some(SHORT), short + WAIT), Room::Stop);
    }
}
