// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterimcontainer.cpp, newview/fsfloaterimcontainer.h,
//   newview/llfloaterimcontainer.cpp, newview/llfloaterimcontainer.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The column of conversations of Aurora's workspace (FSFloaterIMContainer's
//! tabs, laid out as a desktop chat's list): a search field that filters
//! them and starts new ones, Contacts and the nearby chat pinned on top,
//! then the private messages, the groups and the conferences, each section
//! with its "+" (start an IM, a group chat, a conference). An entry shows
//! the picture with the status shape, the name and what happens there (the
//! last message, a call, someone typing); unread conversations are bold,
//! counted, and marked at the left edge, by a grey pulse behind them or by
//! a grey glow round their picture (Preferences › Chat, `UnreadMark`). Narrow, the column becomes a rail
//! of pictures. A call in another conversation keeps its panel at the
//! bottom (microphone, back to it, hang up). The slim list
//! (`chat_slim_list`) draws a narrower column of one-line entries: the name
//! alone, a smaller picture.

use super::{ChatUi, ConvAction, close_tip, presence};
use crate::settings::UnreadMark;
use crate::theme::Palette;
use crate::world::World;
use crate::world::contact_sets::appearance::ICONS;
use crate::world::names::NameScope;
use aurora_i18n::UiUpper;
use egui::{Color32, RichText};
use std::collections::HashMap;
use uuid::Uuid;

/// Width of the column, and of the rail it becomes in a narrow window.
pub(super) const WIDTH: f32 = 232.0;
pub(super) const RAIL: f32 = 58.0;
const ENTRY_H: f32 = 44.0;
/// From the middle of an entry's name to the middle of its subtitle.
const LINE_GAP: f32 = 17.0;
const PIC: f32 = 32.0;
/// The glyph on an entry's square (nearby chat, a group without insignia).
pub(super) const GLYPH: f32 = 17.0;
/// The slim list's column (`Settings::chat_slim_list`): the width of the
/// Bubbles and Lines styles' list (`LIST_W`), entries of one line with a
/// smaller picture. An Aurora option: Firestorm's vertical conversation
/// tabs are one line too. Its rail is the usual one.
pub(super) const SLIM_WIDTH: f32 = 170.0;
const SLIM_ENTRY_H: f32 = 28.0;
const SLIM_PIC: f32 = 20.0;
const SLIM_GLYPH: f32 = 12.0;

/// How the entries are drawn: the rail's picture alone, Aurora's name over
/// what happens there, or the slim list's name alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Look {
    Rail,
    TwoLines,
    OneLine,
}

impl Look {
    fn of(rail: bool, slim: bool) -> Look {
        match (rail, slim) {
            (true, _) => Look::Rail,
            (false, false) => Look::TwoLines,
            (false, true) => Look::OneLine,
        }
    }

    /// An entry's height, and the gap between its two lines' middles.
    fn entry_h(self, ui: &egui::Ui) -> (f32, f32) {
        let gap = crate::ui::widgets::two_lines_gap(ui, &egui::FontId::proportional(13.0), &egui::FontId::proportional(11.0), LINE_GAP);
        match self {
            Look::OneLine => (SLIM_ENTRY_H, gap),
            _ => (ENTRY_H + gap - LINE_GAP, gap),
        }
    }

    /// The side of an entry's picture and of the glyph on its square.
    fn pic(self) -> (f32, f32) {
        match self {
            Look::OneLine => (SLIM_PIC, SLIM_GLYPH),
            _ => (PIC, GLYPH),
        }
    }
}

/// Who a conversation is with, for the column.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Private,
    Group,
    Conference,
}

/// The kind of a conversation of the list.
pub(super) fn kind(world: &World, id: &Uuid) -> Kind {
    match world.groups.sessions.get(id) {
        Some(s) if s.group => Kind::Group,
        Some(_) => Kind::Conference,
        None if world.groups.is_member(id) => Kind::Group,
        None => Kind::Private,
    }
}

/// A section of the column: a contact set whose members' conversations
/// are shown apart (an index in `ContactSets::chat_sections`, #1104), then
/// the kinds. A conversation is moved only within its section.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Section {
    Set(usize),
    Kind(Kind),
}

impl Section {
    /// The kind of the conversations it holds.
    fn kind(self) -> Kind {
        match self {
            Section::Set(_) => Kind::Private,
            Section::Kind(k) => k,
        }
    }
}

/// The section of a conversation: a private one with a member of a set
/// shown apart goes to the highest-priority such set.
pub(super) fn section(world: &World, id: &Uuid) -> Section {
    match kind(world, id) {
        Kind::Private => world
            .contact_sets
            .chat_section(id)
            .map_or(Section::Kind(Kind::Private), Section::Set),
        k => Section::Kind(k),
    }
}

/// The sections from top to bottom: the sets shown apart (highest
/// priority first), the private messages, the groups, the conferences; the
/// kinds in the order of Preferences › Chat when the tabs are ordered by
/// kind (`conversation_options::section_kinds`).
fn sections(world: &World) -> impl Iterator<Item = Section> {
    let kinds = super::conversation_options::section_kinds(&super::conversation_options::current());
    (0..world.contact_sets.chat_sections().len())
        .map(Section::Set)
        .chain(kinds.map(Section::Kind))
}

/// The insignia of a group conversation's group: our membership's, else
/// the group profile the viewer last received (a group we are not in);
/// None when it has none, the `users-group` glyph then.
pub(crate) fn group_insignia(world: &World, id: &Uuid) -> Option<Uuid> {
    let set = |i: Uuid| (!i.is_nil()).then_some(i);
    world
        .groups
        .group(id)
        .and_then(|g| set(g.insignia))
        .or_else(|| world.search.groups.get(id).and_then(|g| set(g.insignia)))
}

/// A group's picture over the square `rect`: its insignia cropped square on
/// the theme's radius, else the `users-group` glyph (of side `glyph`) on a
/// raised square, as People › Groups draws it.
pub(crate) fn paint_group_picture(ui: &egui::Ui, p: &Palette, rect: egui::Rect, insignia: Option<&egui::TextureHandle>, glyph: f32) {
    match insignia {
        Some(t) => crate::ui::widgets::square_picture(ui, rect, t),
        None => {
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
            super::thread::paint_icon(
                ui.painter(),
                "users-group",
                egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(glyph)),
                p.muted,
            );
        }
    }
}

/// The id of a control of the workspace by its name ("panel-mic",
/// "head-call"…): the same every frame, for the tests to reach it; each
/// window of its own has its own (`popout::window`).
pub(super) fn control_id(name: &str) -> egui::Id {
    egui::Id::unique(("conv_control", name, super::popout::window()))
}

/// The id of the column's search field.
pub(super) fn search_id() -> egui::Id {
    egui::Id::unique("conv_column_search")
}

/// The search field of the column (the mockup's `.search`): a filled
/// box with its magnifier, no outline.
fn search_box(ui: &mut egui::Ui, p: &Palette, text: &mut String, width: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, SEARCH_H), egui::Sense::hover());
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.field);
    let glass = egui::Rect::from_center_size(egui::pos2(rect.left() + 15.0, rect.center().y), egui::Vec2::splat(13.0));
    super::thread::paint_icon(ui.painter(), "search-filled", glass, p.muted_dim);
    let field = egui::Rect::from_min_max(
        egui::pos2(glass.right() + 6.0, rect.top()),
        egui::pos2(rect.right() - 6.0, rect.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(field)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let margin = crate::ui::widgets::field_text_margin(ui.ctx(), &egui::FontId::proportional(12.0));
    crate::ui::widgets::search_text_edit_with_margin(&mut child, p, text, margin, |edit| {
        edit.id(search_id())
            .hint_text(
                RichText::new(aurora_i18n::tr!("ui-chat-search-or-start"))
                    .size(12.0)
                    .color(p.muted_dim),
            )
            .font(egui::FontId::proportional(12.0))
            .frame(egui::Frame::NONE)
            .desired_width(field.width())
    });
}

/// Height of the search field, and the side of the button beside it.
const SEARCH_H: f32 = 30.0;

/// The one button that starts a conversation, beside the search field (the
/// sections lost their "+" with the empty ones, the human's choice of
/// 2026-10-16): a private message or a conference (the resident picker),
/// or the chat of one of our groups.
fn new_conversation(ui: &mut egui::Ui, p: &Palette, world: &World, st: &mut ChatUi, actions: &mut Vec<ConvAction>) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(SEARCH_H), egui::Sense::hover());
    let resp = ui.interact(rect, control_id("new-conversation"), egui::Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let face = if resp.hovered() || open { p.raised } else { p.field };
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, face);
    super::thread::paint_icon(
        ui.painter(),
        "plus",
        egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(15.0)),
        if resp.hovered() || open { p.ink } else { p.muted },
    );
    let resp = resp.on_hover_text(aurora_i18n::tr!("ui-chat-new-conversation"));
    if std::mem::take(&mut st.demo_new_menu) {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
    }
    crate::ui::menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        if crate::ui::menu::item(ui, p, "message-circle-filled", aurora_i18n::tr!("ui-chat-start-private")) {
            st.start_picker(super::Start::Im);
        }
        crate::ui::menu::submenu(ui, p, "users-group", aurora_i18n::tr!("ui-chat-start-group"), true, |ui| {
            let groups = world.groups.sorted();
            if groups.is_empty() {
                crate::ui::menu::info(ui, p, "info-circle-filled", aurora_i18n::tr!("ui-chat-no-groups"));
            } else {
                let room = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 12.0).max(120.0);
                crate::ui::scroll_area::ScrollArea::vertical().max_height(room).show(ui, |ui| {
                    for g in groups {
                        if crate::ui::menu::item(ui, p, "users-group", &g.name) {
                            actions.push(ConvAction::StartGroupChat(g.id));
                        }
                    }
                });
            }
        });
        if crate::ui::menu::item(ui, p, "users", aurora_i18n::tr!("ui-chat-start-conference")) {
            st.start_picker(super::Start::Conference);
        }
    });
}

/// What an entry of the column is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Pinned {
    Contacts,
    Local,
    Conversation(Uuid),
}

/// The id of an entry of the column (its close button: `.with("close")`).
pub(super) fn entry_id(entry: Pinned) -> egui::Id {
    egui::Id::unique(("conversation_entry", entry))
}

/// The picture of an entry.
pub(super) enum Icon<'a> {
    /// A resident: their picture and status, and whether they type to us.
    Avatar(Option<&'a egui::TextureHandle>, presence::Status, bool),
    /// A group: its insignia, once loaded (none: the group glyph).
    Group(Option<&'a egui::TextureHandle>),
    /// A Tabler icon on a tinted square (nearby chat, Contacts, a conference).
    Glyph(&'static str, Color32),
}

struct Entry<'a> {
    icon: Icon<'a>,
    name_color: Option<Color32>,
    name: &'a str,
    sub: Option<String>,
    sub_icon: Option<(&'static str, Color32)>,
    current: bool,
    unread: usize,
    /// The tooltip of its close button (none: it cannot be closed).
    close: Option<&'a str>,
    /// A call rings there: the picture pulses.
    ringing: bool,
    /// A call is in progress there: the speaker at its right.
    in_call: bool,
    /// The violet wash of a conversation with news (`flash.rs`), 0 for none.
    flash: f32,
    /// The conversation is in its own window (`popout.rs`): a mark where
    /// the unread count goes.
    popped: bool,
    /// How far from its place in the list it is drawn: it slides there
    /// while another is dragged, and glides in once dropped
    /// (`reorder::State::slide`). Its place keeps the clicks.
    offset: egui::Vec2,
}

struct Picked {
    resp: egui::Response,
    close: bool,
}

/// What the Contacts entry's second line says: the friends online (the tab
/// shows People's friends), our groups (its Groups pill) or what the
/// contact list holds.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ContactsSub {
    Friends,
    Groups,
    Lists,
}

/// The column (or rail). `height`: what the window gives it. Returns true
/// when the docked Contacts entry was clicked, even if already selected.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    pics: &HashMap<Uuid, egui::TextureHandle>,
    // textures by id (the groups' insignias)
    images: &HashMap<Uuid, egui::TextureHandle>,
    // the previews' colour emoji (the last message under an entry's name)
    emoji: &mut crate::ui::emoji::Emoji,
    world: &World,
    st: &mut ChatUi,
    actions: &mut Vec<ConvAction>,
    show_contacts_tab: bool,
    contacts_sub: ContactsSub,
    docked: bool,
    rail: bool,
    // the slim list (`SLIM_WIDTH`)
    slim: bool,
    // the window is narrow enough for the rail (`rail`: what is drawn)
    narrow: bool,
    // RAIL, WIDTH or SLIM_WIDTH, or on its way from one to the other
    width: f32,
    height: f32,
) -> bool {
    let (column, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let mut contacts_clicked = false;
    let look = Look::of(rail, slim);
    // the mockup's `.side`: the bar's colour at 75 %, a hairline at its
    // right, its bottom left corner the window's
    let corner = ui.visuals().window_corner_radius;
    let radius = egui::CornerRadius {
        sw: corner.sw,
        ..egui::CornerRadius::ZERO
    };
    ui.painter().rect_filled(column, radius, p.bar.gamma_multiply(0.75));
    ui.painter().vline(
        column.right() - 0.5,
        column.y_range(),
        egui::Stroke::new(1.0, p.ink.gamma_multiply(0.04)),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(column.shrink2(egui::vec2(6.0, 0.0)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    // (while its width eases, nothing spills over the messages)
    child.set_clip_rect(column.intersect(child.clip_rect()));
    let ui = &mut child;
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.add_space(8.0);
    let row = egui::vec2(ui.available_width(), SEARCH_H);
    if rail {
        // the rail's head: its button alone, over the pictures
        let (row, _) = ui.allocate_exact_size(row, egui::Sense::hover());
        column_toggle(
            ui,
            p,
            st,
            actions,
            egui::Rect::from_center_size(row.center(), egui::Vec2::splat(SEARCH_H)),
            narrow,
            slim,
        );
    } else {
        ui.allocate_ui_with_layout(row, egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (button, _) = ui.allocate_exact_size(egui::Vec2::splat(SEARCH_H), egui::Sense::hover());
            column_toggle(ui, p, st, actions, button, narrow, slim);
            let width = (ui.available_width() - SEARCH_H - 4.0).max(40.0);
            search_box(ui, p, &mut st.side_filter, width);
            new_conversation(ui, p, world, st, actions);
        });
    }
    ui.add_space(4.0);
    let filter = st.side_search().to_lowercase();
    let matches = |name: &str| filter.is_empty() || name.to_lowercase().contains(&filter);
    let voice = voice_panel_wanted(world, st);
    let room = column.bottom() - ui.cursor().top();
    let list_h = (room - if voice { voice_panel_h(rail) + VOICE_PANEL_GAP } else { 0.0 } - LIST_FOOT).max(look.entry_h(ui).0);
    // the list's top to the bottom of its second entry, as this frame lays
    // it out (headings and spacing included); the scroll offset moves both
    let mut two = TwoEntries::default();
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("conversation_column")
        .max_height(list_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            two.top = ui.cursor().top();
            // Contacts and the nearby chat, pinned
            if show_contacts_tab && docked && matches(aurora_i18n::tr!("common-contacts")) {
                let e = Entry {
                    icon: Icon::Glyph("users", p.violet_pale),
                    name_color: None,
                    name: aurora_i18n::tr!("common-contacts"),
                    sub: Some(match contacts_sub {
                        ContactsSub::Friends => aurora_i18n::tr!(
                            "ui-chat-contacts-friends-sub",
                            online = world.social.friends.iter().filter(|f| f.online).count() as i64
                        ),
                        ContactsSub::Groups => aurora_i18n::tr!("ui-chat-contacts-groups-sub", count = world.groups.groups.len() as i64),
                        ContactsSub::Lists => aurora_i18n::tr!("ui-chat-contacts-sub").to_owned(),
                    }),
                    sub_icon: None,
                    current: st.contacts,
                    unread: 0,
                    close: None,
                    ringing: false,
                    in_call: false,
                    flash: 0.0,
                    popped: false,
                    offset: egui::Vec2::ZERO,
                };
                let picked = entry(ui, p, emoji, &e, look, st.unread_mark, entry_id(Pinned::Contacts));
                two.note(picked.resp.rect);
                if picked.resp.clicked() {
                    contacts_clicked = true;
                    st.contacts = true;
                    st.show_profile = false;
                }
            }
            let local = aurora_i18n::tr!("common-nearby-chat");
            if !st.popped.contains(None) && matches(local) {
                let shown = st.selected.is_none() && !st.contacts;
                let e = Entry {
                    icon: Icon::Glyph("map-pin-filled", p.teal),
                    name: local,
                    name_color: None,
                    sub: Some(local_sub(world, st)),
                    sub_icon: None,
                    current: shown,
                    unread: if shown { 0 } else { world.chat_badge },
                    close: None,
                    ringing: false,
                    in_call: false,
                    flash: 0.0,
                    popped: false,
                    offset: egui::Vec2::ZERO,
                };
                let picked = entry(ui, p, emoji, &e, look, st.unread_mark, entry_id(Pinned::Local));
                two.note(picked.resp.rect);
                super::conv_menu::demo_mark(ui.ctx(), world, st, None, picked.resp.rect);
                super::conv_menu::attach(&picked.resp, p, world, actions, None);
                st.reorder.local_row(&picked.resp);
                if st.reorder.dragging(None) {
                    ghost(ui.ctx(), p, emoji, st, e, look, Pinned::Local);
                }
                if picked.resp.clicked() {
                    st.select_tab(None);
                }
            }
            let reveal = st.reveal;
            let now = ui.input(|i| i.time);
            st.flashes.begin(now);
            let sessions = st.reorder.sessions(world);
            for section in sections(world) {
                let kind = section.kind();
                let ids: Vec<(Uuid, usize)> = sessions
                    .iter()
                    .copied()
                    .filter(|(id, _)| !st.popped.contains(Some(*id)) && self::section(world, id) == section)
                    .collect();
                let titled: Vec<(Uuid, usize, String)> = ids
                    .into_iter()
                    .map(|(id, unread)| (id, unread, entry_name(world, &id, kind)))
                    .filter(|(_, _, name)| matches(name))
                    .collect();
                // a section without a conversation is not drawn at all: no
                // head, no space (the human's choice of 2026-10-16)
                if titled.is_empty() {
                    continue;
                }
                section_head(ui, p, world, section, rail);
                for (id, unread, name) in titled {
                    if kind == Kind::Private {
                        st.wanted_pics.insert(id);
                    }
                    let current = st.selected == Some(id) && !st.contacts;
                    let status = presence::of(world, &id);
                    let insignia = if kind == Kind::Group { group_insignia(world, &id) } else { None };
                    if let Some(i) = insignia {
                        st.wanted_images.insert(i);
                    }
                    let icon = match kind {
                        Kind::Private => Icon::Avatar(pics.get(&id), status, world.social.is_typing(&id)),
                        Kind::Group => Icon::Group(insignia.and_then(|i| images.get(&i))),
                        Kind::Conference => Icon::Glyph("users", p.muted),
                    };
                    let (sub, sub_icon) = sub_line(p, world, id, kind, status);
                    let sub_icon = sub_icon.filter(|_| {
                        st.conversation_voice_indicator
                            || (world.call_of(&id).is_none() && world.call_launched(&id).is_none() && world.calls.invite_for(&id).is_none())
                    });
                    let unread = if current { 0 } else { unread };
                    let (flash, moving) = match st.unread_mark {
                        UnreadMark::Tick => st.flashes.wash(id, unread, now, st.flash_unread),
                        UnreadMark::Pulse | UnreadMark::Glow => {
                            st.flashes.unread_mark(id, unread, now, st.flash_unread, st.thumbnails.still())
                        }
                    };
                    if moving {
                        ui.ctx().request_repaint();
                    }
                    let e = Entry {
                        icon,
                        name_color: if kind == Kind::Private {
                            world.rlva_contact_appearance(&id).ui_name.map(crate::ui::colors::set_color)
                        } else {
                            None
                        },
                        name: &name,
                        sub: Some(sub),
                        sub_icon,
                        current,
                        unread,
                        close: Some(close_tip(world, &id)),
                        ringing: world.calls.invite_for(&id).is_some(),
                        in_call: st.conversation_voice_indicator && (world.call_of(&id).is_some() || world.call_launched(&id).is_some()),
                        flash,
                        popped: false,
                        offset: egui::Vec2::ZERO,
                    };
                    let e = Entry {
                        offset: st.reorder.slide(ui, id),
                        ..e
                    };
                    let eid = entry_id(Pinned::Conversation(id));
                    let picked = st.reorder.draw(ui, p, id, e.offset, Some(p.bar), |ui| {
                        let picked = entry(ui, p, emoji, &e, look, st.unread_mark, eid);
                        let place = picked.resp.rect;
                        (picked, place)
                    });
                    two.note(picked.resp.rect);
                    if reveal == Some(id) {
                        picked.resp.scroll_to_me(None);
                        st.reveal = None;
                    }
                    super::conv_menu::demo_mark(ui.ctx(), world, st, Some(id), picked.resp.rect);
                    super::conv_menu::attach(&picked.resp, p, world, actions, Some(id));
                    st.reorder.row(world, id, &picked.resp);
                    if st.reorder.dragging(Some(id)) {
                        ghost(ui.ctx(), p, emoji, st, e, look, Pinned::Conversation(id));
                    }
                    if picked.close {
                        actions.push(ConvAction::Close(id));
                    } else if picked.resp.clicked() {
                        st.reveal = None;
                        st.select_tab(Some(id));
                    }
                }
            }
            if let Some(out) = st.reorder.finish(ui, p, st.demo_reorder) {
                actions.push(ConvAction::PopOutAt(out.conversation, out.pos));
            }
            // the search starts new conversations: friends without one, and
            // the resident search
            if !filter.is_empty() && !rail {
                let mut friends: Vec<(Uuid, String)> = world
                    .social
                    .friends
                    .iter()
                    .filter(|f| !world.social.has_session(&f.id))
                    .map(|f| (f.id, world.social.name_in(NameScope::Roster, &f.id)))
                    .filter(|(_, n)| n.to_lowercase().contains(&filter))
                    .collect();
                friends.sort_by_key(|(_, n)| crate::natural_order::key(n));
                if !friends.is_empty() {
                    plain_head(ui, p, aurora_i18n::tr!("ui-chat-section-start-with"));
                    for (id, name) in friends.into_iter().take(8) {
                        st.wanted_pics.insert(id);
                        let e = Entry {
                            icon: Icon::Avatar(pics.get(&id), presence::of(world, &id), false),
                            name_color: world.rlva_contact_appearance(&id).ui_name.map(crate::ui::colors::set_color),
                            name: &name,
                            sub: Some(aurora_i18n::tr!("ui-chat-start-im").to_owned()),
                            sub_icon: Some(("message-circle-filled", p.muted_dim)),
                            current: false,
                            unread: 0,
                            close: None,
                            ringing: false,
                            in_call: false,
                            flash: 0.0,
                            popped: false,
                            offset: egui::Vec2::ZERO,
                        };
                        let picked = entry(ui, p, emoji, &e, look, st.unread_mark, egui::Id::unique(("conversation_start", id)));
                        two.note(picked.resp.rect);
                        if picked.resp.clicked() {
                            st.side_filter.clear();
                            actions.push(ConvAction::OpenIm(id));
                        }
                    }
                }
                let e = Entry {
                    icon: Icon::Glyph("search-filled", p.muted),
                    name: aurora_i18n::tr!("ui-chat-find-resident"),
                    name_color: None,
                    sub: Some(st.side_filter.trim().to_owned()),
                    sub_icon: None,
                    current: false,
                    unread: 0,
                    close: None,
                    ringing: false,
                    in_call: false,
                    flash: 0.0,
                    popped: false,
                    offset: egui::Vec2::ZERO,
                };
                let picked = entry(ui, p, emoji, &e, look, st.unread_mark, egui::Id::unique("conversation_find"));
                two.note(picked.resp.rect);
                if picked.resp.clicked() {
                    st.start_picker(super::Start::Im);
                }
            }
        });
    if voice {
        voice_panel(ui, p, world, st, actions, rail);
    }
    // while a call is on, the window's least height keeps two whole entries
    // above its panel, shown or not (the call's own conversation hides it),
    // so that the window does not jump with the conversation picked; without
    // a call it keeps its own (`ui/chat.rs`)
    st.column_short = world.calls.active.is_some().then(|| {
        let two = two.height().unwrap_or_else(|| {
            // fewer than two entries: two of them and their spacing
            2.0 * look.entry_h(ui).0 + ui.spacing().item_spacing.y
        });
        least_column_short(room, two, voice_panel_h(rail))
    });
    contacts_clicked
}

/// The margin under the list, above the window's bottom or the call panel.
const LIST_FOOT: f32 = 6.0;

/// The grey pulse behind an unread entry: its ink at the top of a rise,
/// and at rest until the conversation is read, with no edge, which reads
/// as a box round the entry.
const PULSE_PEAK: f32 = 0.24;
pub(super) const PULSE_REST: f32 = 0.12;
/// The grey glow round an unread entry's picture: its ink at rest, and at
/// the top of a rise (kept low, the glow being wide).
const GLOW_REST: f32 = 0.31;
const GLOW_PEAK: f32 = 0.7;
/// How far the glow reaches past the picture before it fades, in points:
/// wide enough to be seen at rest.
const GLOW_SPREAD: u8 = 4;

/// The pulse's or the glow's ink for a mark's strength (`Flashes::unread_mark`),
/// from its `rest` to its `peak` as the mark rises: the whole way, so that
/// it breathes with no flat stretch at the bottom of a rise.
fn mark_ink(grey: f32, rest: f32, peak: f32) -> f32 {
    use super::flash::{MARK_PEAK, MARK_REST};
    let rise = ((grey - MARK_REST) / (MARK_PEAK - MARK_REST)).clamp(0.0, 1.0);
    rest + (peak - rest) * rise
}

/// AURORA_DEMO_UNREAD_MARK=tick|pulse|glow: how the column marks an
/// unread conversation for the run, the settings left alone.
pub(crate) fn demo_unread_mark() -> Option<UnreadMark> {
    match std::env::var("AURORA_DEMO_UNREAD_MARK").ok()?.as_str() {
        "tick" => Some(UnreadMark::Tick),
        "pulse" => Some(UnreadMark::Pulse),
        "glow" => Some(UnreadMark::Glow),
        _ => None,
    }
}

/// How much taller the column must be for its list to hold two whole
/// entries (`two`, as laid out) above a call's panel (`panel`, without its
/// gap): negative, to spare. The list's height is `room` less the panel,
/// its gap and the margin under the list, as `show` lays it out.
pub(super) fn least_column_short(room: f32, two: f32, panel: f32) -> f32 {
    two + panel + VOICE_PANEL_GAP + LIST_FOOT - room
}

/// Where the list's second entry ends below its top, noted as `show` lays
/// the entries out: a counter on the stack, nothing kept between frames.
#[derive(Clone, Copy, Debug, Default)]
struct TwoEntries {
    top: f32,
    drawn: u32,
    bottom: f32,
}

impl TwoEntries {
    fn note(&mut self, rect: egui::Rect) {
        if self.drawn < 2 {
            self.drawn += 1;
            self.bottom = rect.bottom();
        }
    }

    fn height(self) -> Option<f32> {
        (self.drawn >= 2).then_some(self.bottom - self.top)
    }
}

/// The button that collapses and expands the column, in its head: first in
/// the row of the search field and the "new conversation" button, alone at
/// the top of the rail, so the list loses no height
/// (`workspace::ColumnChoice`). An Aurora addition: the Legacy Viewer's
/// window has tabs and no such list. The nearest is the unregistered
/// LLFloaterIMContainer (indra/newview/llfloaterimcontainer.cpp):
/// onExpandCollapseButtonClicked, ConversationsListPaneCollapsed.
/// At the left of both heads, it stays under the pointer that used it. It
/// looks like the "new conversation" button beside it: lit, as that one
/// while its menu is open, while the column is what a click asked
/// (`ColumnChoice::by_hand`), plain while it follows the window, greyed out
/// in a window too narrow for the column (`workspace::OPEN_FROM`). The rail
/// ignores a search and keeps its text for the column (`ChatUi::side_search`).
fn column_toggle(
    ui: &mut egui::Ui,
    p: &Palette,
    st: &mut ChatUi,
    actions: &mut Vec<ConvAction>,
    rect: egui::Rect,
    narrow: bool,
    slim: bool,
) {
    let rail = st.column.rail(narrow);
    let fits = st.layout_width.is_some_and(|w| w >= super::workspace::open_from(slim));
    let off = rail && !fits;
    let (icon, tip) = if off {
        ("layout-sidebar-left-expand-filled", aurora_i18n::tr!("ui-chat-column-no-room"))
    } else if rail {
        ("layout-sidebar-left-expand-filled", aurora_i18n::tr!("ui-chat-column-expand"))
    } else {
        ("layout-sidebar-left-collapse-filled", aurora_i18n::tr!("ui-chat-column-collapse"))
    };
    let sense = if off { egui::Sense::hover() } else { egui::Sense::click() };
    let resp = ui.interact(rect, control_id("column-toggle"), sense);
    let lit = !off && (resp.hovered() || st.column.by_hand());
    ui.painter().rect_filled(
        rect,
        ui.visuals().widgets.inactive.corner_radius,
        if lit { p.raised } else { p.field },
    );
    super::thread::paint_icon(
        ui.painter(),
        icon,
        egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(15.0)),
        if off {
            p.muted_dim
        } else if lit {
            p.ink
        } else {
            p.muted
        },
    );
    if resp.on_hover_text(tip).clicked() {
        let was = st.column.collapsed;
        st.column = st.column.toggled(narrow);
        if st.column.collapsed != was {
            actions.push(ConvAction::ColumnCollapsed(st.column.collapsed));
        }
    }
}

/// What the nearby chat's entry says: who can hear us, and its last line.
fn local_sub(world: &World, st: &ChatUi) -> String {
    if let Some(t) = super::typing::text(&st.nearby_typing_names(world)) {
        return t;
    }
    let near = aurora_i18n::tr!("ui-chat-in-earshot", n = st.nearby_count);
    // (never a blocked resident's line)
    match world.chat.iter().rev().find(|l| !l.kind.is_notice() && !l.blocked) {
        Some(l) => format!("{near} · {}", preview(world, NameScope::World, l, true)),
        None => near,
    }
}

/// The last message of a conversation in a few words: "Name: text", ours
/// "You: text", an emote as it reads, an answer without what it quotes; its
/// links by their labels, as in the conversation (#947), the entry eliding
/// the result.
fn preview(world: &World, scope: NameScope, line: &crate::world::ChatLine, named: bool) -> String {
    let own = world.own_name();
    let name = super::sender_name(world, &own, line);
    let (text, _) = super::line_body(line, &name);
    let text = super::quote::answer(line.kind, &text);
    let text = super::resolved_text_in(world, line.wording(scope), &text);
    let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let emote = line.text.starts_with("/me ") || line.text.starts_with("/me'");
    if emote || line.kind.is_notice() {
        text
    } else if line.kind.is_own() {
        aurora_i18n::tr!("ui-chat-preview-you", text = text.as_str()).to_owned()
    } else if named && let Some(first) = name.split_whitespace().next() {
        format!("{first} : {text}")
    } else {
        text
    }
}

/// What an entry says under its name, by priority: a call, someone typing,
/// a status that is not online (residents), the last message.
fn sub_line(p: &Palette, world: &World, id: Uuid, kind: Kind, status: presence::Status) -> (String, Option<(&'static str, Color32)>) {
    if let Some(invite) = world.calls.invite_for(&id) {
        let text = if invite.invite.p2p {
            aurora_i18n::tr!("ui-chat-sub-calls-you")
        } else {
            aurora_i18n::tr!("ui-chat-sub-call-started")
        };
        return (text.to_owned(), Some(("phone-filled", p.success)));
    }
    if let Some(call) = world.call_of(&id) {
        let secs = call.connected_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let time = super::call::duration(secs);
        let text = aurora_i18n::tr!("ui-chat-sub-in-call", time = time.as_str());
        return (text.to_owned(), Some(("volume", p.success)));
    }
    if world.call_launched(&id).is_some() {
        return (aurora_i18n::tr!("ui-chat-sub-call-ongoing").to_owned(), Some(("volume", p.success)));
    }
    if kind == Kind::Private && world.social.is_typing(&id) {
        return (aurora_i18n::tr!("ui-chat-sub-typing").to_owned(), None);
    }
    let last = world
        .social
        .ims
        .iter()
        .find(|s| s.other == id)
        .and_then(|s| s.lines.iter().rev().find(|l| !l.kind.is_card()));
    let last = last
        .map(|l| preview(world, NameScope::Roster, l, kind != Kind::Private))
        .unwrap_or_default();
    if kind == Kind::Private && matches!(status, presence::Status::Away | presence::Status::Busy | presence::Status::Offline) {
        let label = status.label();
        return (
            if last.is_empty() {
                label.to_owned()
            } else {
                format!("{label} · {last}")
            },
            None,
        );
    }
    if last.is_empty() && kind != Kind::Private {
        let n = world.groups.sessions.get(&id).map(|s| s.participants.len()).unwrap_or(0);
        return (aurora_i18n::tr!("ui-chat-head-participants", n = n), None);
    }
    (last, None)
}

/// The title of a section: small capitals in semi-bold.
fn section_title(ui: &egui::Ui, p: &Palette, title: &str) -> RichText {
    RichText::new(title.ui_upper())
        .font(egui::FontId::new(10.5, crate::ui::fonts::semibold(ui.ctx())))
        .color(p.muted_dim)
}

/// The name of an entry: a resident's display name, else the session's
/// title (a group, a conference, a name not known yet).
/// The conversations of the column from top to bottom, as `show` lists
/// them (None: the nearby chat): those the search leaves, the sets shown
/// apart, the private messages, then the groups and the conferences.
pub(super) fn tab_order(world: &World, st: &ChatUi) -> Vec<Option<Uuid>> {
    let filter = st.side_search().to_lowercase();
    let matches = |name: &str| filter.is_empty() || name.to_lowercase().contains(&filter);
    let sessions = st.reorder.sessions(world);
    let mut order: Vec<Option<Uuid>> = Vec::new();
    if matches(aurora_i18n::tr!("common-nearby-chat")) {
        order.push(None);
    }
    for section in sections(world) {
        order.extend(
            sessions
                .iter()
                .filter(|(id, _)| self::section(world, id) == section && matches(&entry_name(world, id, section.kind())))
                .map(|(id, _)| Some(*id)),
        );
    }
    order
}

pub(super) fn entry_name(world: &World, id: &Uuid, kind: Kind) -> String {
    let names = &world.social.avatar_names;
    if kind == Kind::Private
        && let Some(name) = names.get_in(NameScope::Roster, id)
    {
        // FSIMTabNameFormat (Preferences › Chat), the display name by default
        let format = super::conversation_options::current().tab_names;
        return super::conversation_options::tab_name(name, &names.options, format);
    }
    world.session_title(id)
}

/// The name on a conversation's tab or window: `entry_name` for its kind.
pub(super) fn tab_title(world: &World, id: &Uuid) -> String {
    entry_name(world, id, kind(world, id))
}

/// The head of a section (a conversation is started from the button beside
/// the search field, `new_conversation`); a set's is its name after its
/// colour's dot, as its pill in People › Contact sets.
fn section_head(ui: &mut egui::Ui, p: &Palette, world: &World, section: Section, rail: bool) {
    if rail {
        ui.add_space(6.0);
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().hline(
            r.center().x - 12.0..=r.center().x + 12.0,
            r.center().y,
            egui::Stroke::new(1.0, p.raised),
        );
        ui.add_space(4.0);
        return;
    }
    let title = match section {
        Section::Set(i) => {
            let name = world.contact_sets.chat_sections().get(i).map_or("", String::as_str);
            let set = world.contact_sets.set(name);
            let icon = set.and_then(|s| s.visuals.icon).and_then(|i| ICONS.get(i).copied());
            let color = set.map_or(p.muted, |s| match icon {
                Some(_) => crate::ui::colors::set_color(s.color),
                None => crate::ui::contacts::color32(s.color),
            });
            set_head(ui, p, name, icon, color);
            return;
        }
        Section::Kind(Kind::Private) => aurora_i18n::tr!("ui-chat-section-private"),
        Section::Kind(Kind::Group) => aurora_i18n::tr!("ui-chat-section-groups"),
        Section::Kind(Kind::Conference) => aurora_i18n::tr!("ui-chat-section-conferences"),
    };
    plain_head(ui, p, title);
}

/// The head of a contact set's section: `plain_head` after the set's
/// symbol in its colour, or its colour's dot when it has none.
fn set_head(ui: &mut egui::Ui, p: &Palette, name: &str, icon: Option<&str>, color: Color32) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.add_space(1.0);
        match icon {
            Some(icon) => {
                let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(11.0), egui::Sense::hover());
                super::thread::paint_icon(ui.painter(), icon, r, color);
            }
            None => {
                let (dot, _) = ui.allocate_exact_size(egui::Vec2::splat(7.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5, color);
            }
        }
        ui.add(crate::ui::widgets::elided_label(
            ui,
            section_title(ui, p, name),
            ui.available_width() - 6.0,
        ));
    });
    ui.add_space(2.0);
}

fn plain_head(ui: &mut egui::Ui, p: &Palette, title: &str) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.label(section_title(ui, p, title));
    });
    ui.add_space(2.0);
}

/// The entry being dragged, under the pointer, as the conversation shown:
/// its picture alone in the rail, and the mark of a window of its own
/// while a drop pops it out there (`reorder::Ghost`).
fn ghost(ctx: &egui::Context, p: &Palette, emoji: &mut crate::ui::emoji::Emoji, st: &ChatUi, e: Entry, look: Look, pinned: Pinned) {
    let Some(g) = st.reorder.ghost(ctx) else { return };
    let e = Entry {
        current: true,
        unread: 0,
        close: None,
        flash: 0.0,
        popped: g.out,
        offset: egui::Vec2::ZERO,
        ..e
    };
    crate::ui::widgets::drag_ghost(ctx, p, "conversation_drag_ghost", g.pos, |ui| {
        ui.set_width(g.size.x);
        // the column's colour under it, which the entry's own face washes
        let face = egui::Rect::from_min_size(ui.cursor().min, g.size);
        ui.painter().rect_filled(face, ui.visuals().window_corner_radius, p.bar);
        entry(ui, p, emoji, &e, look, st.unread_mark, entry_id(pinned).with("ghost"));
    });
}

/// One entry of the column (or of the rail: its picture alone, the name
/// in its tooltip; or of the slim column: its name alone, no second line).
fn entry(
    ui: &mut egui::Ui,
    p: &Palette,
    emoji: &mut crate::ui::emoji::Emoji,
    e: &Entry,
    look: Look,
    mark: UnreadMark,
    id: egui::Id,
) -> Picked {
    let width = ui.available_width();
    let rail = look == Look::Rail;
    let (entry_h, gap) = look.entry_h(ui);
    let (side, glyph) = look.pic();
    let (place, _) = ui.allocate_exact_size(egui::vec2(width, entry_h), egui::Sense::hover());
    // a conversation's entry drags, to its place or out of the window; the
    // nearby chat's, pinned, out of the window (#910)
    let sense = if e.close.is_some() || id == entry_id(Pinned::Local) {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::click()
    };
    let resp = ui.interact(place, id, sense);
    crate::ui::sound_cues::click_sound(&resp, Some(crate::ui_sound::UiSound::ClickRelease));
    crate::ui::widgets::reveal_search_selection(ui, &resp, e.current);
    let over = resp.hovered() || (e.close.is_some() && ui.rect_contains_pointer(place));
    // drawn where its slide puts it; its place keeps the pointer
    let rect = place.translate(e.offset);
    let radius = ui.visuals().window_corner_radius;
    // the entry's face, opaque: the status dot is cut in it, and a
    // translucent cut let the picture and the crescent's disc through (#744)
    let mut face = p.bar;
    let mut wash = |color: Color32| {
        ui.painter().rect_filled(rect, radius, color);
        face = face.blend(color);
    };
    if e.current {
        wash(p.violet.gamma_multiply(0.22));
    } else if over {
        wash(p.raised.gamma_multiply(0.45));
    }
    let unread = e.unread > 0 && !e.current;
    // a pulse or a glow, grey, in place of the tick and the violet wash,
    // on the list's slow beat (`Flashes::unread_mark`); an entry with no flash of its own (the
    // nearby chat) wears its rest
    let grey = if unread && mark != UnreadMark::Tick {
        e.flash.max(super::flash::MARK_REST)
    } else {
        0.0
    };
    if e.flash > 0.0 && !e.current && mark == UnreadMark::Tick {
        wash(p.violet.gamma_multiply(e.flash));
    }
    if mark == UnreadMark::Pulse && grey > 0.0 {
        wash(p.ink.gamma_multiply(mark_ink(grey, PULSE_REST, PULSE_PEAK)));
    } else if unread && mark == UnreadMark::Tick {
        // the mark of an unread conversation, against the column's edge
        let tick = egui::Rect::from_min_size(egui::pos2(rect.left() - 6.0, rect.center().y - 4.0), egui::vec2(3.0, 8.0));
        ui.painter()
            .rect_filled(tick, crate::ui::widgets::inner_radius(ui.visuals()), p.ink);
    }
    let pic_x = if rail { rect.center().x - side * 0.5 } else { rect.left() + 6.0 };
    let pic = egui::Rect::from_min_size(egui::pos2(pic_x, rect.center().y - side * 0.5), egui::Vec2::splat(side));
    if mark == UnreadMark::Glow && grey > 0.0 {
        let glow = egui::Shadow {
            offset: [0, 0],
            blur: 10,
            spread: GLOW_SPREAD,
            color: p.ink.gamma_multiply(mark_ink(grey, GLOW_REST, GLOW_PEAK)),
        };
        ui.painter().add(glow.as_shape(pic, side * 0.5));
    }
    if e.ringing {
        let t = ui.input(|i| i.time) as f32;
        let pulse = (t * 3.0).sin().abs();
        ui.painter().circle_stroke(
            pic.center(),
            side * 0.5 + 2.0 + pulse * 3.0,
            egui::Stroke::new(2.0, p.success.gamma_multiply(1.0 - pulse * 0.7)),
        );
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    paint_picture(ui, p, &e.icon, e.name, pic, face, glyph);
    let tip_name = || e.name.to_owned();
    if rail {
        if e.unread > 0 {
            crate::ui::widgets::UnreadCount::new(e.unread, crate::ui::widgets::CountSize::List)
                .place(ui.ctx(), p, egui::pos2(pic.right() + 3.0, pic.top() - 1.0), egui::Align2::RIGHT_TOP)
                .paint(ui.painter());
        }
        let resp = resp.on_hover_text(tip_name());
        return Picked { resp, close: false };
    }
    // the right end: the close button under the pointer, else the speaker of
    // a call and the unread count
    let slot = egui::Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.center().y), egui::Vec2::splat(18.0));
    let mut right = rect.right() - 6.0;
    let mut close = false;
    let closable = e.close.is_some() && over;
    if let (Some(tip), true) = (e.close, closable) {
        let button = ui.interact(slot, resp.id.with("close"), egui::Sense::click());
        if button.hovered() {
            ui.painter()
                .rect_filled(slot, ui.visuals().widgets.inactive.corner_radius, p.raised);
        }
        super::thread::paint_icon(
            ui.painter(),
            "x",
            egui::Rect::from_center_size(slot.center(), egui::Vec2::splat(12.0)),
            if button.hovered() { p.ink } else { p.muted },
        );
        close = button.on_hover_text(tip).clicked();
        right = slot.left() - 2.0;
    } else {
        if e.unread > 0 {
            let count = crate::ui::widgets::UnreadCount::new(e.unread, crate::ui::widgets::CountSize::List).place(
                ui.ctx(),
                p,
                egui::pos2(rect.right() - 6.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
            );
            right = count.rect.left() - 4.0;
            count.paint(ui.painter());
        }
        if e.popped && e.unread == 0 {
            let r = egui::Rect::from_center_size(egui::pos2(rect.right() - 12.0, rect.center().y), egui::Vec2::splat(15.0));
            super::popout::paint_mark(ui, p, r);
            right = r.left() - 3.0;
        }
        if e.in_call {
            let r = egui::Rect::from_center_size(egui::pos2(right - 8.0, rect.center().y), egui::Vec2::splat(15.0));
            super::thread::paint_icon(ui.painter(), "volume", r, p.success);
            right = r.left() - 3.0;
        }
    }
    let x = pic.right() + if look == Look::OneLine { 7.0 } else { 9.0 };
    let bold = e.current || e.unread > 0;
    let name_color = if bold { p.ink } else { p.muted };
    let name_color = e.name_color.unwrap_or(name_color);
    let font = if bold {
        egui::FontId::new(13.0, crate::ui::fonts::semibold(ui.ctx()))
    } else {
        egui::FontId::proportional(13.0)
    };
    let sub = e.sub.as_ref().filter(|s| look == Look::TwoLines && !s.is_empty());
    let has_sub = sub.is_some();
    let name_y = if has_sub {
        rect.center().y - gap * 8.0 / LINE_GAP
    } else {
        rect.center().y
    };
    let sub_y = rect.center().y + gap * 9.0 / LINE_GAP;
    let cut = crate::ui::widgets::paint_elided(ui, e.name, egui::pos2(x, name_y), right - x, font, name_color);
    if let Some(sub) = sub {
        let mut sx = x;
        if let Some((icon, color)) = e.sub_icon {
            let r = egui::Rect::from_min_size(egui::pos2(sx, sub_y - 6.0), egui::Vec2::splat(11.0));
            super::thread::paint_icon(ui.painter(), icon, r, color);
            sx += 14.0;
        }
        emoji.elided_row(
            ui,
            sub,
            egui::FontId::proportional(11.0),
            p.muted_dim,
            egui::pos2(sx, sub_y),
            right - sx,
        );
    }
    let resp = if cut { resp.on_hover_text(tip_name()) } else { resp };
    Picked { resp, close }
}

/// The picture of an entry: a resident's with its status, or their typing
/// to us; a group's insignia, a glyph on a tinted square.
pub(super) fn paint_picture(ui: &egui::Ui, p: &Palette, icon: &Icon, name: &str, rect: egui::Rect, ring: Color32, glyph_side: f32) {
    let radius = ui.visuals().window_corner_radius;
    match icon {
        Icon::Avatar(pic, status, typing) => {
            crate::ui::widgets::avatar_disc(ui, p, rect, *pic, name, false);
            if *typing {
                paint_typing(ui, p, rect, ring);
            } else if *status != presence::Status::Unknown {
                presence::paint_dot(ui.painter(), p, rect, *status, ring);
            }
        }
        Icon::Group(insignia) => paint_group_picture(ui, p, rect, *insignia, glyph_side),
        Icon::Glyph(glyph, color) => {
            ui.painter().rect_filled(rect, radius, color.gamma_multiply(0.16));
            super::thread::paint_icon(
                ui.painter(),
                glyph,
                egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(glyph_side)),
                *color,
            );
        }
    }
}

/// A resident typing to us (#1233), over the bottom of their picture: the
/// name plates' three bouncing dots (`nameplate::typing_dot`) on a pill
/// ringed in `ring`, the surface under the picture, like the status dot it
/// stands in for (whoever types is online). An Aurora addition, the human's
/// choice: the Legacy Viewer says it in the conversation's tab only.
fn paint_typing(ui: &egui::Ui, p: &Palette, picture: egui::Rect, ring: Color32) {
    let w = picture.width();
    let size = egui::vec2(w * 0.78, (w * 0.42).max(8.0));
    let pill = egui::Rect::from_center_size(egui::pos2(picture.center().x, picture.bottom() - size.y * 0.3), size);
    let radius = ui.visuals().window_corner_radius;
    let painter = ui.painter();
    painter.rect_filled(pill.expand(1.5), radius, ring);
    painter.rect_filled(pill, radius, p.raised);
    // the plates' dots are 1.75 mockup pixels, 5.5 apart, on a 32 point
    // picture; never smaller than a point and a bit in a thumbnail
    let s = w / PIC;
    let (r, step) = ((1.75 * s).max(1.2), (5.5 * s).max(3.6));
    let now = ui.input(|i| i.time);
    for k in 0..3 {
        let (opacity, lift) = crate::ui::nameplate::typing_dot(now, k);
        let at = pill.center() + egui::vec2((k as f32 - 1.0) * step, lift * s);
        painter.circle_filled(at, r, p.ink.gamma_multiply(opacity));
    }
    ui.ctx().request_repaint();
}

/// The panel of a call at the bottom of the column, while another
/// conversation (or Contacts) is shown.
fn voice_panel_wanted(world: &World, st: &ChatUi) -> bool {
    world
        .calls
        .active
        .as_ref()
        .is_some_and(|c| st.contacts || st.selected != Some(c.conversation()))
}

/// Height of the call panel, its 8 px padding included (the mockup's
/// `.vpanel`): the title, the conversation and its time, then the 28 px
/// buttons; in the rail the three buttons stacked.
fn voice_panel_h(rail: bool) -> f32 {
    if rail {
        8.0 + 3.0 * VOICE_BUTTON_H + 2.0 * 4.0 + 8.0
    } else {
        // padding, the title row (its 14 px glyph) and 1 px, the
        // conversation and its time, the mockup's 6 px, the buttons, padding
        8.0 + 17.0 + 15.0 + 6.0 + VOICE_BUTTON_H + 8.0
    }
}

/// The call panel's buttons (the mockup's `.vpanel .rb`).
const VOICE_BUTTON_H: f32 = 28.0;

/// Room under the call panel, the same as under the conversation's field.
const VOICE_PANEL_GAP: f32 = 12.0;

fn voice_panel(ui: &mut egui::Ui, p: &Palette, world: &World, st: &mut ChatUi, actions: &mut Vec<ConvAction>, rail: bool) {
    let Some(call) = world.calls.active.as_ref() else {
        return;
    };
    let conversation = call.conversation();
    let bottom = ui.max_rect().bottom() - VOICE_PANEL_GAP;
    let rect = egui::Rect::from_min_max(
        egui::pos2(ui.max_rect().left(), bottom - voice_panel_h(rail)),
        egui::pos2(ui.max_rect().right(), bottom),
    );
    // the mockup's `.vpanel`: a darker card, 8 px inside
    ui.painter()
        .rect_filled(rect, ui.visuals().window_corner_radius, p.navy.gamma_multiply(0.6));
    ui.painter().rect_stroke(
        rect,
        ui.visuals().window_corner_radius,
        egui::Stroke::new(1.0, p.ink.gamma_multiply(0.05)),
        egui::StrokeKind::Inside,
    );
    // the text at the top of the card, the row of buttons 8 px from its
    // bottom, whatever the text's height (stacked in the rail)
    let inner = rect.shrink(8.0);
    let buttons_rect = if rail {
        inner
    } else {
        egui::Rect::from_min_max(egui::pos2(inner.left(), inner.bottom() - VOICE_BUTTON_H), inner.max)
    };
    if !rail {
        let mut text = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(inner.min, egui::pos2(inner.right(), buttons_rect.top())))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let ui = &mut text;
        // the mockup's two lines held together (1 px apart): no minimum
        // height of an interactive row for the title
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 1.0);
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal(|ui| {
            crate::ui::widgets::glyph(ui, "phone-filled", p.success, 14.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-chat-call-connected"))
                    .size(12.0)
                    .strong()
                    .color(p.success),
            );
        });
        let secs = call.connected_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let text = format!("{} · {}", world.session_title(&conversation), super::call::duration(secs));
        ui.add(crate::ui::widgets::elided_label(
            ui,
            RichText::new(text).size(11.0).color(p.muted),
            ui.available_width(),
        ));
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(buttons_rect));
    let ui = &mut child;
    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
    let layout = if rail {
        egui::Layout::top_down(egui::Align::Center)
    } else {
        egui::Layout::left_to_right(egui::Align::Center)
    };
    ui.with_layout(layout, |ui| {
        let w = if rail {
            ui.available_width()
        } else {
            (ui.available_width() - 12.0) / 3.0
        };
        let size = egui::vec2(w, VOICE_BUTTON_H);
        if let Some(on) = st.mic {
            let (icon, tip) = if on {
                ("microphone-filled", aurora_i18n::tr!("ui-call-mute"))
            } else {
                ("microphone-off", aurora_i18n::tr!("ui-call-unmute"))
            };
            if square_button(ui, p, "panel-mic", icon, tip, size, !on).clicked() {
                actions.push(ConvAction::ToggleMic);
            }
        }
        if square_button(
            ui,
            p,
            "panel-back",
            "message-circle-filled",
            aurora_i18n::tr!("ui-chat-back-to-call"),
            size,
            false,
        )
        .clicked()
        {
            st.select_tab(Some(conversation));
        }
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let resp = ui.interact(rect, control_id("panel-hang-up"), egui::Sense::click());
        ui.painter().rect_filled(
            rect,
            ui.visuals().widgets.inactive.corner_radius,
            if resp.hovered() { p.danger } else { p.danger_dim },
        );
        super::thread::paint_icon(
            ui.painter(),
            "phone-off",
            egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(15.0)),
            p.on_accent,
        );
        if resp.on_hover_text(aurora_i18n::tr!("ui-call-hang-up")).clicked() {
            actions.push(ConvAction::HangUp);
        }
    });
}

/// A small square button of an icon (`off`: the danger tint of a muted
/// microphone).
pub(super) fn square_button(
    ui: &mut egui::Ui,
    p: &Palette,
    name: &str,
    icon: &str,
    tip: &str,
    size: egui::Vec2,
    off: bool,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let resp = ui.interact(rect, control_id(name), egui::Sense::click());
    let face = match (off, resp.hovered()) {
        (true, _) => p.danger.gamma_multiply(0.2),
        (false, true) => p.raised.gamma_multiply(1.3),
        (false, false) => p.raised,
    };
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, face);
    super::thread::paint_icon(
        ui.painter(),
        icon,
        egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(15.0)),
        if off { p.danger } else { p.ink },
    );
    resp.on_hover_text(tip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pulse_and_the_glow_run_from_their_rest_to_their_peak() {
        use super::super::flash::{MARK_PEAK, MARK_REST};
        for (rest, peak) in [(PULSE_REST, PULSE_PEAK), (GLOW_REST, GLOW_PEAK)] {
            assert!((mark_ink(MARK_REST, rest, peak) - rest).abs() < 1e-6, "at rest");
            assert!((mark_ink(MARK_PEAK, rest, peak) - peak).abs() < 1e-6, "at the top of a rise");
            // a little off the rest is already on the way: no flat bottom
            let early = mark_ink(MARK_REST + (MARK_PEAK - MARK_REST) * 0.05, rest, peak);
            assert!(early > rest, "on the way at once: {early}");
            let half = mark_ink((MARK_REST + MARK_PEAK) * 0.5, rest, peak);
            assert!(half > rest && half < peak, "on the way: {half}");
            assert!((mark_ink(0.0, rest, peak) - rest).abs() < 1e-6, "never below the rest");
        }
    }

    fn membership(id: Uuid, insignia: Uuid) -> aurora_net::GroupMembership {
        aurora_net::GroupMembership {
            id,
            name: "Group".into(),
            insignia,
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        }
    }

    /// A group conversation gets its group's insignia (ours, else the group
    /// profile the viewer has), the `users-group` glyph without one.
    #[test]
    fn group_entry_takes_the_insignia_or_the_glyph() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (with, without, outside, unknown) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4));
        let (picture, seen) = (Uuid::from_u128(0x10), Uuid::from_u128(0x11));
        world.groups.groups = vec![membership(with, picture), membership(without, Uuid::nil())];
        world.search.groups.insert(
            outside,
            aurora_net::search::GroupProfile {
                id: outside,
                insignia: seen,
                ..Default::default()
            },
        );
        assert_eq!(group_insignia(&world, &with), Some(picture));
        assert_eq!(group_insignia(&world, &without), None, "a nil insignia: the glyph");
        assert_eq!(group_insignia(&world, &outside), Some(seen), "a group we are not in: its profile's");
        assert_eq!(group_insignia(&world, &unknown), None);
    }
}
