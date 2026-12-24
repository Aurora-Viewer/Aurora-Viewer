// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! When the renderer cannot be created at startup (no graphics card can
//! draw the window, Vulkan missing), the viewer used to log it and exit
//! with its window still hidden: nothing on screen, no crash report, since
//! it is no crash (#894, a tester with the integrated GPU disabled in
//! Device Manager). It now says so in a native message box, with what to
//! try and where the log is. The Legacy Viewer does the same when its
//! renderer cannot start: `LLUserWarningMsg::show(MBVideoDrvErr)` in
//! LLViewerWindow's constructor (indra/newview/llviewerwindow.cpp), a native
//! box asking to update or reinstall the video driver.
//!
//! A device lost during the start is no missing card but a crash, which ended
//! in a Rust panic (#1892): the same box, and a crash report after it.
//!
//! A card whose video memory is full before the window's interface can be
//! drawn (another viewer or a game holding it, #3867) gets a box of its own:
//! no driver to update there, only programs to close. Before, egui-wgpu's
//! renderer panicked on its first refused buffer.
//!
//! A card that is there but lacks a feature Aurora needs (descriptor
//! indexing, #6148) gets its own words too: the card's name, what it lacks,
//! and the driver of the card's maker to install, since the one from the
//! computer's maker or Windows Update can be older or come without Vulkan.
//! Where Vulkan showed the card only through Microsoft's Dozen (Vulkan on
//! Direct3D 12, `aurora_render::vulkan_drivers`), the box says that at this
//! start Vulkan reached it through no driver of the card's maker: the
//! generic advice (two cards, an AMD and NVIDIA laptop) did not fit, and
//! only the raw error said why. It does not say the PC has none: the
//! loader's driver variables, set by the user, can hide one.
//! Where Dozen was let in beside another GPU driver
//! (`AURORA_VULKAN_DRIVERS=keep`) and its card is the one named, the box
//! says only that this card went through Dozen, and that the other driver
//! failed too (`adapter_choice::Driver`).
//!
//! Where Vulkan lists no card at all while Windows has one turned on
//! (`gpu_driver::present`, #4190: an RTX card and a virtual monitor), the
//! box names that card, says that its Vulkan driver is missing or does not
//! work, and which website has it: the generic advice did not say that the
//! card was there.
//!
//! Each box ends with where this start's lines can be read ([`Log`]): the
//! viewer's log, or, when `logging::init` could not create it (a logs
//! folder that cannot be written) or a write to it failed (a full disk
//! lets it be created, then refuses what is written), the crash session's
//! copy under the same rule, said to be
//! one that may go once the box is closed (the Windows crash watcher deletes
//! a session that ended normally as soon as the viewer exits, Linux at the
//! next start); with neither, the box says no log could be written rather
//! than name a file that does not exist (#6694).

use crate::gpu_driver::{Present, Vendor};
use aurora_render::adapter_choice::{Driver, Lack, dozen_card};

/// Why the start failed, as the message box tells it.
pub(super) enum Failure<'a> {
    /// No card could draw the window, Vulkan missing, the window refused:
    /// the error as it reads.
    Other(&'a str),
    /// The card had no video memory left for the viewer.
    MemoryFull,
    /// The card lacks a feature Aurora needs; `driver`: the Vulkan driver
    /// that showed it.
    Lacks { gpu: &'a str, lack: Lack, driver: Driver },
    /// Vulkan lists no card, but Windows has these turned on (one at least);
    /// `error`: the error as it reads.
    Unlisted { cards: &'a [Present], error: &'a str },
}

/// The cards Windows has turned on when Vulkan listed none, for
/// `Failure::of`; none for any other error, or off Windows.
pub(super) fn unlisted_cards(e: &aurora_render::RenderError) -> Vec<Present> {
    if !e.is_no_card_listed() {
        return Vec::new();
    }
    let cards = if std::env::var("AURORA_GPU_START_FAIL").is_ok_and(|mode| mode.trim() == "unlisted") {
        vec![Present {
            vendor: Vendor::Nvidia,
            name: "NVIDIA GeForce RTX 4070 Ti SUPER".into(),
        }]
    } else {
        crate::gpu_driver::present()
    };
    if !cards.is_empty() {
        let names: Vec<String> = cards.iter().map(Present::label).collect();
        log::error!(
            "Windows shows these graphics cards, which Vulkan does not list: {}",
            names.join(", ")
        );
    }
    cards
}

impl<'a> Failure<'a> {
    /// The failure of a renderer that could not be created; `text` holds
    /// the error's words for `Other`, `cards` what `unlisted_cards` gave.
    pub(super) fn of(e: &'a aurora_render::RenderError, text: &'a str, cards: &'a [Present]) -> Self {
        match e {
            _ if !cards.is_empty() => Failure::Unlisted { cards, error: text },
            aurora_render::RenderError::VideoMemoryFull => Failure::MemoryFull,
            aurora_render::RenderError::Lacks { gpu, lack, driver } => Failure::Lacks {
                gpu,
                lack: *lack,
                driver: *driver,
            },
            _ => Failure::Other(text),
        }
    }
}

/// Where this start's lines can be read, as the box names it.
#[derive(Debug, PartialEq)]
pub(super) enum Log {
    /// The viewer's own log, at `logging::log_path`, every write of it gone
    /// through.
    Own(std::path::PathBuf),
    /// The crash session's copy (`crash::session_log`): the viewer's own
    /// log could not be created, or refused a write. Deleted with the session when it ended
    /// normally, which a start that fails does: on Windows as soon as the
    /// viewer exits, so the box says it may go once closed.
    Session(std::path::PathBuf),
    /// Neither file could be written.
    Unwritten,
}

impl Log {
    /// `own`: the viewer's log and `session`: the crash session's copy,
    /// each when it holds this start's lines (`logging::written_log`).
    fn of(own: Option<std::path::PathBuf>, session: Option<std::path::PathBuf>) -> Self {
        match (own, session) {
            (Some(own), _) => Log::Own(own),
            (None, Some(copy)) => Log::Session(copy),
            (None, None) => Log::Unwritten,
        }
    }

    /// This start's: the lines logged so far written and synced first, so
    /// that a file a full disk created but refused the writes or the flush
    /// of is not named; nor is any file when they could not be within
    /// `SYNC_WAIT` (a disk that does not answer), since none can be said to
    /// hold them.
    fn current() -> Self {
        const SYNC_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
        if !crate::logging::sync_files(SYNC_WAIT) {
            return Log::Unwritten;
        }
        Self::of(
            crate::logging::written_log(),
            crate::logging::session_copy().filter(|copy| copy.is_file()),
        )
    }

    /// The box's last paragraph.
    fn text(&self) -> String {
        match self {
            Log::Own(path) => aurora_i18n::tr!("app-graphics-start-log", log = path.display().to_string()),
            Log::Session(path) => aurora_i18n::tr!("app-graphics-start-log-session", log = path.display().to_string()),
            Log::Unwritten => aurora_i18n::tr!("app-graphics-start-no-log").to_string(),
        }
    }
}

/// What the card lacks, in the user's language (the login card's words,
/// `ui::login::software_notice`).
fn lack_text(lack: Lack) -> String {
    match lack {
        Lack::DescriptorIndexing => aurora_i18n::tr!("app-gpu-software-lacks-descriptor-indexing").to_string(),
        Lack::FirstInstance => aurora_i18n::tr!("app-gpu-software-lacks-first-instance").to_string(),
        Lack::StorageBuffers { found, needed } => {
            aurora_i18n::tr!("app-gpu-software-lacks-storage-buffers", found = found, needed = needed).to_string()
        }
    }
}

/// The message box's title and text for that failure; `windows`: the
/// advice for a Windows PC (the card maker's website), else for Linux;
/// `log`: where this start's lines are, the text's last paragraph.
pub(super) fn text(failure: &Failure, windows: bool, log: &Log) -> (String, String) {
    let advice = match failure {
        Failure::MemoryFull => aurora_i18n::tr!("app-graphics-start-memory-full-advice").to_string(),
        Failure::Other(error) => aurora_i18n::tr!("app-graphics-start-failed-advice", e = error.to_string()),
        Failure::Unlisted { cards, error } => {
            let names: Vec<String> = cards.iter().map(Present::label).collect();
            let mut sites: Vec<&str> = Vec::new();
            for site in cards.iter().map(|card| card.vendor.site()) {
                if !sites.contains(&site) {
                    sites.push(site);
                }
            }
            aurora_i18n::tr!(
                "app-graphics-start-unlisted",
                // (how many kinds: Windows gives a card once per output, so
                // two of the same name are told as one)
                count = cards.len(),
                gpu = names.join(", "),
                site = sites.join(", "),
                e = error.to_string()
            )
        }
        Failure::Lacks { gpu, lack, driver } => {
            // Dozen's name for the card is "Microsoft Direct3D12 (<card>)":
            // the card's own name is the one the user knows
            let gpu = dozen_card(gpu).unwrap_or(gpu).to_string();
            let why = lack_text(*lack);
            match driver {
                Driver::DozenOnly => aurora_i18n::tr!("app-graphics-start-lacks-dozen", gpu = gpu, why = why),
                Driver::Dozen => aurora_i18n::tr!("app-graphics-start-lacks-dozen-beside", gpu = gpu, why = why),
                Driver::Own if windows => aurora_i18n::tr!("app-graphics-start-lacks", gpu = gpu, why = why),
                Driver::Own => aurora_i18n::tr!("app-graphics-start-lacks-other", gpu = gpu, why = why),
            }
        }
    };
    let body = format!("{advice}\n\n{}", log.text());
    (aurora_i18n::tr!("app-graphics-start-failed-title").to_string(), body)
}

/// Tell the user the viewer cannot start, and wait for them to close the
/// message. Not in automated captures, which have no one to read it.
pub(super) fn report(failure: &Failure, automated: bool) {
    let (title, body) = text(failure, cfg!(windows), &Log::current());
    if automated {
        return;
    }
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(body)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

/// `AURORA_GPU_START_FAIL`'s cases of a card, those of #4190 (`unlisted`:
/// Vulkan lists none, Windows shows one), #3740 and #6148: `lacks` a card
/// with its own driver, `dozen` one shown only through Dozen, `dozen-beside`
/// one shown through Dozen while Vulkan also lists another GPU driver
/// (`AURORA_VULKAN_DRIVERS=keep`).
pub(super) fn demo_lacks(mode: &str) -> Option<aurora_render::RenderError> {
    if mode == "unlisted" {
        return Some(aurora_render::RenderError::no_card_listed());
    }
    const DOZEN_XE: &str = "Microsoft Direct3D12 (Intel(R) Iris(R) Xe Graphics)";
    let (gpu, driver) = match mode {
        "lacks" => ("Intel(R) HD Graphics 5500", Driver::Own),
        "dozen" => (DOZEN_XE, Driver::DozenOnly),
        "dozen-beside" => (DOZEN_XE, Driver::Dozen),
        _ => return None,
    };
    Some(aurora_render::RenderError::Lacks {
        gpu: gpu.into(),
        lack: Lack::DescriptorIndexing,
        driver,
    })
}

#[cfg(test)]
mod tests {
    use super::{Failure, Log, demo_lacks, text};
    use crate::gpu_driver::{Present, Vendor};
    use aurora_render::adapter_choice::{Driver, Lack};
    use std::path::PathBuf;

    fn log() -> &'static Log {
        static LOG: std::sync::OnceLock<Log> = std::sync::OnceLock::new();
        LOG.get_or_init(|| Log::Own(PathBuf::from("C:/logs/aurora.log")))
    }

    fn rtx() -> &'static [Present] {
        static CARD: std::sync::OnceLock<Vec<Present>> = std::sync::OnceLock::new();
        CARD.get_or_init(|| {
            vec![Present {
                vendor: Vendor::Nvidia,
                name: "NVIDIA GeForce RTX 4070 Ti SUPER".into(),
            }]
        })
    }

    #[test]
    fn a_card_vulkan_does_not_list_is_named_with_its_makers_site() {
        let error = "Vulkan lists no graphics card";
        let of = |cards| text(&Failure::Unlisted { cards, error }, true, log()).1;
        let one = of(rtx());
        assert!(
            one.contains("NVIDIA GeForce RTX 4070 Ti SUPER") && one.contains("nvidia.com"),
            "{one}"
        );
        assert!(!one.contains("amd.com") && !one.contains("intel.com"), "only its maker's: {one}");
        assert!(one.contains(error) && one.contains("aurora.log"), "{one}");
        // a laptop with two: both, each site once
        let mut two = rtx().to_vec();
        two.push(Present {
            vendor: Vendor::Intel,
            name: "Intel(R) UHD Graphics".into(),
        });
        let two = of(&two);
        assert!(
            two.contains("SUPER, Intel(R) UHD Graphics") && two.contains("nvidia.com, intel.com"),
            "{two}"
        );
    }

    /// The words themselves, each language asked for by name: the tests run
    /// in the system's.
    #[test]
    fn the_unlisted_cards_box_speaks_of_one_card_or_of_several() {
        let said = |language: &str, count: usize| {
            let mut args = aurora_i18n::Args::new();
            args.set("count", count);
            args.set("gpu", "A, B");
            args.set("site", "nvidia.com");
            args.set("e", "x");
            aurora_i18n::format_in(language, "app-graphics-start-unlisted", &args)
        };
        for (language, one, several) in [
            ("en", "a graphics card (", "driver of each card"),
            ("fr", "une carte graphique (", "de chaque carte"),
        ] {
            let (single, two) = (said(language, 1), said(language, 2));
            assert!(single.contains(one) && !single.contains(several), "{single}");
            assert!(two.contains(several) && !two.contains(one), "{two}");
        }
    }

    #[test]
    fn only_a_start_without_any_card_looks_for_windows_ones() {
        let none = aurora_render::RenderError::no_card_listed();
        assert!(none.is_no_card_listed());
        assert!(matches!(Failure::of(&none, "x", rtx()), Failure::Unlisted { .. }));
        // Windows shows none either (or another system): the general advice
        assert!(matches!(Failure::of(&none, "x", &[]), Failure::Other("x")));
        let other = aurora_render::RenderError::NoAdapter("no native GPU adapter can present to the window".into());
        assert!(!other.is_no_card_listed() && super::unlisted_cards(&other).is_empty());
        assert!(super::unlisted_cards(&aurora_render::RenderError::VideoMemoryFull).is_empty());
        assert!(demo_lacks("unlisted").is_some_and(|e| e.is_no_card_listed()));
    }

    /// Every kind of box, for the checks that hold for all of them.
    fn every_failure() -> Vec<Failure<'static>> {
        let lacks = |driver| Failure::Lacks {
            gpu: "Intel(R) HD Graphics 5500",
            lack: Lack::DescriptorIndexing,
            driver,
        };
        vec![
            Failure::Other("Vulkan lists no graphics card"),
            Failure::MemoryFull,
            Failure::Unlisted {
                cards: rtx(),
                error: "Vulkan lists no graphics card",
            },
            lacks(Driver::Own),
            lacks(Driver::DozenOnly),
            lacks(Driver::Dozen),
        ]
    }

    #[test]
    fn the_log_named_is_the_one_opened() {
        let own = || PathBuf::from("C:/logs/aurora.log");
        let copy = || PathBuf::from("C:/logs/crashes/sessions/1/session.log");
        assert_eq!(Log::of(Some(own()), Some(copy())), Log::Own(own()));
        assert_eq!(Log::of(Some(own()), None), Log::Own(own()));
        // the viewer's log not created or refusing writes: the crash
        // session's copy (under the same rule), else none
        assert_eq!(Log::of(None, Some(copy())), Log::Session(copy()));
        assert_eq!(Log::of(None, None), Log::Unwritten);
    }

    #[test]
    fn a_box_without_a_log_names_no_file() {
        let own = Log::Own(PathBuf::from("C:/logs/aurora.log"));
        let copy = Log::Session(PathBuf::from("C:/logs/crashes/sessions/1/session.log"));
        let unwritten = aurora_i18n::tr!("app-graphics-start-no-log").to_string();
        for windows in [true, false] {
            for failure in every_failure() {
                let with_own = text(&failure, windows, &own).1;
                assert!(with_own.ends_with("aurora.log"), "{with_own}");
                // the copy, said to be one, in place of the log
                let with_copy = text(&failure, windows, &copy).1;
                assert!(with_copy.ends_with("session.log"), "{with_copy}");
                assert!(!with_copy.contains("aurora.log"), "{with_copy}");
                assert_ne!(
                    with_copy.replace("session.log", ""),
                    with_own.replace("aurora.log", ""),
                    "not worded as the log: {with_copy}"
                );
                // neither: no file named, the box says so
                let without = text(&failure, windows, &Log::Unwritten).1;
                assert!(!without.contains(".log"), "{without}");
                assert!(without.ends_with(&unwritten), "{without}");
                // the advice before it unchanged
                let advice = with_own.rsplit_once("\n\n").expect("a last paragraph").0;
                assert_eq!(without, format!("{advice}\n\n{unwritten}"));
            }
        }
    }

    #[test]
    fn the_dozen_beside_box_names_the_log_only_at_its_end() {
        let failure = Failure::Lacks {
            gpu: "Intel(R) HD Graphics 5500",
            lack: Lack::DescriptorIndexing,
            driver: Driver::Dozen,
        };
        // the log is named in the last paragraph alone, when there is one:
        // its middle paragraph no longer says "the log of this start says why"
        let without = text(&failure, true, &Log::Unwritten).1;
        let with_log = text(&failure, true, log()).1;
        let advice = with_log.rsplit_once("\n\n").expect("a last paragraph").0;
        assert_eq!(without, format!("{advice}\n\n{}", aurora_i18n::tr!("app-graphics-start-no-log")));
        let mut args = aurora_i18n::Args::new();
        args.set("gpu", "Intel(R) HD Graphics 5500");
        args.set("why", "x");
        for (language, log_word) in [("en", " log"), ("fr", "journal"), ("ja", "ログ")] {
            let advice = aurora_i18n::format_in(language, "app-graphics-start-lacks-dozen-beside", &args);
            assert!(!advice.to_lowercase().contains(log_word), "{language}: {advice}");
        }
    }

    #[test]
    fn the_message_names_the_error_and_the_log() {
        let (title, body) = text(&Failure::Other("Vulkan lists no graphics card"), true, log());
        assert!(!title.is_empty());
        assert!(body.contains("Vulkan lists no graphics card"));
        assert!(body.contains("aurora.log"));
        assert!(body.contains("AMD"));
        assert!(body.contains("NVIDIA"));
        // one paragraph per advice, not a single line
        assert!(body.lines().count() >= 5);
    }

    #[test]
    fn a_full_video_memory_says_what_to_close_not_which_driver_to_update() {
        let error = "the graphics card's video memory is full";
        let (_, body) = text(&Failure::MemoryFull, true, log());
        // in every language: checks on the text's own words would only
        // hold for one
        assert_ne!(body, text(&Failure::Other(error), true, log()).1);
        assert!(!body.contains(error), "its own text, not the error's: {body}");
        assert!(body.contains("aurora.log"));
        assert!(!body.contains("NVIDIA"), "no driver advice: {body}");
        // one paragraph per advice, not a single line
        assert!(body.lines().count() >= 5);
    }

    #[test]
    fn a_card_that_lacks_a_feature_is_named_with_what_it_lacks() {
        let lacks = |driver, windows| {
            let failure = Failure::Lacks {
                gpu: "Intel(R) HD Graphics 5500",
                lack: Lack::DescriptorIndexing,
                driver,
            };
            text(&failure, windows, log()).1
        };
        let windows = lacks(Driver::Own, true);
        assert!(windows.contains("Intel(R) HD Graphics 5500"), "{windows}");
        assert!(windows.contains(&aurora_i18n::tr!("app-gpu-software-lacks-descriptor-indexing").to_string()));
        assert!(windows.contains("intel.com"), "the maker's driver: {windows}");
        assert!(windows.contains("aurora.log"));
        // not the generic advice, nor the raw English error
        assert_ne!(windows, text(&Failure::Other("x"), true, log()).1);
        assert!(!windows.contains("device request failed"), "{windows}");
        // off Windows: no website to download from, the system's driver
        let linux = lacks(Driver::Own, false);
        assert_ne!(linux, windows);
        assert!(linux.contains("Intel(R) HD Graphics 5500") && linux.contains("Mesa"), "{linux}");
        assert!(!linux.contains("intel.com"));
        // through Dozen: its own words, on every system
        let dozen = lacks(Driver::DozenOnly, true);
        assert_ne!(dozen, windows);
        assert_eq!(dozen, lacks(Driver::DozenOnly, false));
        assert!(dozen.contains("Dozen") && dozen.contains("intel.com"), "{dozen}");
        // through Dozen beside another driver (AURORA_VULKAN_DRIVERS=keep):
        // not the words of a PC without the maker's driver
        let beside = lacks(Driver::Dozen, true);
        assert_ne!(beside, dozen);
        assert_ne!(beside, windows);
        assert_eq!(beside, lacks(Driver::Dozen, false));
        assert!(beside.contains("Intel(R) HD Graphics 5500") && beside.contains("Dozen"), "{beside}");
        assert!(beside.contains("intel.com") && beside.contains("aurora.log"), "{beside}");
    }

    #[test]
    fn dozens_name_gives_way_to_the_cards() {
        let failure = Failure::Lacks {
            gpu: "Microsoft Direct3D12 (Intel(R) Iris(R) Xe Graphics)",
            lack: Lack::StorageBuffers { found: 4, needed: 6 },
            driver: Driver::DozenOnly,
        };
        let (_, body) = text(&failure, true, log());
        assert!(body.contains("Intel(R) Iris(R) Xe Graphics"), "{body}");
        assert!(!body.contains("Microsoft Direct3D12"), "{body}");
        assert!(body.contains('4') && body.contains('6'));
    }

    #[test]
    fn the_failure_of_each_error() {
        let lacks = demo_lacks("dozen").expect("a demo case");
        let words = lacks.to_string();
        assert!(matches!(
            Failure::of(&lacks, &words, &[]),
            Failure::Lacks {
                driver: Driver::DozenOnly,
                ..
            }
        ));
        // its words still hold Aurora's reason, for the log and the login card
        assert_eq!(Lack::find(&words), Some(Lack::DescriptorIndexing));
        assert!(matches!(
            demo_lacks("lacks"),
            Some(aurora_render::RenderError::Lacks { driver: Driver::Own, .. })
        ));
        assert!(matches!(
            demo_lacks("dozen-beside"),
            Some(aurora_render::RenderError::Lacks { driver: Driver::Dozen, .. })
        ));
        assert!(demo_lacks("1").is_none() && demo_lacks("lost").is_none());
        let full = aurora_render::RenderError::VideoMemoryFull;
        assert!(matches!(Failure::of(&full, "", &[]), Failure::MemoryFull));
        let other = aurora_render::RenderError::NoAdapter("x".into());
        assert!(matches!(Failure::of(&other, "x", &[]), Failure::Other("x")));
    }
}
