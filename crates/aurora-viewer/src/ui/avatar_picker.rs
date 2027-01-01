// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloateravatarpicker.cpp, newview/llfloateravatarpicker.h,
//   llui/llscrolllistctrl.cpp, llui/llscrolllistctrl.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, @shownames Near Me tab)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Choose a Resident": pick residents like LLFloaterAvatarPicker
//! (newview/llfloateravatarpicker.cpp, floater_avatar_picker.xml, originally
//! LGPL 2.1): search by name (AvatarPickerSearch), friends, near me
//! (NearMeRange 162 m) and Firestorm's search by UUID.

use super::widgets::{self, Floater, flat_button};
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::NameScope;
use egui::{RichText, Vec2};
use uuid::Uuid;

/// NearMeRange (settings.xml).
const NEAR_ME_RANGE: f32 = 162.0;
/// Height of the result list (the window is 400 px high, like
/// floater_avatar_picker.xml).
const LIST_H: f32 = 250.0;

/// Search by name.
const TAB_SEARCH: usize = 0;
const TAB_FRIENDS: usize = 1;
const TAB_NEAR: usize = 2;
const TAB_UUID: usize = 3;

/// The tab to show for the one asked: RLVa @shownames closes "Nearby",
/// which lists who is around by name, and falls back to the search by name
/// (LLFloaterAvatarPicker::onList, llfloateravatarpicker.cpp).
fn open_tab(tab: usize, nearby_allowed: bool) -> usize {
    if tab == TAB_NEAR && !nearby_allowed { TAB_SEARCH } else { tab }
}

/// The "Near me" tab's rows: who is around within its range, nearest
/// first, with the distance. LLFloaterAvatarPicker greys the tab under
/// @shownames (`open_tab`) and has no @shownearby test: `people::around`.
pub(crate) fn near_rows(world: &World) -> Vec<(Uuid, String, String)> {
    super::people::around(world)
        .into_iter()
        .filter(|n| n.3 <= NEAR_ME_RANGE)
        .map(|n| (n.0, n.1, format!("{:.0} m", n.3)))
        .collect()
}

#[derive(Default)]
pub struct AvatarPicker {
    pub open: bool,
    /// Window id (one picker per floater that uses it).
    id: String,
    multiple: bool,
    tab: usize,
    query: String,
    uuid_text: String,
    selected: Vec<Uuid>,
    /// Row Shift selects from (LLScrollListCtrl::mLastSelected).
    anchor: Option<Uuid>,
}

impl AvatarPicker {
    pub fn open(&mut self, id: &str, multiple: bool) {
        self.open = true;
        self.id = id.to_owned();
        self.multiple = multiple;
        self.selected.clear();
        self.anchor = None;
    }

    /// Start on the search by name with `query` typed (a search begun
    /// elsewhere, such as the Conversations column).
    pub fn set_query(&mut self, query: &str) {
        self.tab = TAB_SEARCH;
        query.clone_into(&mut self.query);
    }

    /// The residents chosen with "Select" (the picker closes).
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, world: &mut World) -> Option<Vec<Uuid>> {
        if !self.open {
            return None;
        }
        let mut chosen = None;
        let mut open = true;
        let screen = ctx.content_rect();
        let size = Vec2::new(380.0, 400.0);
        Floater::new(
            &self.id,
            aurora_i18n::tr!("ui-avatar-picker-choose-a-resident"),
            screen.center() - size * 0.5,
            size,
        )
        .fixed()
        .show(ctx, p, &mut open, |ui| {
            let before = self.tab;
            let nearby_allowed = !world.rlva.has("shownames");
            self.tab = open_tab(self.tab, nearby_allowed);
            widgets::tabs(
                ui,
                p,
                &mut self.tab,
                &[
                    (aurora_i18n::tr!("ui-avatar-picker-search"), true),
                    (aurora_i18n::tr!("common-friends"), true),
                    (aurora_i18n::tr!("common-nearby"), nearby_allowed),
                    (aurora_i18n::tr!("ui-avatar-picker-by-uuid"), true),
                ],
            );
            if before != self.tab {
                self.selected.clear();
                self.anchor = None;
            }
            ui.add_space(6.0);
            let rows: Vec<(Uuid, String, String)> = match self.tab {
                TAB_FRIENDS => {
                    let mut v: Vec<_> = world
                        .social
                        .friends
                        .iter()
                        // (LLFloaterAvatarPicker has an RLVa test on its
                        // "near me" tab alone: a list of people known
                        // besides the world, `NameScope::Roster`)
                        .map(|f| (f.id, world.social.name_in(NameScope::Roster, &f.id), String::new()))
                        .collect();
                    v.sort_by_key(|r| crate::natural_order::key(&r.1));
                    v
                }
                TAB_NEAR => near_rows(world),
                TAB_UUID => {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-avatar-picker-enter-a-person-s-uuid"))
                            .size(12.0)
                            .color(p.muted),
                    );
                    ui.add(egui::TextEdit::singleline(&mut self.uuid_text).desired_width(f32::INFINITY));
                    match Uuid::parse_str(self.uuid_text.trim()) {
                        Ok(id) if !id.is_nil() => {
                            world.social.want_name(id);
                            vec![(id, world.social.name_in(NameScope::Roster, &id), String::new())]
                        }
                        _ => Vec::new(),
                    }
                }
                _ => {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-avatar-picker-enter-part-of-a-person-s-name"))
                            .size(12.0)
                            .color(p.muted),
                    );
                    ui.horizontal(|ui| {
                        let r = {
                            let width = ui.available_width();
                            crate::ui::widgets::search_text_edit(ui, p, &mut self.query, |edit| edit.desired_width(width - 60.0))
                        };
                        let go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        // LLFloaterAvatarPicker::onBtnFind: at least 3 characters
                        ui.add_enabled_ui(self.query.trim().chars().count() >= 3, |ui| {
                            if (flat_button(ui, p, aurora_i18n::tr!("ui-avatar-picker-go")).clicked() || go)
                                && self.query.trim().chars().count() >= 3
                            {
                                world.land.search_avatars(&self.query);
                                self.selected.clear();
                                self.anchor = None;
                            }
                        });
                    });
                    match &world.land.avatar_search {
                        Some((_, None)) => {
                            ui.label(RichText::new(aurora_i18n::tr!("common-search")).size(12.0).color(p.muted));
                            Vec::new()
                        }
                        Some((q, Some(list))) if list.is_empty() => {
                            ui.label(
                                RichText::new(aurora_i18n::tr!("ui-avatar-picker-not-found", q = q.to_string()))
                                    .size(12.0)
                                    .color(p.muted),
                            );
                            Vec::new()
                        }
                        Some((_, Some(list))) => list.iter().map(|a| (a.id, a.display_name.clone(), a.username.clone())).collect(),
                        None => Vec::new(),
                    }
                }
            };
            ui.add_space(4.0);
            // The active picker owns Ctrl+A after a row or button took focus.
            // A text editor keeps its native Select All, including in the UUID tab.
            let focused = ui.memory(|m| m.focused());
            if self.multiple
                && !rows.is_empty()
                && crate::ui::notifications::top_window_layer(ui.ctx()) == Some(ui.layer_id())
                && ui.memory(|m| m.allows_interaction(ui.layer_id()))
                && !focused.is_some_and(|id| egui::TextEdit::load_state(ui.ctx(), id).is_some())
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A))
            {
                self.selected = rows.iter().map(|(id, ..)| *id).collect();
                self.anchor = rows.last().map(|(id, ..)| *id);
            }
            // fixed like the window: the available height of a window
            // sized from its content is the whole screen
            let list_h = LIST_H;
            egui::Frame::new().fill(p.field).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(list_h);
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt((&self.id, self.tab))
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if rows.is_empty() && self.tab == TAB_NEAR {
                            ui.label(
                                RichText::new(aurora_i18n::tr!("ui-avatar-picker-nobody-nearby"))
                                    .size(12.0)
                                    .color(p.muted),
                            );
                        }
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let w = ui.available_width();
                        for (id, name, extra) in &rows {
                            let sel = self.selected.contains(id);
                            // the whole row is selected, like LLScrollListCtrl
                            let (rect, r) = ui.allocate_exact_size(Vec2::new(w, 20.0), egui::Sense::click());
                            widgets::reveal_search_selection(ui, &r, self.selected.last() == Some(id));
                            if sel {
                                ui.painter().rect_filled(rect, 0.0, p.violet.gamma_multiply(0.35));
                            } else if r.hovered() {
                                ui.painter().rect_filled(rect, 0.0, p.raised.gamma_multiply(0.6));
                            }
                            // the extra column (username, distance) keeps its room
                            let extra_w = if extra.is_empty() {
                                0.0
                            } else {
                                let g = ui
                                    .painter()
                                    .layout_no_wrap(extra.clone(), egui::FontId::proportional(11.0), p.muted);
                                let x = rect.right() - 6.0 - g.size().x;
                                let at = crate::ui::widgets::row_text_origin(ui.painter(), &g, x, rect.center().y);
                                ui.painter().galley(at, g.clone(), p.muted);
                                g.size().x + 12.0
                            };
                            let color = super::colors::resident_name(world, id, p.ink);
                            let g = egui::WidgetText::from(RichText::new(name).size(12.0).color(color)).into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                (w - 12.0 - extra_w).max(20.0),
                                egui::TextStyle::Body,
                            );
                            let at = crate::ui::widgets::row_text_origin(ui.painter(), &g, rect.left() + 6.0, rect.center().y);
                            ui.painter().galley(at, g, p.ink);
                            if r.clicked() {
                                let mods = ui.input(|i| i.modifiers);
                                if self.multiple {
                                    let order: Vec<Uuid> = rows.iter().map(|(row, ..)| *row).collect();
                                    // Ctrl+click toggle, Shift+click range (no Contacts
                                    // MAX_SELECT cap — Share can pick a whole crowd)
                                    click_select(&mut self.selected, &mut self.anchor, &order, *id, mods);
                                } else {
                                    self.selected = vec![*id];
                                    self.anchor = Some(*id);
                                }
                            }
                            if r.double_clicked() {
                                chosen = Some(vec![*id]);
                            }
                        }
                    });
            });
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if flat_button(ui, p, aurora_i18n::tr!("common-close")).clicked() {
                    self.open = false;
                    widgets::closed_by_user(ui.ctx(), &self.id);
                }
                ui.add_enabled_ui(!self.selected.is_empty(), |ui| {
                    if flat_button(ui, p, aurora_i18n::tr!("ui-avatar-picker-select")).clicked() {
                        chosen = Some(self.selected.clone());
                    }
                });
            });
        });
        if !open || chosen.is_some() {
            self.open = false;
        }
        chosen
    }
}

/// Multi-select like LLScrollListCtrl / Contacts, without the friend-action
/// row cap: Ctrl toggles, Shift fills from the anchor, plain click alone.
fn click_select(sel: &mut Vec<Uuid>, anchor: &mut Option<Uuid>, order: &[Uuid], id: Uuid, mods: egui::Modifiers) {
    if mods.ctrl || mods.command {
        if let Some(i) = sel.iter().position(|s| *s == id) {
            sel.remove(i);
        } else {
            sel.push(id);
        }
        *anchor = Some(id);
    } else if mods.shift
        && let Some(a) = anchor.and_then(|a| order.iter().position(|x| *x == a))
        && let Some(b) = order.iter().position(|x| *x == id)
    {
        let (lo, hi) = (a.min(b), a.max(b));
        *sel = order[lo..=hi].to_vec();
    } else {
        *sel = vec![id];
        *anchor = Some(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rlva_shownames_leaves_the_nearby_tab_for_the_search() {
        for tab in [TAB_SEARCH, TAB_FRIENDS, TAB_NEAR, TAB_UUID] {
            assert_eq!(open_tab(tab, true), tab);
        }
        assert_eq!(open_tab(TAB_NEAR, false), TAB_SEARCH);
        for tab in [TAB_SEARCH, TAB_FRIENDS, TAB_UUID] {
            assert_eq!(open_tab(tab, false), tab, "the other tabs stay open");
        }
    }

    #[test]
    fn select_all_applies_to_resident_rows_or_the_focused_search_text() {
        let ctx = egui::Context::default();
        let palette = crate::theme::Theme::default().palette();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let residents: Vec<_> = (1..=18).map(Uuid::from_u128).collect();
        let hits = residents
            .iter()
            .enumerate()
            .map(|(i, id)| aurora_net::land::FoundAvatar {
                id: *id,
                display_name: format!("Resident {i}"),
                username: format!("resident{i}"),
            })
            .collect();
        let query = "picker fixture";
        world.land.avatar_search = Some((query.to_owned(), Some(hits)));
        let mut picker = AvatarPicker::default();
        picker.open("select-all-residents", true);
        picker.set_query(query);
        let mut frame = |picker: &mut AvatarPicker, events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(950.0, 700.0))),
                    events,
                    ..Default::default()
                },
                |_| {
                    picker.show(&ctx, &palette, &mut world);
                },
            );
            output.textures_delta.clear();
            output.shapes
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let select_all = || egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        for _ in 0..3 {
            frame(&mut picker, vec![]);
        }
        let shapes = frame(&mut picker, vec![]);
        let position_of = |label: &str| {
            shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::epaint::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
                    _ => None,
                })
                .expect("drawn picker text")
        };
        let row = position_of("Resident 1");
        let search = position_of(query);
        frame(&mut picker, vec![egui::Event::PointerMoved(row), button(row, true)]);
        frame(&mut picker, vec![button(row, false)]);
        assert_eq!(picker.selected, vec![residents[1]]);
        frame(&mut picker, vec![select_all()]);
        assert_eq!(picker.selected, residents, "Ctrl+A after a row click includes every match");
        // Tab navigation can leave the actual row focused, even on platforms
        // where a mouse click normally leaves no keyboard focus.
        let layer = ctx.top_layer_id().expect("picker in front");
        let row_id = ctx
            .viewport(|v| {
                v.prev_pass
                    .widgets
                    .get_layer(layer)
                    .filter(|w| w.enabled && w.sense.is_focusable() && w.interact_rect.contains(row))
                    .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
                    .map(|w| w.id)
            })
            .expect("focusable resident row");
        picker.selected = vec![residents[1]];
        ctx.memory_mut(|m| m.request_focus(row_id));
        frame(&mut picker, vec![select_all()]);
        assert_eq!(picker.selected, residents, "non-text keyboard focus keeps list Select All");
        picker.selected.clear();
        frame(&mut picker, vec![egui::Event::PointerMoved(search), button(search, true)]);
        frame(&mut picker, vec![button(search, false)]);
        frame(&mut picker, vec![select_all(), egui::Event::Text("replacement".into())]);
        assert_eq!(picker.query, "replacement");
        assert!(picker.selected.is_empty(), "Ctrl+A in Search only edits its text");
    }

    #[test]
    fn shift_click_selects_the_range_between_anchor_and_row() {
        let order: Vec<Uuid> = (1..=5).map(Uuid::from_u128).collect();
        let mut sel = Vec::new();
        let mut anchor = None;
        let plain = egui::Modifiers::default();
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        click_select(&mut sel, &mut anchor, &order, order[1], plain);
        assert_eq!(sel, vec![order[1]]);
        assert_eq!(anchor, Some(order[1]));
        click_select(&mut sel, &mut anchor, &order, order[4], shift);
        assert_eq!(sel, order[1..=4].to_vec());
        click_select(&mut sel, &mut anchor, &order, order[0], shift);
        assert_eq!(sel, order[0..=1].to_vec());
    }

    #[test]
    fn shift_range_is_not_capped_at_twenty() {
        let order: Vec<Uuid> = (1..=40).map(Uuid::from_u128).collect();
        let mut sel = Vec::new();
        let mut anchor = Some(order[0]);
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        click_select(&mut sel, &mut anchor, &order, order[39], shift);
        assert_eq!(sel.len(), 40);
    }
    /// LLFloaterAvatarPicker has no @shownearby test: its "Near me" tab
    /// still lists who is around.
    #[test]
    fn the_near_me_tab_lists_who_is_around_under_shownearby() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let rows = near_rows(&world);
        assert!(!rows.is_empty(), "fixture: residents around");
        world.rlva.configure(true);
        world.rlva_console_input("@shownearby=n");
        assert!(super::super::people::nearby(&world).is_empty(), "the nearby list is hidden");
        assert_eq!(near_rows(&world), rows);
    }
}
