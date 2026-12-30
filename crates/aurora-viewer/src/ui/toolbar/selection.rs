//! Preset identity is independent of its edited layout and survives restarts.
//! Only a save changes a saved interface's clean snapshot.
use super::{ToolbarSettings, presets::Preset, profile};
use crate::ui::skin::{Layout, ToolButton};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Source {
    Custom,
    Builtin(Preset),
    /// A saved interface of the PC's list (`saved::Library`), by its id.
    /// `owner` is nil, or the account whose `#Aurora/Aurora Interfaces`
    /// notecard `item` was when the interfaces were still read from the
    /// inventory: until that account's notecards are read into the list
    /// (`notecards::migration`), the interface is only not in it yet.
    Personal {
        item: Uuid,
        name: String,
        #[serde(default)]
        owner: Uuid,
    },
}

impl Source {
    pub fn label(&self) -> &str {
        match self {
            Self::Custom => aurora_i18n::tr!("toolbar-preset-custom"),
            Self::Builtin(preset) => preset.label(),
            Self::Personal { name, .. } => name,
        }
    }

    /// The saved interface it names, whichever account is logged in: the
    /// list is the PC's (human request, 2026-12-03).
    pub fn personal(&self) -> Option<Uuid> {
        match self {
            Self::Personal { item, .. } => Some(*item),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Selection {
    pub source: Source,
    /// Its `command_search_button_migrated` is off for a saved interface
    /// whose bars got the Command Search button from the one-time discovery,
    /// and only then (`migrate_command_search_button`).
    pub baseline: profile::Profile,
    /// The revision of the saved interface (`saved::Entry::revision`) the
    /// bars were last loaded from or saved to: another one in the list means
    /// another account saved over it since (`saved::reconcile`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub revision: u32,
}

fn is_zero(revision: &u32) -> bool {
    *revision == 0
}

/// A saved selection that no longer reads, such as one of the Aurora Builder
/// interface, removed on 2026-11-26, is no selection: the settings still
/// load, and the editor infers the interface again.
pub(crate) fn or_none<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Selection>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(d)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

impl Selection {
    pub fn removed(&mut self, item: Uuid) -> bool {
        if self.source.personal() != Some(item) {
            return false;
        }
        self.source = Source::Custom;
        true
    }

    pub fn builtin(preset: Preset, layout: &Layout) -> Self {
        Self {
            source: Source::Builtin(preset),
            baseline: profile::snapshot(&preset.layout(layout), layout, preset != Preset::Legacy),
            revision: 0,
        }
    }

    /// The clean state follows the one-time discovery of Command Search
    /// (`ToolbarSettings::migrate_command_search_button`): a built-in
    /// interface has the button now, so its bars do not read as edited. A
    /// saved interface stays as it was saved: the button its bars got shows
    /// as unsaved, and Save keeps it. It only notes whether they got it from
    /// the discovery: `bars` are the bars in place, before it runs on them.
    pub fn migrate_command_search_button(&mut self, bars: &ToolbarSettings) -> bool {
        let clean = &mut self.baseline.toolbar;
        if matches!(self.source, Source::Builtin(_)) {
            return clean.migrate_command_search_button();
        }
        if bars.command_search_button_migrated {
            return false;
        }
        let not_added = !bars.command_search_button_due();
        std::mem::replace(&mut clean.command_search_button_migrated, not_added) != not_added
    }

    /// Whether `current` (`profile::snapshot`) is the interface as it was
    /// saved, whatever the user's own choices (`Profile::same_interface`).
    fn as_saved(&self, current: &profile::Profile) -> bool {
        if self.baseline.toolbar.command_search_button_migrated {
            return current.same_interface(&self.baseline);
        }
        let mut clean = self.baseline.clone();
        clean.toolbar.command_search_button_migrated = true;
        current.same_interface(&clean)
    }

    /// Whether the user left `current` (`profile::snapshot`) as the interface
    /// was: the button that discovery added is no change of theirs, one they
    /// added themselves is. Nor is an icon still to be renewed
    /// (`ToolbarSettings::migrate_build_icons`): the login asks before the
    /// frame that renews it.
    pub fn untouched(&self, current: &profile::Profile) -> bool {
        let (mut clean, mut current) = (self.clone(), current.clone());
        clean.baseline.toolbar.migrate_build_icons();
        current.toolbar.migrate_build_icons();
        clean.as_saved(&current) || clean.baseline.toolbar.migrate_command_search_button() && current.same_interface(&clean.baseline)
    }
}

#[derive(Default)]
pub(super) struct View {
    input: Option<ToolbarSettings>,
    skin_buttons: Vec<ToolButton>,
    snapshot: Option<profile::Profile>,
    inferred: Option<Preset>,
    /// The last answer of `dirty` for this snapshot, and the baseline it
    /// was given for: the editor asks at every frame.
    checked: Option<(profile::Profile, bool)>,
}

impl View {
    pub fn refresh(&mut self, toolbar: &ToolbarSettings, layout: &Layout, islands: bool) {
        if self.input.as_ref() == Some(toolbar)
            && self.skin_buttons == toolbar.buttons(layout)
            && self
                .snapshot
                .as_ref()
                .is_some_and(|profile| profile.base == profile::Base::from_islands(islands))
        {
            return;
        }
        let current = profile::snapshot(toolbar, layout, islands);
        self.inferred = Preset::ALL
            .into_iter()
            .find(|preset| current.same_interface(&Selection::builtin(*preset, layout).baseline));
        self.input = Some(toolbar.clone());
        self.skin_buttons = toolbar.buttons(layout).to_vec();
        self.snapshot = Some(current);
        self.checked = None;
    }

    pub fn source(&self, selected: Option<&Selection>) -> Option<Source> {
        selected.map(|s| s.source.clone()).or_else(|| self.inferred.map(Source::Builtin))
    }

    pub fn dirty(&mut self, selected: Option<&Selection>) -> bool {
        let Some(selection) = selected else {
            return self.inferred.is_none();
        };
        if selection.source == Source::Custom {
            return true;
        }
        if let Some((baseline, dirty)) = &self.checked
            && *baseline == selection.baseline
        {
            return *dirty;
        }
        let dirty = !self.snapshot.as_ref().is_some_and(|current| selection.as_saved(current));
        self.checked = Some((selection.baseline.clone(), dirty));
        dirty
    }
}

#[cfg(test)]
mod tests {
    use super::super::drawers;
    use super::*;

    #[test]
    fn toolbar_selection_keeps_identity_and_detects_edits_reverts_and_base_changes() {
        let layout = Layout::default();
        for preset in Preset::ALL {
            let mut settings = crate::settings::Settings::default();
            assert!(preset.apply(&mut settings, &layout));
            let selection = settings.toolbar_selection.as_ref().expect("selection").clone();
            let mut view = View::default();
            let original = settings.toolbar.clone().expect("layout");
            view.refresh(&original, &layout, !settings.classic_bars);
            assert!(!view.dirty(Some(&selection)));
            assert_eq!(view.source(Some(&selection)), Some(Source::Builtin(preset)));
            let toolbar = settings.toolbar.as_mut().expect("layout");
            toolbar.address_visible = Some(!toolbar.address_visible.unwrap_or(true));
            view.refresh(toolbar, &layout, !settings.classic_bars);
            assert!(view.dirty(Some(&selection)));
            assert_eq!(view.source(Some(&selection)), Some(Source::Builtin(preset)));
            let restored: crate::settings::Settings =
                serde_json::from_str(&serde_json::to_string(&settings).expect("settings")).expect("restart");
            assert_eq!(restored.toolbar_selection.as_ref(), Some(&selection));
            view.refresh(&original, &layout, !settings.classic_bars);
            assert!(!view.dirty(Some(&selection)), "reverting clears unsaved state");
            view.refresh(&original, &layout, settings.classic_bars);
            assert!(view.dirty(Some(&selection)), "the Aurora/Legacy base belongs to the snapshot");
        }
    }

    /// The user's own choices, which no interface holds: each alone, then
    /// all together.
    fn own_choices() -> Vec<(&'static str, fn(&mut ToolbarSettings))> {
        fn lock(toolbar: &mut ToolbarSettings) {
            toolbar.locked = !toolbar.locked;
        }
        fn eye(toolbar: &mut ToolbarSettings) {
            toolbar.hidden_interfaces.insert(Preset::Legacy.key().into());
        }
        fn shortcut(toolbar: &mut ToolbarSettings) {
            toolbar
                .shortcuts
                .insert(format!("{}{}", drawers::INTERFACE_PREFIX, Preset::Legacy.key()), key("F9"));
        }
        vec![
            ("none", |_| {}),
            ("lock", lock),
            ("eye", eye),
            ("shortcut", shortcut),
            ("all", |toolbar| {
                lock(toolbar);
                eye(toolbar);
                shortcut(toolbar);
            }),
        ]
    }

    fn key(name: &str) -> crate::keybinds::Binding {
        crate::keybinds::Binding {
            input: crate::keybinds::Input::Key(name.into()),
            ctrl: true,
            shift: true,
            alt: false,
        }
    }

    #[test]
    fn the_users_own_choices_are_no_unsaved_change() {
        let layout = Layout::default();
        let original = Preset::OldSchool.layout(&layout);
        // saved with each of the choices, then left with each of them
        for (saved_with, before) in own_choices() {
            let mut toolbar = original.clone();
            before(&mut toolbar);
            let mut state = super::super::ToolbarUi {
                open: true,
                islands: true,
                ..Default::default()
            };
            state.notecards.use_library(super::super::saved::Library::memory());
            state.notecards.open_save(None);
            state.notecards.demo_save(&toolbar, &layout, true);
            let saved = state.notecards.take_selection().expect("saved");
            let builtin = Selection::builtin(Preset::OldSchool, &layout);
            for (left_with, after) in own_choices() {
                let mut toolbar = original.clone();
                after(&mut toolbar);
                let mut view = View::default();
                view.refresh(&toolbar, &layout, true);
                let case = format!("saved with {saved_with}, left with {left_with}");
                assert!(!view.dirty(Some(&saved)), "{case}");
                assert!(!view.dirty(Some(&builtin)), "built-in, {case}");
                assert!(!view.dirty(None), "never chosen, {case}");
                assert_eq!(view.source(None), Some(Source::Builtin(Preset::OldSchool)), "{case}");
                // an edit still is one, a button's shortcut included
                let mut moved = toolbar.clone();
                moved.address_visible = Some(!moved.address_visible.unwrap_or(true));
                let mut bound = toolbar.clone();
                bound.shortcuts.insert("fly".into(), key("F8"));
                for edited in [moved, bound] {
                    view.refresh(&edited, &layout, true);
                    assert!(view.dirty(Some(&saved)) && view.dirty(Some(&builtin)) && view.dirty(None), "{case}");
                }
            }
        }
    }

    /// The editor sets the lock aside, a save stores it as the user has it:
    /// an interface saved while locked is saved all the same (#7487).
    #[test]
    fn a_save_while_locked_leaves_no_unsaved_change_in_the_editor() {
        let layout = Layout::default();
        let ctx = egui::Context::default();
        let mut toolbar = Preset::OldSchool.layout(&layout);
        toolbar.locked = true;
        let mut state = super::super::ToolbarUi {
            open: true,
            islands: true,
            ..Default::default()
        };
        state.notecards.use_library(super::super::saved::Library::memory());
        state.notecards.open_save(None);
        state.notecards.demo_save(&toolbar, &layout, true);
        let selection = state.notecards.take_selection().expect("saved");
        assert!(selection.baseline.toolbar.locked);
        // the open editor sets the lock aside
        let suspended = state.suspend_lock(&ctx, &mut toolbar);
        assert!(suspended && !toolbar.locked);
        let mut view = View::default();
        view.refresh(&toolbar, &layout, true);
        assert!(!view.dirty(Some(&selection)));
    }

    /// Settings saved before Command Search had its button, by a user on the
    /// interface of `source`: the bars and what they are compared with lack
    /// it.
    fn before_command_search(source: Source) -> crate::settings::Settings {
        let layout = Layout::default();
        let mut settings = crate::settings::Settings::default();
        assert!(Preset::Light.apply(&mut settings, &layout));
        let without = |toolbar: &mut ToolbarSettings| {
            toolbar.command_search_button_migrated = false;
            toolbar
                .buttons
                .as_mut()
                .expect("a bundled bottom bar")
                .retain(|b| b.command != "command_search");
        };
        without(settings.toolbar.as_mut().expect("layout"));
        let selection = settings.toolbar_selection.as_mut().expect("selection");
        without(&mut selection.baseline.toolbar);
        selection.source = source;
        settings.toolbar_previous = Some(selection.baseline.clone());
        settings
    }

    /// The button the update adds never reads as an edit of a built-in
    /// interface; a saved interface lacks it, so there it can be saved.
    #[test]
    fn the_command_search_button_is_no_edit_of_a_built_in_interface() {
        let layout = Layout::default();
        let personal = Source::Personal {
            item: Uuid::from_u128(5),
            name: "Studio".into(),
            owner: Uuid::nil(),
        };
        for (source, dirty) in [(Source::Builtin(Preset::Light), false), (personal, true)] {
            let mut settings = before_command_search(source.clone());
            let before = profile::snapshot(settings.toolbar.as_ref().expect("layout"), &layout, true);
            let selection = settings.toolbar_selection.as_ref().expect("selection");
            assert!(selection.untouched(&before), "{source:?} before the update's first frame");
            assert!(settings.migrate_toolbar(Uuid::from_u128(1)));
            assert!(!settings.migrate_toolbar(Uuid::from_u128(1)), "once");
            let toolbar = settings.toolbar.as_mut().expect("layout");
            assert!(toolbar.placed("command_search", &layout));
            let selection = settings.toolbar_selection.as_ref().expect("selection");
            let mut view = View::default();
            view.refresh(toolbar, &layout, true);
            assert_eq!(view.dirty(Some(selection)), dirty, "{source:?}");
            let now = profile::snapshot(toolbar, &layout, true);
            assert!(selection.untouched(&now), "{source:?}");
            // the kept bars got it with the others: coming back later adds
            // nothing to them
            let previous = settings.toolbar_previous.as_ref().expect("kept bars");
            assert!(previous.toolbar.command_search_button_migrated && previous.toolbar.placed("command_search", &layout));
            // removed by the user: an edit of the built-in one, and the saved
            // one as it was saved
            let buttons = toolbar.buttons.as_mut().expect("a bundled bottom bar");
            buttons.retain(|b| b.command != "command_search");
            view.refresh(toolbar, &layout, true);
            assert_eq!(view.dirty(Some(selection)), !dirty, "{source:?}");
            // a change of the user's own is one
            toolbar.address_visible = Some(!toolbar.address_visible.unwrap_or(true));
            assert!(
                !selection.untouched(&profile::snapshot(toolbar, &layout, true)),
                "{source:?} edited"
            );
        }
    }

    /// Settings and a saved interface from when the Quick Find button had a
    /// keyboard: it takes its bolt in all of them, which is no edit.
    #[test]
    fn the_quick_find_buttons_new_icon_is_no_edit_of_an_interface() {
        let layout = Layout::default();
        let former = |toolbar: &mut ToolbarSettings| {
            let buttons = toolbar.buttons.as_mut().expect("a bundled bottom bar");
            let button = buttons.iter_mut().find(|b| b.command == "command_search").expect("Quick Find");
            button.icon = "keyboard-filled".into();
        };
        let mut settings = crate::settings::Settings::default();
        assert!(Preset::Light.apply(&mut settings, &layout));
        former(settings.toolbar.as_mut().expect("layout"));
        let selection = settings.toolbar_selection.as_mut().expect("selection");
        former(&mut selection.baseline.toolbar);
        settings.toolbar_previous = Some(selection.baseline.clone());
        assert!(settings.migrate_toolbar(Uuid::from_u128(1)));
        assert!(!settings.migrate_toolbar(Uuid::from_u128(1)), "once");
        let selection = settings.toolbar_selection.as_ref().expect("selection");
        let toolbar = settings.toolbar.as_ref().expect("layout");
        let mut view = View::default();
        view.refresh(toolbar, &layout, true);
        assert!(!view.dirty(Some(selection)));
        assert_eq!(settings.toolbar_previous.as_ref(), Some(&selection.baseline));

        let mut saved = toolbar.clone();
        former(&mut saved);
        let text = profile::write(&saved, &layout, true).expect("interface");
        assert!(text.contains("keyboard-filled"));
        assert_eq!(profile::read(&text), Ok(profile::snapshot(toolbar, &layout, true)));
    }

    #[test]
    fn a_selection_of_the_removed_builder_interface_loads_as_none() {
        let layout = Layout::default();
        let mut settings = crate::settings::Settings::default();
        assert!(Preset::Photographer.apply(&mut settings, &layout));
        let text = serde_json::to_string(&settings)
            .expect("settings")
            .replace("{\"Builtin\":\"photographer\"}", "{\"Builtin\":\"build\"}");
        assert!(text.contains("\"build\""));
        let restored: crate::settings::Settings = serde_json::from_str(&text).expect("the settings still load");
        assert!(restored.toolbar_selection.is_none());
        assert_eq!(restored.toolbar, settings.toolbar);
    }

    #[test]
    fn toolbar_selection_infers_existing_builtin_and_does_not_export_preset_identity() {
        let layout = Layout::default();
        let mut view = View::default();
        let toolbar = Preset::OldSchool.layout(&layout);
        view.refresh(&toolbar, &layout, true);
        assert_eq!(view.source(None), Some(Source::Builtin(Preset::OldSchool)));
        assert!(!view.dirty(None));
        let text = profile::write(&toolbar, &layout, true).expect("portable profile");
        assert!(!text.contains("baseline") && !text.contains("source") && !text.contains("toolbar_selection"));
        let mut edited = toolbar;
        edited.address_visible = Some(!edited.address_visible.unwrap_or(true));
        view.refresh(&edited, &layout, true);
        assert!(view.source(None).is_none());
        assert!(view.dirty(None));
    }
    #[test]
    fn toolbar_editor_adopts_an_existing_preset_before_the_first_edit_and_keeps_personal_identity() {
        let layout = Layout::default();
        let mut toolbar = Preset::OldSchool.layout(&layout);
        let mut state = super::super::ToolbarUi {
            open: true,
            islands: true,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                state.show(ui.ctx(), &p, &layout, &toolbar, None);
            },
        )
        .textures_delta
        .clear();
        let inferred = state.inferred_preset.take().expect("persist the initial identity");
        assert_eq!(inferred, Preset::OldSchool);
        let mut selected = Selection::builtin(inferred, &layout);
        toolbar.address_visible = Some(false);
        state.preset_view.refresh(&toolbar, &layout, true);
        assert!(state.preset_view.dirty(Some(&selected)));
        assert_eq!(state.preset_view.source(Some(&selected)), Some(Source::Builtin(inferred)));
        selected.source = Source::Personal {
            item: Uuid::new_v4(),
            owner: Uuid::new_v4(),
            name: "My old school".into(),
        };
        assert_eq!(
            state.preset_view.source(Some(&selected)),
            Some(selected.source.clone()),
            "same layout does not replace a personal identity with the built-in"
        );
    }
    #[test]
    fn toolbar_deleted_personal_identity_becomes_unsaved_without_changing_its_layout() {
        let layout = Layout::default();
        let mut selection = Selection::builtin(Preset::Photographer, &layout);
        let item = Uuid::new_v4();
        selection.source = Source::Personal {
            owner: Uuid::nil(),
            item,
            name: "Tools".into(),
        };
        let baseline = selection.baseline.clone();
        assert!(!selection.removed(Uuid::new_v4()));
        assert!(selection.removed(item));
        assert_eq!(selection.source, Source::Custom);
        assert_eq!(selection.baseline, baseline);
        let mut view = View::default();
        view.refresh(&baseline.toolbar, &layout, true);
        assert!(
            view.dirty(Some(&selection)),
            "a deleted personal interface is no longer saved, even if it matches a built-in"
        );
        assert_eq!(view.source(Some(&selection)), Some(Source::Custom));
    }
    #[test]
    fn toolbar_save_is_visible_only_after_editing_and_disappears_after_reverting() {
        fn contains(shape: &egui::Shape, wanted: &str) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.text() == wanted,
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains(shape, wanted)),
                _ => false,
            }
        }
        let layout = Layout::default();
        for personal in [false, true] {
            let mut selected = Selection::builtin(Preset::OldSchool, &layout);
            if personal {
                selected.source = Source::Personal {
                    item: Uuid::new_v4(),
                    owner: Uuid::new_v4(),
                    name: "My interface".into(),
                };
            }
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let mut state = super::super::ToolbarUi {
                open: true,
                islands: true,
                ..Default::default()
            };
            for edited in [false, true, false] {
                let mut toolbar = selected.baseline.toolbar.clone();
                if edited {
                    toolbar.address_visible = Some(!toolbar.address_visible.unwrap_or(true));
                }
                let mut visible = false;
                for _ in 0..4 {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0))),
                            ..Default::default()
                        },
                        |ui| {
                            state.show(ui.ctx(), &p, &layout, &toolbar, Some(&selected));
                        },
                    );
                    output.textures_delta.clear();
                    visible = output
                        .shapes
                        .iter()
                        .any(|shape| contains(&shape.shape, aurora_i18n::tr!("common-save")));
                }
                assert_eq!(
                    visible, edited,
                    "personal={personal}; an untouched or reverted interface has no Save action"
                );
            }
        }
    }
}
