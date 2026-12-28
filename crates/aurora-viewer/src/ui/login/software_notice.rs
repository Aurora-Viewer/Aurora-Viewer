//! The login screen's card when no graphics card draws the viewer: a
//! software renderer (Mesa's llvmpipe) opened in its place, and the
//! processor draws every image (#3740). It names the card that could not be
//! opened, or the one asked for that is gone, and why
//! (`aurora_render::adapter_choice::software`). Dismissed for this session
//! only: the next start draws the same way until the cause is fixed. Same
//! caution card as `driver_notice.rs`; Preferences › Graphics › Graphics
//! card says the same words (`text`).
use crate::theme::Palette;
use crate::ui::{
    icons::Icons,
    widgets::{self, ActionKind},
};
use aurora_render::adapter_choice::{Lack, Software};
use egui::{RichText, Sense, Vec2};

/// The longest reason shown: Vulkan's errors can run to several lines.
const REASON_CHARS: usize = 240;

/// What the card and Preferences › Graphics › Graphics card say.
pub(crate) fn text(s: &Software) -> String {
    match s {
        Software::Chosen => aurora_i18n::tr!("app-gpu-software-chosen").to_string(),
        Software::Failed { gpu, .. } => aurora_i18n::tr!("app-gpu-software-failed", gpu = gpu.clone()).to_string(),
        Software::CannotPresent(gpu) => aurora_i18n::tr!("app-gpu-software-cannot-present", gpu = gpu.clone()).to_string(),
        Software::NoGpu { asked: Some(gpu) } => aurora_i18n::tr!("app-gpu-software-asked-gone", gpu = gpu.clone()).to_string(),
        Software::NoGpu { asked: None } => aurora_i18n::tr!("app-gpu-software-no-gpu").to_string(),
    }
}

/// The error the card gave when it could not be opened: Aurora's own
/// reasons in the user's language, a driver's as it wrote it (in English),
/// on one line and cut short.
pub(crate) fn reason(s: &Software) -> Option<String> {
    let Software::Failed { why, .. } = s else {
        return None;
    };
    if let Some(lack) = Lack::find(why) {
        let why = match lack {
            Lack::DescriptorIndexing => aurora_i18n::tr!("app-gpu-software-lacks-descriptor-indexing").to_string(),
            Lack::FirstInstance => aurora_i18n::tr!("app-gpu-software-lacks-first-instance").to_string(),
            Lack::StorageBuffers { found, needed } => {
                aurora_i18n::tr!("app-gpu-software-lacks-storage-buffers", found = found, needed = needed).to_string()
            }
        };
        return Some(aurora_i18n::tr!("app-gpu-software-reason", why = why).to_string());
    }
    let line = why.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = line.chars().take(REASON_CHARS).collect();
    if short.len() < line.len() {
        short.push('…');
    }
    Some(aurora_i18n::tr!("app-gpu-software-reason", why = short).to_string())
}

/// Whether the login screen shows the card: not when the software renderer
/// is the one asked for (Preferences says it, under the choice).
pub(crate) fn shown(s: &Software) -> bool {
    *s != Software::Chosen
}

/// The login card once the renderer reopened (a reset, `gpu_recovery.rs`):
/// a software renderer that took over shows its card, a graphics card that
/// came back takes it away, and an unchanged state keeps the card as it was,
/// "Got it" included.
pub(crate) fn after_reset(before: &Option<Software>, now: &Option<Software>, card: Option<Software>) -> Option<Software> {
    if before == now { card } else { now.clone().filter(shown) }
}

/// `AURORA_DEMO_SOFTWARE_GPU`'s cases, with #3740's and #5899's cards.
pub(crate) fn demo(case: &str) -> Option<Software> {
    Some(match case.trim() {
        "failed" => Software::Failed {
            gpu: "Intel(R) HD Graphics 5500 (BDW GT2)".into(),
            why: "device request failed: the GPU driver lacks descriptor indexing (texture binding arrays)".into(),
        },
        "cannot-present" => Software::CannotPresent("NVIDIA GeForce RTX 3060".into()),
        "gone" => Software::NoGpu {
            asked: Some("NVIDIA GeForce GTX 1660".into()),
        },
        "none" => Software::NoGpu { asked: None },
        "chosen" => Software::Chosen,
        _ => return None,
    })
}

/// Draws the card; true when the user dismissed it.
pub fn card(ui: &mut egui::Ui, p: &Palette, icons: &Icons, s: &Software, width: f32) -> bool {
    let mut dismissed = false;
    super::card_caution(ui, p, 16, |ui| {
        ui.set_width(width - 32.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            if let Some(icon) = icons.get("alert-triangle-filled") {
                egui::Image::new(icon).tint(p.amber).paint_at(ui, r);
            }
            ui.add(
                egui::Label::new(
                    RichText::new(aurora_i18n::tr!("app-gpu-software-title"))
                        .size(15.0)
                        .strong()
                        .color(p.ink),
                )
                .wrap(),
            );
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(text(s)).size(12.5).color(p.ink)).wrap());
        if let Some(why) = reason(s) {
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(why).size(12.5).color(p.muted)).wrap());
        }
        ui.add_space(10.0);
        let size = Vec2::new(0.0, 30.0);
        if widgets::action_button(ui, p, "check", aurora_i18n::tr!("app-gpu-software-dismiss"), ActionKind::Flat, size).clicked() {
            dismissed = true;
        }
    });
    dismissed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_case_names_the_card_and_only_a_failure_gives_a_reason() {
        let failed = Software::Failed {
            gpu: "Intel(R) HD Graphics 5500 (BDW GT2)".into(),
            why: "device request failed:\n  missing   descriptor indexing".into(),
        };
        assert!(text(&failed).contains("HD Graphics 5500"));
        assert_eq!(
            reason(&failed).as_deref(),
            Some(
                aurora_i18n::tr!(
                    "app-gpu-software-reason",
                    why = "device request failed: missing descriptor indexing"
                )
                .as_ref()
            )
        );
        let gone = Software::NoGpu {
            asked: Some("NVIDIA GeForce GTX 1660".into()),
        };
        assert!(text(&gone).contains("GTX 1660"));
        assert!(text(&Software::CannotPresent("NVIDIA GeForce RTX 3060".into())).contains("RTX 3060"));
        for s in [gone, Software::NoGpu { asked: None }, Software::Chosen] {
            assert!(!text(&s).is_empty());
            assert_eq!(reason(&s), None);
        }
        assert!(shown(&failed) && !shown(&Software::Chosen));
    }

    #[test]
    fn a_reset_shows_takes_away_or_keeps_the_card() {
        let none = Software::NoGpu { asked: None };
        // a graphics card lost, the software renderer took over: the card shows
        assert_eq!(after_reset(&None, &Some(none.clone()), None), Some(none.clone()));
        // the graphics card came back: the card goes
        assert_eq!(after_reset(&Some(none.clone()), &None, Some(none.clone())), None);
        // nothing changed: dismissed stays dismissed, shown stays shown
        assert_eq!(after_reset(&Some(none.clone()), &Some(none.clone()), None), None);
        assert_eq!(
            after_reset(&Some(none.clone()), &Some(none.clone()), Some(none.clone())),
            Some(none)
        );
        // the software renderer asked for: no card, as at start
        assert_eq!(after_reset(&None, &Some(Software::Chosen), None), None);
    }

    #[test]
    fn a_long_reason_is_cut_short() {
        let s = Software::Failed {
            gpu: "GPU".into(),
            why: "x".repeat(1000),
        };
        let why = reason(&s).expect("a reason");
        assert!(why.chars().count() < REASON_CHARS + 40, "{why}");
        assert!(why.contains('…'));
    }
}
