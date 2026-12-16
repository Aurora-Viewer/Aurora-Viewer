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
//! Direct3D 12, `aurora_render::vulkan_drivers`), the box says the PC has
//! no Vulkan driver of the card's maker: the generic advice (two cards, an
//! AMD and NVIDIA laptop) did not fit, and only the raw error said why.

use aurora_render::adapter_choice::{Lack, dozen_card};

/// Why the start failed, as the message box tells it.
pub(super) enum Failure<'a> {
    /// No card could draw the window, Vulkan missing, the window refused:
    /// the error as it reads.
    Other(&'a str),
    /// The card had no video memory left for the viewer.
    MemoryFull,
    /// The card lacks a feature Aurora needs; `dozen`: shown only through
    /// Dozen.
    Lacks { gpu: &'a str, lack: Lack, dozen: bool },
}

impl<'a> Failure<'a> {
    /// The failure of a renderer that could not be created; `text` holds
    /// the error's words for `Other`.
    pub(super) fn of(e: &'a aurora_render::RenderError, text: &'a str) -> Self {
        match e {
            aurora_render::RenderError::VideoMemoryFull => Failure::MemoryFull,
            aurora_render::RenderError::Lacks { gpu, lack, dozen } => Failure::Lacks {
                gpu,
                lack: *lack,
                dozen: *dozen,
            },
            _ => Failure::Other(text),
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
/// advice for a Windows PC (the card maker's website), else for Linux.
pub(super) fn text(failure: &Failure, windows: bool, log: &std::path::Path) -> (String, String) {
    let log = log.display().to_string();
    let body = match failure {
        Failure::MemoryFull => aurora_i18n::tr!("app-graphics-start-memory-full", log = log),
        Failure::Other(error) => aurora_i18n::tr!("app-graphics-start-failed", e = error.to_string(), log = log),
        Failure::Lacks { gpu, lack, dozen } => {
            // Dozen's name for the card is "Microsoft Direct3D12 (<card>)":
            // the card's own name is the one the user knows
            let gpu = dozen_card(gpu).unwrap_or(gpu).to_string();
            let why = lack_text(*lack);
            if *dozen {
                aurora_i18n::tr!("app-graphics-start-lacks-dozen", gpu = gpu, why = why, log = log)
            } else if windows {
                aurora_i18n::tr!("app-graphics-start-lacks", gpu = gpu, why = why, log = log)
            } else {
                aurora_i18n::tr!("app-graphics-start-lacks-other", gpu = gpu, why = why, log = log)
            }
        }
    };
    (aurora_i18n::tr!("app-graphics-start-failed-title").to_string(), body.to_string())
}

/// Tell the user the viewer cannot start, and wait for them to close the
/// message. Not in automated captures, which have no one to read it.
pub(super) fn report(failure: &Failure, automated: bool) {
    let (title, body) = text(failure, cfg!(windows), &crate::logging::log_path());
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

/// `AURORA_GPU_START_FAIL`'s cases of a card that lacks a feature, with the
/// cards of #3740 and #6148: `lacks` a card with its own driver, `dozen`
/// one shown only through Dozen.
pub(super) fn demo_lacks(mode: &str) -> Option<aurora_render::RenderError> {
    let (gpu, dozen) = match mode {
        "lacks" => ("Intel(R) HD Graphics 5500", false),
        "dozen" => ("Microsoft Direct3D12 (Intel(R) Iris(R) Xe Graphics)", true),
        _ => return None,
    };
    Some(aurora_render::RenderError::Lacks {
        gpu: gpu.into(),
        lack: Lack::DescriptorIndexing,
        dozen,
    })
}

#[cfg(test)]
mod tests {
    use super::{Failure, demo_lacks, text};
    use aurora_render::adapter_choice::Lack;

    fn log() -> &'static std::path::Path {
        std::path::Path::new("C:/logs/aurora.log")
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
        let lacks = |dozen, windows| {
            let failure = Failure::Lacks {
                gpu: "Intel(R) HD Graphics 5500",
                lack: Lack::DescriptorIndexing,
                dozen,
            };
            text(&failure, windows, log()).1
        };
        let windows = lacks(false, true);
        assert!(windows.contains("Intel(R) HD Graphics 5500"), "{windows}");
        assert!(windows.contains(&aurora_i18n::tr!("app-gpu-software-lacks-descriptor-indexing").to_string()));
        assert!(windows.contains("intel.com"), "the maker's driver: {windows}");
        assert!(windows.contains("aurora.log"));
        // not the generic advice, nor the raw English error
        assert_ne!(windows, text(&Failure::Other("x"), true, log()).1);
        assert!(!windows.contains("device request failed"), "{windows}");
        // off Windows: no website to download from, the system's driver
        let linux = lacks(false, false);
        assert_ne!(linux, windows);
        assert!(linux.contains("Intel(R) HD Graphics 5500") && linux.contains("Mesa"), "{linux}");
        assert!(!linux.contains("intel.com"));
        // through Dozen: its own words, on every system
        let dozen = lacks(true, true);
        assert_ne!(dozen, windows);
        assert_eq!(dozen, lacks(true, false));
        assert!(dozen.contains("Dozen") && dozen.contains("intel.com"), "{dozen}");
    }

    #[test]
    fn dozens_name_gives_way_to_the_cards() {
        let failure = Failure::Lacks {
            gpu: "Microsoft Direct3D12 (Intel(R) Iris(R) Xe Graphics)",
            lack: Lack::StorageBuffers { found: 4, needed: 6 },
            dozen: true,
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
        assert!(matches!(Failure::of(&lacks, &words), Failure::Lacks { dozen: true, .. }));
        // its words still hold Aurora's reason, for the log and the login card
        assert_eq!(Lack::find(&words), Some(Lack::DescriptorIndexing));
        assert!(matches!(
            demo_lacks("lacks"),
            Some(aurora_render::RenderError::Lacks { dozen: false, .. })
        ));
        assert!(demo_lacks("1").is_none() && demo_lacks("lost").is_none());
        let full = aurora_render::RenderError::VideoMemoryFull;
        assert!(matches!(Failure::of(&full, ""), Failure::MemoryFull));
        let other = aurora_render::RenderError::NoAdapter("x".into());
        assert!(matches!(Failure::of(&other, "x"), Failure::Other("x")));
    }
}
