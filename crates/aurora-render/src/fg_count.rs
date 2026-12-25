//! How many frames DLSS frame generation makes for each one drawn: the
//! user's choice (`RenderSettings::dlss_fg_frames`), and fewer where the card, its
//! library or the rate the frames are shown at does not carry it. One rule
//! for Linux's sl-ngx and Windows' Streamline.
//!
//! The rate shown has a ceiling: the frame rate limit, and the screen's
//! rate under vertical sync. At a count n above it the viewer draws
//! 1/(n + 1) of the ceiling, however fast the card is, so a high count on a
//! slow screen buys nothing and costs the hand: at 60 a second, 6x would draw 10. The
//! count is therefore the most that keeps the drawn frames at
//! [`DRAWN_FLOOR`] under that ceiling. Only the ceiling decides, never the
//! rate measured: a scene the card draws slowly keeps the user's choice, and
//! the count does not change with every heavy corner.

use std::sync::atomic::{AtomicU32, Ordering};

/// The most frames generated for one drawn that DLSS makes (6x).
pub const FG_FRAMES_MOST: u32 = 5;

/// Drawn frames a second below which no count above one goes. The controls
/// answer at the drawn rate, and the picture shown is a drawn frame late.
const DRAWN_FLOOR: f32 = 30.0;

/// What a drawn rate may miss [`DRAWN_FLOOR`] by: a screen of "120 Hz" runs at 119.88,
/// a quarter of which is 29.97.
const FLOOR_SLACK: f32 = 0.5;

/// Why fewer frames are generated than the user chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FgFewer {
    /// the card and its driver make no more
    Card,
    /// what shows the frames takes one: an sl-ngx from before multi frame
    /// generation, or the viewer's own two presents
    Presenter,
    /// the video memory has no room for more of their images
    Memory,
    /// more would leave too few drawn frames at the rate shown (the
    /// frame rate limit, or the screen's rate under vertical sync)
    Rate,
}

/// The frames generated for one drawn, and why they are fewer than chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FgCount {
    pub frames: u32,
    pub fewer: Option<FgFewer>,
}

/// What holds the rate the frames are shown at: the frame rate limit (0:
/// none) and the rate of the window's screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FgRate {
    pub limit: f32,
    pub screen_hz: f32,
}

impl FgRate {
    /// The ceiling of that rate (0: none), presenting under vertical sync
    /// (`vsync`: Linux's frame generation, whatever the setting) or not
    /// (Windows', which NVIDIA supports without it only).
    pub(crate) fn ceiling(self, vsync: bool) -> f32 {
        match (self.limit >= 1.0, vsync && self.screen_hz >= 1.0) {
            (true, true) => self.limit.min(self.screen_hz),
            (true, false) => self.limit,
            (false, true) => self.screen_hz,
            (false, false) => 0.0,
        }
    }
}

/// The count for the user's `chosen` one: `card` the most the card makes,
/// None where that is not known (an sl-ngx that cannot say, or not asked
/// yet: one, which every card with frame generation makes), `presenter`
/// the most what shows them takes, `shown` the ceiling of the rate they are
/// shown at (0: none). At least one: frame generation is on, and
/// 2x is not refused for a slow screen.
pub(crate) fn count(chosen: u32, card: Option<u32>, presenter: u32, shown: f32) -> FgCount {
    let chosen = chosen.clamp(1, FG_FRAMES_MOST);
    let rate = if shown >= 1.0 {
        // (shown / (n + 1) at the floor)
        ((shown / (DRAWN_FLOOR - FLOOR_SLACK)) as u32).saturating_sub(1)
    } else {
        u32::MAX
    };
    // (of two that allow the same, the one the user can do nothing about)
    [
        card.map_or((1, FgFewer::Presenter), |most| (most, FgFewer::Card)),
        (presenter, FgFewer::Presenter),
        (rate, FgFewer::Rate),
    ]
    .into_iter()
    .fold(
        FgCount {
            frames: chosen,
            fewer: None,
        },
        |least, (most, why)| {
            let most = most.max(1);
            if most < least.frames {
                FgCount {
                    frames: most,
                    fewer: Some(why),
                }
            } else {
                least
            }
        },
    )
}

/// `AURORA_DLSS_FG_FRAMES` for a test: frames generated for one drawn
/// whatever the setting and the rate they are shown at (1 for 2x, 3 for 4x).
pub(crate) fn forced() -> Option<u32> {
    static N: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *N.get_or_init(|| parse(&std::env::var("AURORA_DLSS_FG_FRAMES").ok()?))
}

fn parse(value: &str) -> Option<u32> {
    value.trim().parse().ok().filter(|n| (1..=FG_FRAMES_MOST).contains(n))
}

/// The frames generated for one drawn that are asked for: the setting,
/// unless `AURORA_DLSS_FG_FRAMES` says otherwise.
pub fn dlss_fg_frames_wanted(setting: u32) -> u32 {
    forced().unwrap_or(setting).clamp(1, FG_FRAMES_MOST)
}

/// The most the card makes, and the most what shows the frames takes, as
/// DLSS said when it started (0: not yet).
static CARD: AtomicU32 = AtomicU32::new(0);
static PRESENTER: AtomicU32 = AtomicU32::new(0);

#[cfg_attr(not(feature = "dlss"), allow(dead_code, reason = "builds with DLSS only"))]
pub(crate) fn set_most(card: Option<u32>, presenter: u32) {
    // (a card said to make none is one that makes no more than one)
    CARD.store(card.map_or(0, |most| most.max(1)), Ordering::Relaxed);
    PRESENTER.store(presenter, Ordering::Relaxed);
}

/// The two, for [`count`]: one while not known.
pub(crate) fn most() -> (Option<u32>, u32) {
    let card = CARD.load(Ordering::Relaxed);
    ((card > 0).then_some(card), PRESENTER.load(Ordering::Relaxed).max(1))
}

/// Why `frames` generated for one drawn cannot be had here whatever the
/// frame rate (Preferences greys it); None when they can, or before DLSS
/// has said.
pub fn dlss_fg_frames_blocked(frames: u32) -> Option<FgFewer> {
    if PRESENTER.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let (card, presenter) = most();
    count(frames, card, presenter, 0.0).fewer
}

/// The count in effect on the last window frame, None while frame generation
/// does not run on it.
static RUNNING: std::sync::Mutex<Option<FgCount>> = std::sync::Mutex::new(None);

pub(crate) fn set_running(count: Option<FgCount>) {
    *RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = count;
}

/// The frames generated for one drawn on the last window frame, None while
/// frame generation does not run: known with the frame, where the rates
/// measured (`FgStatus::per_drawn`) come a second later. The frame rate
/// limit is divided by it.
pub fn dlss_fg_count() -> Option<FgCount> {
    *RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANY: Option<u32> = Some(FG_FRAMES_MOST);
    const ALL: u32 = FG_FRAMES_MOST;

    fn at(chosen: u32, shown: f32) -> (u32, Option<FgFewer>) {
        let c = count(chosen, ANY, ALL, shown);
        (c.frames, c.fewer)
    }

    #[test]
    fn the_choice_stands_with_nothing_in_its_way() {
        for chosen in 1..=FG_FRAMES_MOST {
            assert_eq!(at(chosen, 0.0), (chosen, None), "no ceiling");
            assert_eq!(at(chosen, 240.0), (chosen, None));
        }
        // a settings file by hand
        assert_eq!(at(0, 0.0), (1, None));
        assert_eq!(at(9, 0.0), (FG_FRAMES_MOST, None));
    }

    #[test]
    fn the_drawn_frames_stay_at_thirty_under_the_rate_shown() {
        use FgFewer::Rate;
        // (ceiling, the most generated)
        for (shown, most) in [
            (59.94, 1),
            (60.0, 1),
            (90.0, 2),
            (119.88, 3),
            (120.0, 3),
            (144.0, 3),
            (165.0, 4),
            (179.82, 5),
            (240.0, 5),
        ] {
            for chosen in 1..=FG_FRAMES_MOST {
                let want = if chosen > most { (most, Some(Rate)) } else { (chosen, None) };
                assert_eq!(at(chosen, shown), want, "{chosen} at {shown}");
            }
            assert!(shown / (most + 1) as f32 >= DRAWN_FLOOR - FLOOR_SLACK, "{shown}");
        }
    }

    #[test]
    fn the_test_variable_takes_a_count_dlss_makes() {
        assert_eq!(parse(" 3 "), Some(3));
        for no in ["", "0", "6", "-1", "2x"] {
            assert_eq!(parse(no), None, "{no:?}");
        }
    }

    #[test]
    fn the_ceiling_is_the_limit_and_the_screen_under_vertical_sync() {
        let at = |limit, screen_hz| FgRate { limit, screen_hz };
        assert_eq!(at(60.0, 120.0).ceiling(true), 60.0);
        assert_eq!(at(200.0, 120.0).ceiling(true), 120.0);
        assert_eq!(at(0.0, 120.0).ceiling(true), 120.0);
        assert_eq!(at(200.0, 120.0).ceiling(false), 200.0);
        assert_eq!(at(0.0, 120.0).ceiling(false), 0.0, "none");
        assert_eq!(FgRate::default().ceiling(true), 0.0, "not told yet");
    }

    #[test]
    fn two_times_is_never_refused() {
        assert_eq!(at(1, 24.0), (1, None), "a slow screen");
        assert_eq!(at(5, 24.0), (1, Some(FgFewer::Rate)));
        assert_eq!(count(1, Some(0), 0, 0.0), FgCount { frames: 1, fewer: None });
    }

    #[test]
    fn what_the_card_and_the_presenter_take() {
        use FgFewer::{Card, Presenter, Rate};
        let c = |card, presenter, shown| {
            let c = count(5, card, presenter, shown);
            (c.frames, c.fewer)
        };
        assert_eq!(c(Some(1), ALL, 0.0), (1, Some(Card)), "an RTX 40");
        assert_eq!(c(Some(3), ALL, 0.0), (3, Some(Card)));
        assert_eq!(c(None, 1, 0.0), (1, Some(Presenter)), "an sl-ngx from before");
        assert_eq!(c(ANY, 1, 0.0), (1, Some(Presenter)), "the viewer's own two presents");
        // the least of them, and the card named where two allow the same
        assert_eq!(c(Some(3), ALL, 90.0), (2, Some(Rate)));
        assert_eq!(c(Some(1), 1, 60.0), (1, Some(Card)));
        assert_eq!(c(Some(3), ALL, 120.0), (3, Some(Card)));
    }
}
