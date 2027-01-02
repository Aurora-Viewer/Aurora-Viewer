// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloateravatarrendersettings.cpp,
//   newview/llfloateravatarrendersettings.h
//     Copyright (C) 2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Share display exceptions between the resident menus and their editor.
use super::*;
use crate::ui::avatar_render_settings::Row;
use uuid::Uuid;

fn apply(settings: &mut Settings, agent: Uuid, ids: &[Uuid], mode: u8) -> bool {
    if mode > 2 {
        return false;
    }
    let mut changed = false;
    for id in ids.iter().copied().filter(|id| !id.is_nil() && *id != agent) {
        if settings.render_exception(&id) != mode {
            settings.set_render_exception(id, mode);
            changed = true;
        }
    }
    changed
}

impl App {
    pub(super) fn set_avatar_render_settings(&mut self, ids: &[Uuid], mode: u8) {
        if apply(&mut self.settings, self.world.agent_id, ids, mode) {
            self.settings.save();
        }
    }

    pub(super) fn avatar_render_settings_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let rows = if self.panels.avatar_render_settings {
            rows(&self.world, self.settings.render_exceptions_map())
        } else {
            Vec::new()
        };
        if let Some(change) = self
            .avatar_render_settings_ui
            .show(ctx, p, &rows, &mut self.world, &mut self.panels.avatar_render_settings)
        {
            self.set_avatar_render_settings(&change.ids, change.mode);
        }
    }

    pub(super) fn demo_avatar_render_settings(&mut self, mode: &str) {
        self.panels.avatar_render_settings = true;
        self.panels.people = false;
        self.panels.chat = false;
        self.settings.render_exceptions.clear();
        if mode != "empty" {
            for (id, name, setting) in [
                (crate::demo::DEMO_LOUP, "Loup Demo", 2),
                (crate::demo::DEMO_NOVA, "Nova Demo", 1),
                (Uuid::from_u128(0xD664), "Distant Resident", 2),
            ] {
                self.world.social.names.insert(id, name.to_owned());
                self.settings.set_render_exception(id, setting);
            }
        }
    }
}

/// The window's rows: every resident by their complete name, as
/// LLFloaterAvatarRenderSettings::updateList
/// (indra/newview/llfloateravatarrendersettings.cpp) lists them, with no
/// RLVa test (`NameScope::Roster`).
fn rows(world: &crate::world::World, exceptions: std::collections::HashMap<Uuid, u8>) -> Vec<Row> {
    exceptions
        .into_iter()
        .filter(|(id, mode)| !id.is_nil() && *id != world.agent_id && (1..=2).contains(mode))
        .map(|(id, mode)| {
            world.social.avatar_names.want(&id);
            let name = world.social.name_in(crate::world::names::NameScope::Roster, &id);
            Row { id, mode, name }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_render_settings_edit_distant_residents_without_changing_other_exceptions() {
        let mut settings = Settings::default();
        let (agent, a, b, other) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4));
        settings.set_render_exception(other, 1);
        assert!(apply(&mut settings, agent, &[a, b, a, agent, Uuid::nil()], 2));
        assert_eq!(settings.render_exceptions.len(), 3);
        assert!(!apply(&mut settings, agent, &[a, b], 2));
        assert!(!apply(&mut settings, agent, &[other], 3));
        assert!(apply(&mut settings, agent, &[a, b], 1));
        // The same serialized settings feed both the menu and the next session.
        let bytes = serde_json::to_vec(&settings).expect("settings");
        let mut restored: Settings = serde_json::from_slice(&bytes).expect("reload");
        assert_eq!(restored.render_exception(&a), 1);
        assert!(apply(&mut restored, agent, &[a, b], 0));
        assert_eq!(restored.render_exceptions_map(), std::collections::HashMap::from([(other, 1)]));
        let rules = crate::scene::complexity::Rules {
            max: 1,
            max_area: 0.0,
            mode: 0,
            exceptions: &settings.render_exceptions_map(),
            friends: &Default::default(),
        };
        assert!(rules.too_complex(&a, false, 0, 0.0));
        settings.set_render_exception(a, 2);
        let rules = crate::scene::complexity::Rules {
            exceptions: &settings.render_exceptions_map(),
            ..rules
        };
        assert!(!rules.too_complex(&a, false, u32::MAX, 100_000.0));
    }

    /// Mute list and Avatar Render Settings stay apart, as in the Second Life
    /// viewer (`LLMuteList` vs `LLRenderMuteList`) and Firestorm (FIRE-11783
    /// only forces a silhouette while the mute entry exists). Unblock must
    /// not clear a hand-set Never fully render; the block silhouette is mode
    /// 3 from `blocked_ids`, gone when the mute entry is gone.
    #[test]
    fn unblock_leaves_hand_set_never_fully_render_and_drops_block_silhouette() {
        let mut settings = Settings::default();
        let other = Uuid::from_u128(2);
        settings.set_render_exception(other, 1);
        // Frame loop: saved exceptions, then mode 3 for each blocked resident.
        let mut exceptions = settings.render_exceptions_map();
        exceptions.insert(other, 3);
        let rules = crate::scene::complexity::Rules {
            max: 0,
            max_area: 0.0,
            mode: 0,
            exceptions: &exceptions,
            friends: &Default::default(),
        };
        assert!(rules.too_complex(&other, false, u32::MAX, 100_000.0), "blocked: silhouette");
        // After Unblock the mute entry is gone: no mode 3 overlay. Mode 1 stays.
        assert_eq!(settings.render_exception(&other), 1, "hand-set Never fully render stays");
        let after = settings.render_exceptions_map();
        let rules = crate::scene::complexity::Rules {
            exceptions: &after,
            ..rules
        };
        assert!(rules.too_complex(&other, false, u32::MAX, 100_000.0), "mode 1 still silhouettes");
        settings.set_render_exception(other, 0);
        let clear = settings.render_exceptions_map();
        let rules = crate::scene::complexity::Rules {
            exceptions: &clear,
            ..rules
        };
        assert!(!rules.too_complex(&other, false, 0, 0.0), "block alone: no leftover silhouette");
    }
    /// LLFloaterAvatarRenderSettings has no RLVa test: under `@shownames`
    /// its list still names every resident.
    #[test]
    fn avatar_render_settings_name_everyone_under_shownames() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let id = Uuid::from_u128(0x7e58);
        world.social.avatar_names.on_legacy(id, "Render", "Tester");
        world.rlva.configure(true);
        world.rlva_console_input("@shownames=n");
        world.refresh_rlva_privacy();
        assert!(!world.rlva_can_name(id));
        let rows = rows(&world, std::collections::HashMap::from([(id, 2), (world.agent_id, 1)]));
        assert_eq!(rows.len(), 1);
        assert!(rows[0].name.contains("Render Tester"), "{}", rows[0].name);
    }
}
