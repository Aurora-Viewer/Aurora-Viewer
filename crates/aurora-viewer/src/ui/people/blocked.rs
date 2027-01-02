// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsblocklistmenu.cpp, newview/fsblocklistmenu.h
//     Copyright (c) 2014 Ansariel Hiller
//     originally LGPL 2.1 only
//   [Firestorm] newview/fspanelblocklist.cpp, newview/fspanelblocklist.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (c) 2014 Ansariel Hiller
//     originally LGPL 2.1 only
//   newview/llblocklist.cpp, newview/llblocklist.h, newview/llmutelist.cpp,
//   newview/llmutelist.h, newview/llpanelblockedlist.cpp,
//   newview/llpanelblockedlist.h
//     Copyright (C) 2010-2012, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! People › Blocked in Aurora's look (the People mock-up v2): the block
//! list (LLPanelBlockedList, panel_block_list_sidetray.xml, LLMuteList) as
//! rows, what is blocked of each in pills (everything, or voice, text,
//! particles, object sounds), each pill a click away from changing it as
//! the list's menu does (menu_fs_block_list.xml), "Unblock" on the row
//! under the pointer, and "Block by name" for an object
//! (LLFloaterGetBlockedObjectName). Ctrl / Shift choose several to unblock
//! at once (removeMutes).
//!
//! An Aurora addition (`world::partial_blocks`): the residents blocked in
//! part on this PC only (their particles, their worn, rezzed or gesture
//! sounds, from the avatar menu) are listed too, with a pill for each
//! part, and every part can be switched from the row's menu.

use super::rows::{self, RICH_GAP, RICH_H};
use super::{Ctx, PeopleAction, PeopleUi};
use crate::ui::{menu, widgets};
use crate::world::block_notes::{Key, Note};
use crate::world::mutes::{Mute, MuteType, flag};
use crate::world::partial_blocks::{Local, Part, SOUND_GESTURE, SOUND_REZZED, SOUND_WORN, local_only};
use egui::{FontId, Pos2, Rect, Sense, Vec2};
use uuid::Uuid;

/// What can be blocked apart, in the pills' order.
const PARTS: [(u32, &str); 4] = [
    (flag::VOICE_CHAT, "people-blocked-voice"),
    (flag::TEXT_CHAT, "people-blocked-text"),
    (flag::PARTICLES, "common-particles"),
    (flag::OBJECT_SOUNDS, "people-blocked-sounds"),
];

/// A block list entry's key: its id, or its name for a legacy entry.
fn key(m: &Mute) -> (Uuid, String) {
    (m.id, m.name.clone())
}

/// A row's own id in the selection: the entry's id, or one made of its name.
fn row_id(m: &Mute) -> Uuid {
    if m.id.is_nil() {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        m.name.hash(&mut h);
        let h = h.finish();
        Uuid::from_u64_pair(h, !h)
    } else {
        m.id
    }
}

/// The sound kinds a local block holds apart (`world::partial_blocks`):
/// the kind, its pill's id and label, and its menu row.
const SOUND_KINDS: [(u8, u32, &str, &str); 3] = [
    (SOUND_WORN, 0x100, "people-blocked-worn-sounds", "ui-context-block-worn-sounds"),
    (
        SOUND_REZZED,
        0x200,
        "people-blocked-rezzed-sounds",
        "ui-context-block-rezzed-sounds",
    ),
    (
        SOUND_GESTURE,
        0x400,
        "people-blocked-gesture-sounds",
        "ui-context-block-gesture-sounds",
    ),
];

/// The pills of an entry: everything, or what of it is blocked (a set flag
/// means "not blocked", LLMute flags); a by-name entry blocks everything.
/// A resident's local blocks (`local`) add the parts the block list does
/// not cover already: their particles, and each kind of their sounds.
pub(super) fn pills(m: &Mute, local: Local) -> Vec<(u32, &'static str)> {
    if m.kind == MuteType::ByName || m.flags & flag::ALL == 0 {
        return vec![(flag::ALL, aurora_i18n::tr!("people-blocked-all"))];
    }
    let mut pills = Vec::new();
    for (bit, key) in PARTS {
        let listed = m.flags & bit == 0;
        if listed || (bit == flag::PARTICLES && local.particles) {
            pills.push((bit, aurora_i18n::text(key)));
        } else if bit == flag::OBJECT_SOUNDS {
            pills.extend(
                SOUND_KINDS
                    .iter()
                    .filter(|(kind, ..)| local.sounds & kind != 0)
                    .map(|(_, id, key, _)| (*id, aurora_i18n::text(key))),
            );
        }
    }
    pills
}

/// The local blocks of an entry's resident (none for an object).
fn local_of(world: &crate::world::World, m: &Mute) -> Local {
    if m.kind == MuteType::Agent {
        world.local_blocks(&m.id)
    } else {
        Local::default()
    }
}

pub(super) fn tab(ui: &mut egui::Ui, c: &mut Ctx, st: &mut PeopleUi) {
    use crate::world::mutes::LoadState;
    let p = c.p;
    let world = c.world;
    ui.spacing_mut().item_spacing.y = 0.0;
    let status = match world.mutes.state {
        LoadState::Initial | LoadState::Requested(_) => Some(aurora_i18n::tr!("ui-people-loading-block-list")),
        LoadState::Degraded => Some(aurora_i18n::tr!("ui-people-the-server-did-not-respond-using-the-local-list")),
        LoadState::Loaded => None,
    };
    if let Some(s) = status {
        ui.label(egui::RichText::new(s).size(11.5).color(p.muted));
        ui.add_space(4.0);
    }
    let line = Vec2::new(ui.available_width(), rows::TOOLBAR_H);
    ui.allocate_ui_with_layout(line, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let by_name = widgets::action_button(
            ui,
            p,
            "ban",
            aurora_i18n::tr!("ui-people-block-by-name"),
            widgets::ActionKind::Flat,
            Vec2::new(0.0, rows::TOOLBAR_H),
        );
        menu::dropdown(&by_name, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
            ui.set_width(240.0);
            ui.label(
                egui::RichText::new(aurora_i18n::tr!("ui-people-exact-object-name"))
                    .size(12.0)
                    .color(p.muted),
            );
            let r = ui.add(egui::TextEdit::singleline(&mut st.block_name).desired_width(f32::INFINITY));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ok = !st.block_name.trim().is_empty();
            ui.add_space(4.0);
            let block = widgets::action_button_if(
                ui,
                p,
                "ban",
                aurora_i18n::tr!("people-blocked-block"),
                widgets::ActionKind::Primary,
                Vec2::new(0.0, 26.0),
                ok,
            );
            if (block.clicked() || enter) && ok {
                // as typed (LLPanelBlockedList::callbackBlockByName, Second
                // Life viewer, indra/newview/llpanelblockedlist.cpp): the
                // whole name has to match
                c.actions.push(PeopleAction::BlockByName(std::mem::take(&mut st.block_name)));
                ui.close();
            }
        });
        let w = ui.available_width();
        widgets::clearable_search_box(ui, p, &mut st.filter, aurora_i18n::tr!("people-filter-short"), w);
    });
    ui.add_space(7.0);
    let filter = st.filter.trim().to_lowercase();
    let mut entries: Vec<Mute> = world
        .blocked_entries()
        .into_iter()
        .filter(|m| filter.is_empty() || m.name.to_lowercase().contains(&filter))
        .collect();
    // by name, BlockPeopleSortOrder's default (LLBlockList::sortByName)
    entries.sort_by_cached_key(|m| crate::natural_order::key(&m.name));
    let order: Vec<Uuid> = entries.iter().map(row_id).collect();
    st.sel.retain(|id| order.contains(id));
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("people-blocked-rows")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = RICH_GAP;
            if entries.is_empty() {
                rows::empty(ui, p, aurora_i18n::tr!("ui-people-nobody-is-blocked"));
            }
            for m in &entries {
                row(ui, c, st, m, &entries, &order);
            }
        });
}

/// The width of "Unblock" on a row.
fn unblock_width(ui: &egui::Ui) -> f32 {
    ui.painter()
        .layout_no_wrap(
            aurora_i18n::tr!("common-unblock").to_owned(),
            FontId::new(12.5, crate::ui::fonts::semibold(ui.ctx())),
            egui::Color32::PLACEHOLDER,
        )
        .size()
        .x
        + 20.0
}

fn row(ui: &mut egui::Ui, c: &mut Ctx, st: &mut PeopleUi, m: &Mute, all: &[Mute], order: &[Uuid]) {
    let p = c.p;
    let id = row_id(m);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), RICH_H), Sense::click());
    widgets::reveal_search_selection(
        ui,
        &resp,
        st.anchor.filter(|id| st.sel.contains(id)).or_else(|| st.sel.last().copied()) == Some(id),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let selected = st.sel.contains(&id);
    let hot = ui.rect_contains_pointer(rect) || st.row_menu == Some(id) || st.demo_hover == Some(id);
    rows::face(ui, p, rect, selected, hot);
    let name = if m.name.trim().is_empty() {
        aurora_i18n::tr!("common-unnamed")
    } else {
        m.name.as_str()
    };
    let left = match m.kind {
        MuteType::Agent => {
            let disc = Rect::from_center_size(Pos2::new(rect.left() + 8.0 + 15.0, rect.center().y), Vec2::splat(30.0));
            widgets::avatar_disc(ui, p, disc, None, name, false);
            rows::names_left(rect)
        }
        MuteType::Object => rows::tile(ui, p, rect, None, "box", "", p.raised),
        _ => rows::tile(ui, p, rect, None, "ban", "", p.raised),
    };
    // from the right edge: "Unblock" under the pointer, then the pills
    let blocked = pills(m, local_of(c.world, m));
    let mut widths: Vec<f32> = Vec::new();
    if hot {
        widths.push(unblock_width(ui));
    }
    // the pills right to left: the last one nearest the edge
    widths.extend(blocked.iter().rev().map(|(_, label)| widgets::filter_pill_width(ui, "", label)));
    let end = rows::end(rect, left, &widths, 6.0, true);
    let mut items = end.items.iter();
    let mut clicked_inside = false;
    if hot && let Some(cell) = items.next() {
        let r = Rect::from_center_size(cell.center(), Vec2::new(cell.width(), 26.0));
        // `place`, not `put`: the row is already laid out, and putting the
        // hover-only button would move the cursor back over the rows below
        // (#2291).
        let unblock = ui.place(
            r,
            egui::Button::new(egui::RichText::new(aurora_i18n::tr!("common-unblock")).size(12.5)),
        );
        if unblock.clicked() {
            clicked_inside = true;
            for target in targets(st, m, all) {
                let (tid, tname) = key(&target);
                c.actions.push(PeopleAction::Unblock(tid, tname));
            }
        }
    }
    let mut menu_open = false;
    for ((bit, label), cell) in blocked.iter().rev().zip(items) {
        let r = Rect::from_center_size(cell.center(), Vec2::new(cell.width(), 26.0));
        let pill = widgets::filter_pill_at(ui, p, r, ui.scope_id().with(("people-blocked-pill", id, *bit)), "", label, false);
        if m.kind != MuteType::ByName {
            menu_open |= menu::dropdown(&pill, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                parts_menu(ui, c.p, c.world, c.actions, m)
            });
        }
        clicked_inside |= pill.clicked();
    }
    if let Some((cell, n)) = end.more {
        rows::paint_more(ui, p, cell, n);
    }
    // the block notes (#6782): "Resident · Blocked 12 Dec 2026 · why"
    let note = note_of(c.world, m);
    let second = match note {
        Some(n) => second_line(m.kind.label(), n),
        None => m.kind.label().to_owned(),
    };
    rows::names(ui, p, rect, left, end.names_right, name, p.ink, &second, None, None);
    let resp = match note.and_then(crate::ui::block_note::tooltip) {
        Some(tip) => resp.on_hover_text(tip),
        None => resp,
    };
    super::keep_row_menu(st, id, menu_open);
    if !clicked_inside && resp.clicked() {
        let mods = ui.input(|i| i.modifiers);
        crate::ui::contacts::click_select(&mut st.sel, &mut st.anchor, order, id, mods);
    }
    if resp.secondary_clicked() && !selected {
        st.sel = vec![id];
        st.anchor = Some(id);
    }
    // menu_fs_block_list.xml; for several, unblock them all
    let several = st.sel.len() > 1 && st.sel.contains(&id);
    let chosen = targets(st, m, all);
    menu::context_menu(&resp, p, |ui| {
        if several {
            if menu::item(ui, p, "circle-check-filled", aurora_i18n::tr!("common-unblock")) {
                for target in &chosen {
                    let (tid, tname) = key(target);
                    c.actions.push(PeopleAction::Unblock(tid, tname));
                }
            }
            return;
        }
        if menu::item(ui, p, "circle-check-filled", aurora_i18n::tr!("common-unblock")) {
            c.actions.push(PeopleAction::Unblock(m.id, m.name.clone()));
        }
        if m.kind != MuteType::ByName {
            parts_menu(ui, c.p, c.world, c.actions, m);
        }
        if note_editable(c.world, m) {
            menu::separator(ui, p);
            if menu::item(ui, p, "pencil-filled", aurora_i18n::tr!("ui-block-note-edit")) {
                c.actions.push(PeopleAction::EditBlockNote {
                    key: Key::of_mute(m),
                    name: name.to_owned(),
                    object: matches!(m.kind, MuteType::Object | MuteType::ByName),
                });
            }
        }
        menu::separator(ui, p);
        if menu::item_if(ui, p, "user-filled", aurora_i18n::tr!("common-profile"), profile_shown(c.world, m)) {
            // LLBlockList names its residents whatever `@shownames`
            c.actions.push(PeopleAction::RosterProfile(m.id));
        }
    });
}

/// Whether a row has "Edit note…": the notes are on and the row is on the
/// block list. A row of local blocks only (`World::blocked_entries`) has no
/// entry to note, and may carry a stand-in for its name.
pub(super) fn note_editable(world: &crate::world::World, m: &Mute) -> bool {
    world.block_notes.enabled && !local_only(m)
}

/// An entry's note and date, when the block notes are on.
pub(super) fn note_of<'a>(world: &'a crate::world::World, m: &Mute) -> Option<&'a Note> {
    world.block_notes.enabled.then(|| world.block_notes.get(&Key::of_mute(m))).flatten()
}

/// A row's second line with the block notes on: what it is, its date, and
/// its reason and note on one line.
pub(super) fn second_line(kind: &str, note: &Note) -> String {
    let mut s = format!("{kind} · {}", crate::ui::block_note::date_line(note));
    let summary = crate::ui::block_note::summary(note);
    if !summary.is_empty() {
        s.push_str(" · ");
        s.push_str(&summary);
    }
    s
}

/// The entries a row's action applies to: the selection when the row is
/// part of it, else the row alone.
fn targets(st: &PeopleUi, m: &Mute, all: &[Mute]) -> Vec<Mute> {
    let id = row_id(m);
    if st.sel.contains(&id) {
        all.iter().filter(|x| st.sel.contains(&row_id(x))).cloned().collect()
    } else {
        vec![m.clone()]
    }
}

/// "Profile" on an entry: a resident's, but not from a row of local blocks
/// only while `@shownames` hides them (the row carries their stand-in,
/// `World::blocked_entries`, and the profile would name them).
pub(super) fn profile_shown(world: &crate::world::World, m: &Mute) -> bool {
    m.kind == MuteType::Agent && (!local_only(m) || world.rlva_can_name(m.id))
}

/// What of an entry is blocked, each a toggle (LLMute flags).
pub(super) fn parts_menu(
    ui: &mut egui::Ui,
    p: &crate::theme::Palette,
    world: &crate::world::World,
    actions: &mut Vec<PeopleAction>,
    m: &Mute,
) {
    // a row of local blocks only is not on the block list: ticking a part
    // the list holds makes its entry, under the resident's own name and
    // not the row's, so those parts wait for that name, and for the
    // server's list (`World::list_name_of_local`)
    let list_name = if local_only(m) {
        world.list_name_of_local(&m.id)
    } else {
        Some(m.name.clone())
    };
    for (bit, icon, label) in [
        (flag::VOICE_CHAT, "microphone-off", aurora_i18n::tr!("ui-people-block-voice")),
        (flag::TEXT_CHAT, "message-off", aurora_i18n::tr!("ui-people-block-text")),
        (flag::PARTICLES, "sparkles-filled", aurora_i18n::tr!("common-block-particles")),
        (flag::OBJECT_SOUNDS, "volume-off", aurora_i18n::tr!("ui-people-block-object-sounds")),
    ] {
        // a set flag means "not blocked" (LLMute flags); a resident's
        // particles are blocked by a local block as well
        let resident = m.kind == MuteType::Agent;
        let particles = resident && bit == flag::PARTICLES;
        let mut on = m.flags & bit == 0 || (particles && world.local_blocks(&m.id).particles);
        if menu::toggle_if(ui, p, icon, label, &mut on, particles || list_name.is_some()) {
            // off: whichever holds it; on, for a resident the block list
            // does not have: a local block, as from the avatar menu
            actions.push(if particles && (!on || local_only(m)) {
                PeopleAction::PartBlock {
                    id: m.id,
                    part: Part::Particles,
                    on,
                }
            } else {
                PeopleAction::BlockFlag {
                    id: m.id,
                    name: list_name.clone().unwrap_or_default(),
                    kind: m.kind,
                    flag: bit,
                    on,
                }
            });
        }
    }
    // each kind of a resident's sounds, as in the avatar menu: ticked when
    // the block list's sounds part or a local block covers it
    if m.kind == MuteType::Agent {
        for (kind, _, _, label) in SOUND_KINDS {
            let part = Part::Sound(kind);
            let mut on = world.part_blocked(&m.id, part);
            if menu::toggle(ui, p, "volume-off", aurora_i18n::text(label), &mut on) {
                actions.push(PeopleAction::PartBlock { id: m.id, part, on });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hover-only "Unblock" button must not take its room from the rows
    /// below: the list keeps its gaps (#2291).
    #[test]
    fn hovering_a_row_keeps_the_rows_below_in_place() {
        use crate::world::mutes::LoadState;

        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        // Compare hover states without the scroll bar's width animation.
        frames.ctx.all_styles_mut(|style| style.animation_time = 0.0);
        let p = theme.palette();
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.mutes.state = LoadState::Loaded;
        let first = Uuid::from_u128(0xB000);
        for (id, name) in [(first, "Alpha"), (Uuid::from_u128(0xB001), "Beta")] {
            world
                .mutes
                .add(
                    Mute {
                        id,
                        name: name.into(),
                        kind: MuteType::Agent,
                        flags: 0,
                    },
                    0,
                )
                .expect("the test entry is added");
        }
        let bounds = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(400.0, 500.0));
        let pics: std::collections::HashMap<Uuid, egui::TextureHandle> = std::collections::HashMap::new();
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut friends = super::super::FriendsSettings::default();
        let mut actions = Vec::new();
        let mut st = PeopleUi::default();
        let mut beta_y = |frames: &mut crate::ui::widgets::elide_tests::Frames, hot: Option<Uuid>| {
            st.demo_hover = hot;
            let mut found = None;
            for _ in 0..3 {
                let shapes = frames.shapes(Vec::new(), |ui| {
                    let mut child = super::super::nearby::list_ui(ui, bounds, "blocked-hover-test", true);
                    let mut c = Ctx {
                        p: &p,
                        world: &world,
                        contacts: &mut contacts,
                        friends: &mut friends,
                        images: &pics,
                        actions: &mut actions,
                        embedded_contacts: false,
                        contact_sheet_on_click: false,
                        contact_sheet_room: false,
                    };
                    tab(&mut child, &mut c, &mut st);
                });
                found = shapes.iter().find_map(|shape| match shape {
                    egui::Shape::Text(t) if t.galley.text() == "Beta" => Some(t.pos.y),
                    _ => None,
                });
            }
            found.expect("the second entry is painted")
        };
        let idle = beta_y(&mut frames, None);
        let hovered = beta_y(&mut frames, Some(first));
        assert_eq!(hovered, idle, "hovering the first entry must not move the rows below");
    }

    /// Both styles hand on the name typed as it is, spaces and "Resident"
    /// included (LLPanelBlockedList::callbackBlockByName).
    #[test]
    fn block_by_name_hands_on_the_name_as_typed() {
        const TYPED: &str = " Greeter Resident ";
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.mutes.state = crate::world::mutes::LoadState::Loaded;
        let bounds = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(500.0, 500.0));
        let pics: std::collections::HashMap<Uuid, egui::TextureHandle> = std::collections::HashMap::new();
        for legacy in [false, true] {
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            theme.apply(&frames.ctx, 1.0);
            let mut contacts = crate::ui::contacts::ContactsUi::default();
            let mut friends = super::super::FriendsSettings::default();
            let mut actions = Vec::new();
            let mut st = PeopleUi {
                block_name: TYPED.into(),
                ..Default::default()
            };
            let mut draw = |ui: &mut egui::Ui| {
                let mut child = super::super::nearby::list_ui(ui, bounds, "block-by-name-test", true);
                if legacy {
                    super::super::blocked_tab(&mut child, &p, &world, &mut st, "", &mut actions);
                    return;
                }
                let mut c = Ctx {
                    p: &p,
                    world: &world,
                    contacts: &mut contacts,
                    friends: &mut friends,
                    images: &pics,
                    actions: &mut actions,
                    embedded_contacts: false,
                    contact_sheet_on_click: false,
                    contact_sheet_room: false,
                };
                tab(&mut child, &mut c, &mut st);
            };
            // Aurora's look asks for the name under its button
            let open = aurora_i18n::tr!("ui-people-block-by-name");
            let confirm = aurora_i18n::tr!("people-blocked-block");
            for label in if legacy { vec![open] } else { vec![open, confirm] } {
                let mut at = None;
                for _ in 0..3 {
                    let texts = frames.run(Vec::new(), &mut draw);
                    at = texts.iter().find(|t| t.source == label).map(|t| t.rect.center());
                }
                frames.click(at.expect("the button is painted"), &mut draw);
            }
            let typed: Vec<&str> = actions
                .iter()
                .filter_map(|a| match a {
                    PeopleAction::BlockByName(name) => Some(name.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(typed, [TYPED], "legacy style: {legacy}");
            assert!(st.block_name.is_empty(), "the box is ready for another name");
        }
    }

    #[test]
    fn the_pills_say_what_is_blocked() {
        let m = |kind, flags| Mute {
            id: Uuid::from_u128(1),
            name: "x".into(),
            kind,
            flags,
        };
        // everything
        assert_eq!(pills(&m(MuteType::Agent, 0), Local::default()).len(), 1);
        assert_eq!(pills(&m(MuteType::Agent, 0), Local::default())[0].0, flag::ALL);
        assert_eq!(pills(&m(MuteType::ByName, 0), Local::default())[0].0, flag::ALL);
        // voice and text blocked: the particles and sounds flags are set
        let parts: Vec<u32> = pills(&m(MuteType::Agent, flag::PARTICLES | flag::OBJECT_SOUNDS), Local::default())
            .iter()
            .map(|(b, _)| *b)
            .collect();
        assert_eq!(parts, vec![flag::VOICE_CHAT, flag::TEXT_CHAT]);
        // the sounds of an object only
        let parts: Vec<u32> = pills(&m(MuteType::Object, flag::ALL & !flag::OBJECT_SOUNDS), Local::default())
            .iter()
            .map(|(b, _)| *b)
            .collect();
        assert_eq!(parts, vec![flag::OBJECT_SOUNDS]);
    }

    /// A resident's local blocks show as pills where the block list does
    /// not cover the part already: alone for someone the list does not
    /// have, beside the list's parts otherwise, and never under "Everything".
    #[test]
    fn the_pills_say_what_is_blocked_on_this_pc_too() {
        let m = |flags| Mute {
            id: Uuid::from_u128(1),
            name: "x".into(),
            kind: MuteType::Agent,
            flags,
        };
        let ids = |m: &Mute, local| pills(m, local).iter().map(|(b, _)| *b).collect::<Vec<u32>>();
        let local = Local {
            particles: true,
            sounds: SOUND_WORN | SOUND_GESTURE,
        };
        // not on the block list
        assert_eq!(ids(&m(flag::ALL), local), vec![flag::PARTICLES, 0x100, 0x400]);
        assert!(ids(&m(flag::ALL), Local::default()).is_empty());
        // voice blocked on the list
        assert_eq!(
            ids(&m(flag::ALL & !flag::VOICE_CHAT), local),
            vec![flag::VOICE_CHAT, flag::PARTICLES, 0x100, 0x400]
        );
        // the list covers the particles and the sounds: each once
        assert_eq!(
            ids(&m(flag::VOICE_CHAT | flag::TEXT_CHAT), local),
            vec![flag::PARTICLES, flag::OBJECT_SOUNDS]
        );
        assert_eq!(ids(&m(0), local), vec![flag::ALL]);
    }
}
