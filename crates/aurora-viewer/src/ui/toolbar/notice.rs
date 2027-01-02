//! The one-time notice of the modular interface (human request,
//! 2026-11-28). A profile whose bars come from before the interfaces
//! (`presets`, `selection`) is told once that they exist and is offered the
//! Aurora interface: without it, bars arranged earlier never show the
//! Interfaces block. Nothing changes before the answer, and the bars the
//! Aurora interface replaces are kept for the editor's "Previous
//! interface". Aurora's own: the Legacy Viewer has no interfaces to announce.

use super::{presets::Preset, profile, selection::Selection};
use crate::{
    settings::Settings,
    theme::Palette,
    ui::{skin::Layout, widgets},
};

/// The interface the notice offers.
pub(crate) const OFFERED: Preset = Preset::Light;
/// "Previous interface": the way back, a linear glyph.
pub(crate) const PREVIOUS_ICON: &str = "arrow-back-up";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Try,
    Keep,
}

/// The notice during a session, and the editor's "Previous interface".
#[derive(Default)]
pub(crate) struct State {
    /// Whether it is due was settled, once the bars were migrated.
    pub checked: bool,
    pub open: bool,
    /// Bars are kept: the editor shows "Previous interface".
    pub previous: bool,
    /// "Previous interface" was pressed.
    pub restore: bool,
}

/// AURORA_DEMO_TOOLBAR=notice: the notice over the demo, whatever the
/// settings say; its answer is applied and saved like a real one.
/// `notice-previous`: the editor open at frame 300 with "Previous
/// interface" shown, which puts back the kept bars when there are some.
pub(crate) fn demo() -> Option<Demo> {
    match std::env::var("AURORA_DEMO_TOOLBAR").ok()?.as_str() {
        "notice" => Some(Demo::Notice),
        "notice-previous" => Some(Demo::Previous),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Demo {
    Notice,
    Previous,
}

/// Whether the notice has something to announce: bars from before the
/// interfaces, no interface chosen since, and not one of the built-in ones
/// already. A new profile is settled at its first login
/// (`Settings::migrate_toolbar`).
pub(crate) fn due(settings: &Settings, layout: &Layout) -> bool {
    if settings.interface_notice_seen || settings.toolbar_selection.is_some() {
        return false;
    }
    let Some(toolbar) = settings.toolbar.as_ref() else {
        return false;
    };
    let current = profile::snapshot(toolbar, layout, !settings.classic_bars);
    !Preset::ALL
        .into_iter()
        .any(|preset| current.same_interface(&Selection::builtin(preset, layout).baseline))
}

/// The answer, applied: `Try` keeps the bars as they are saved, then
/// chooses the Aurora interface as its button of the Interfaces block does
/// (`Preset::apply`, the look included). The kept bars are those of a
/// personal interface, bars and their base: the look's other choices are
/// not put back by "Previous interface".
pub(crate) fn answer(settings: &mut Settings, layout: &Layout, answer: Answer) {
    settings.interface_notice_seen = true;
    if answer == Answer::Keep {
        return;
    }
    settings.toolbar_previous = settings.toolbar.clone().map(|toolbar| profile::Profile {
        base: profile::Base::from_islands(!settings.classic_bars),
        toolbar,
    });
    OFFERED.apply(settings, layout);
}

/// "Previous interface": the kept bars come back as a personal interface
/// does (`profile::apply`), once. They are no built-in interface's: the
/// editor names them again.
pub(crate) fn restore(settings: &mut Settings) -> bool {
    let Some(previous) = settings.toolbar_previous.take() else {
        return false;
    };
    profile::apply(previous, settings);
    settings.toolbar_selection = None;
    true
}

/// The notice. Escape and a click outside keep the interface, like "Keep
/// mine": nothing is replaced without a press on the offer.
pub(crate) fn show(ctx: &egui::Context, p: &Palette) -> Option<Answer> {
    let mut answer = None;
    let interface = OFFERED.label();
    let customize = aurora_i18n::tr!("toolbar-interface-edit");
    let modal = widgets::Modal::new(egui::Id::unique("interface_notice")).unasked().show(ctx, |ui| {
        ui.set_width(460.0);
        ui.label(
            egui::RichText::new(aurora_i18n::tr!("interface-notice-title"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(aurora_i18n::tr!("interface-notice-intro"))
                .size(12.5)
                .color(p.ink),
        );
        ui.add_space(6.0);
        let offer = aurora_i18n::tr!(
            "interface-notice-offer",
            interface = interface,
            previous = aurora_i18n::tr!("toolbar-previous-interface"),
            customize = customize
        );
        crate::ui::widgets::dialog_text(ui, egui::RichText::new(offer).size(12.5).color(p.muted));
        ui.add_space(4.0);
        let later = aurora_i18n::tr!("interface-notice-later", customize = customize);
        crate::ui::widgets::dialog_text(ui, egui::RichText::new(later).size(12.5).color(p.muted));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let size = egui::Vec2::new(0.0, 28.0);
            let offer = aurora_i18n::tr!("interface-notice-try", interface = interface);
            if widgets::action_button(ui, p, OFFERED.icon(), &offer, widgets::ActionKind::Primary, size).clicked() {
                answer = Some(Answer::Try);
            }
            let keep = aurora_i18n::tr!("interface-notice-keep");
            if widgets::action_button(ui, p, "x", keep, widgets::ActionKind::Flat, size).clicked() {
                answer = Some(Answer::Keep);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(Answer::Keep);
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{skin::ToolButton, toolbar::ToolbarSettings};

    /// Bars arranged before the interfaces: one button on the left bar, the
    /// address bar hidden.
    fn earlier() -> Settings {
        Settings {
            toolbar: Some(ToolbarSettings {
                left: vec![ToolButton {
                    command: "inventory".into(),
                    icon: "briefcase-filled".into(),
                    tooltip: String::new(),
                }],
                address_visible: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    /// The lock belongs to no interface: built-in bars stay built-in ones
    /// once locked (#7487).
    #[test]
    fn locked_built_in_bars_are_not_from_before_the_interfaces() {
        let layout = Layout::default();
        for locked in [false, true] {
            let mut toolbar = Preset::OldSchool.layout(&layout);
            toolbar.locked = locked;
            let settings = Settings {
                toolbar: Some(toolbar),
                ..Default::default()
            };
            assert!(!due(&settings, &layout), "locked={locked}");
        }
    }

    #[test]
    fn the_notice_is_due_once_to_bars_from_before_the_interfaces() {
        let layout = Layout::default();
        assert!(due(&earlier(), &layout), "arranged bars");
        let untouched = Settings {
            toolbar: Some(ToolbarSettings::default()),
            ..Default::default()
        };
        assert!(due(&untouched, &layout), "the default bars of an earlier version");
        assert!(!due(&Settings::default(), &layout), "no bars yet: before the first login");
        let mut seen = earlier();
        seen.interface_notice_seen = true;
        assert!(!due(&seen, &layout));
        for preset in Preset::ALL {
            let mut chosen = earlier();
            assert!(preset.apply(&mut chosen, &layout));
            assert!(!due(&chosen, &layout), "{preset:?} was chosen");
            // the same bars with no selection saved: still a built-in interface
            chosen.toolbar_selection = None;
            assert!(!due(&chosen, &layout), "{preset:?} is in place");
        }
    }

    #[test]
    fn a_new_profile_has_nothing_to_announce_and_an_earlier_one_keeps_its_notice() {
        let layout = Layout::default();
        let account = uuid::Uuid::from_u128(7);
        let mut new = Settings::default();
        assert!(new.migrate_toolbar(account));
        assert!(new.interface_notice_seen);
        assert!(!due(&new, &layout));
        // "Reset everything" starts over on the modular interface too
        new.reset_keeping_account();
        assert!(new.toolbar.is_none() && !new.interface_notice_seen);
        new.migrate_toolbar(account);
        assert!(!due(&new, &layout));

        // settings saved before this notice have neither field
        let mut text = serde_json::to_value(earlier()).expect("settings");
        let fields = text.as_object_mut().expect("an object");
        assert!(fields.remove("interface_notice_seen").is_some());
        assert!(!fields.contains_key("toolbar_previous"), "not written while empty");
        let mut loaded: Settings = serde_json::from_value(text).expect("earlier settings load");
        loaded.migrate_toolbar(account);
        assert!(!loaded.interface_notice_seen);
        assert!(due(&loaded, &layout));

        // the per-account bars of the first versions are bars from before too
        let mut per_account = Settings::default();
        per_account.legacy_toolbars.insert(account, ToolbarSettings::default());
        assert!(per_account.migrate_toolbar(account));
        assert!(due(&per_account, &layout));
    }

    #[test]
    fn keeping_the_interface_changes_nothing_and_trying_aurora_keeps_the_way_back() {
        let layout = Layout::default();
        let mut kept = earlier();
        answer(&mut kept, &layout, Answer::Keep);
        assert!(kept.interface_notice_seen && !due(&kept, &layout));
        assert_eq!(kept.toolbar, earlier().toolbar);
        assert!(kept.toolbar_selection.is_none() && kept.toolbar_previous.is_none());
        assert!(!restore(&mut kept), "nothing was replaced");

        for legacy_bars in [false, true] {
            let mut settings = earlier();
            settings.classic_bars = legacy_bars;
            settings.toolbar.as_mut().expect("bars").locked = true;
            let before = settings.toolbar.clone();
            answer(&mut settings, &layout, Answer::Try);
            assert!(settings.interface_notice_seen);
            assert_eq!(
                settings.toolbar_selection.as_ref().map(|selection| selection.source.clone()),
                Some(crate::ui::toolbar::selection::Source::Builtin(OFFERED)),
            );
            assert!(!settings.classic_bars, "the Aurora interface, as its button applies it");
            let mut expected = OFFERED.layout(&layout);
            expected.keep_interface_choices(before.as_ref());
            assert_eq!(settings.toolbar, Some(expected));
            // the way back survives a restart
            let mut restarted: Settings = serde_json::from_str(&serde_json::to_string(&settings).expect("save")).expect("load");
            assert!(restarted.toolbar_previous.is_some());
            assert!(restore(&mut restarted));
            assert_eq!(restarted.toolbar, before, "the bars as they were, the lock included");
            assert_eq!(restarted.classic_bars, legacy_bars, "and their base");
            assert!(restarted.toolbar_selection.is_none() && restarted.toolbar_previous.is_none());
            assert!(!restore(&mut restarted), "once");
            assert!(!due(&restarted, &layout), "the notice stays answered");
        }
    }

    #[test]
    fn the_notice_waits_for_an_answer_and_its_icons_are_embedded() {
        assert!(crate::ui::icons::embedded(PREVIOUS_ICON));
        assert!(crate::ui::icons::embedded(OFFERED.icon()));
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut answered = Some(Answer::Try);
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0))),
                ..Default::default()
            },
            |ui| answered = show(ui.ctx(), &p),
        )
        .textures_delta
        .clear();
        assert_eq!(answered, None, "drawn, and nothing chosen for the user");
    }
}
