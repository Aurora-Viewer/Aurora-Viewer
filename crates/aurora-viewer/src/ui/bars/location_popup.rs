// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lllocationinputctrl.cpp, newview/lllocationinputctrl.h,
//   newview/llstatusbar.cpp, newview/llstatusbar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The SLURL button opens its own anchored field. An integrated navigation
//! control keeps its independent placement and visibility (LLLocationInputCtrl).

use super::{BarAction, StatusInfo};
use crate::{
    theme::Palette,
    ui::{
        Panels,
        toolbar::{Bar, ToolbarUi},
        widgets,
    },
};
use egui::{Id, Rect, Vec2};

#[derive(Clone, Copy)]
struct Anchor {
    rect: Rect,
    bar: Bar,
}

#[derive(Clone)]
struct State {
    anchor: Option<Anchor>,
    text: Option<String>,
    fresh: bool,
}

fn state_id() -> Id {
    Id::unique("toolbar_slurl_popup")
}
fn anchor_id() -> Id {
    Id::unique("toolbar_slurl_anchor")
}
pub(crate) fn field_id() -> Id {
    Id::unique("toolbar_slurl_popup_field")
}

pub(crate) fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<Option<State>>(state_id())).flatten().is_some()
}

fn close(ctx: &egui::Context) {
    let was_open = is_open(ctx);
    ctx.data_mut(|data| data.insert_temp(state_id(), None::<State>));
    ctx.memory_mut(|memory| memory.surrender_focus(field_id()));
    if was_open {
        ctx.request_repaint();
    }
}

pub(crate) fn prepare(ctx: &egui::Context, editing: bool) {
    if editing {
        close(ctx);
    }
    ctx.data_mut(|data| data.insert_temp(anchor_id(), None::<Anchor>));
}

pub(crate) fn register(response: &egui::Response, bar: Bar) {
    if response.interact_rect.is_positive() {
        response
            .ctx
            .data_mut(|data| data.insert_temp(anchor_id(), Some(Anchor { rect: response.rect, bar })));
    }
}

pub(crate) fn toggle(ctx: &egui::Context) {
    if is_open(ctx) {
        close(ctx);
    } else {
        let anchor = ctx.data(|data| data.get_temp::<Option<Anchor>>(anchor_id())).flatten();
        ctx.data_mut(|data| {
            data.insert_temp(
                state_id(),
                Some(State {
                    anchor,
                    text: None,
                    fresh: true,
                }),
            )
        });
        ctx.request_repaint();
    }
}

fn position(screen: Rect, anchor: Anchor, size: Vec2) -> egui::Pos2 {
    let start = match anchor.bar {
        Bar::Top => anchor.rect.left_bottom() + Vec2::new(0.0, 8.0),
        Bar::Bottom => anchor.rect.left_top() - Vec2::new(0.0, 8.0 + size.y),
        Bar::Left => anchor.rect.right_top() + Vec2::new(8.0, 0.0),
        Bar::Right => anchor.rect.left_top() - Vec2::new(8.0 + size.x, 0.0),
    };
    egui::pos2(
        start
            .x
            .clamp(screen.left() + 8.0, (screen.right() - size.x - 8.0).max(screen.left() + 8.0)),
        start
            .y
            .clamp(screen.top() + 8.0, (screen.bottom() - size.y - 8.0).max(screen.top() + 8.0)),
    )
}

pub(crate) fn show(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, st: &StatusInfo) -> Option<BarAction> {
    let ctx = ui.ctx().clone();
    let mut state = ctx.data(|data| data.get_temp::<Option<State>>(state_id())).flatten()?;
    if ToolbarUi::editing(&ctx) || ToolbarUi::dragging(&ctx) {
        close(&ctx);
        return None;
    }
    if let Some(anchor) = ctx.data(|data| data.get_temp::<Option<Anchor>>(anchor_id())).flatten() {
        state.anchor = Some(anchor);
    }
    let screen = crate::ui::bar_scale::screen(&ctx);
    let anchor = state.anchor.unwrap_or(Anchor {
        rect: Rect::from_min_size(screen.min + Vec2::splat(8.0), Vec2::splat(28.0)),
        bar: Bar::Top,
    });
    let inset = egui::Margin::same(6);
    let margin = widgets::overlay_frame(&ctx, p).inner_margin(inset).total_margin().sum();
    let size = Vec2::new(
        600.0_f32.min((screen.width() - 16.0).max(80.0)),
        ctx.global_style().spacing.interact_size.y + margin.y,
    );
    let at = position(screen, anchor, size);
    // under @showloc too: the SLURL is the hidden one, as the navigation
    // bar's field keeps it (LLLocationInputCtrl::changeLocationPresentation)
    if state.text.is_none() {
        state.text = Some(st.slurl.clone());
    }
    let mut open = true;
    let mut action = None;
    crate::ui::bar_scale::mark_local(&ctx, egui::LayerId::new(egui::Order::Foreground, state_id()));
    let shown = egui::Area::new(state_id())
        .constrain_to(crate::ui::bar_scale::screen(&ctx))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(false)
        .fade_in(false)
        .show(&ctx, |ui| {
            ui.set_max_size(size);
            widgets::overlay(ui, p, inset, |ui| {
                ui.set_width(size.x - margin.x);
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 52.0 - ui.spacing().item_spacing.x * 2.0).max(1.0);
                    let saved_text = std::mem::replace(&mut panels.nav_edit, state.text.take());
                    let saved_fresh = std::mem::replace(&mut panels.nav_edit_new, state.fresh);
                    action = super::location_field_scoped(ui, p, panels, st, &st.slurl, width, field_id());
                    state.text = std::mem::replace(&mut panels.nav_edit, saved_text);
                    state.fresh = std::mem::replace(&mut panels.nav_edit_new, saved_fresh);
                    // the hidden SLURL is copied too, like the place menu's
                    // Copy (LLStatusBar::onContextMenuItemClicked)
                    let copy = super::place::slurl_copy_enabled(st);
                    if widgets::action_button_if(ui, p, "copy-filled", "", widgets::ActionKind::Flat, Vec2::splat(26.0), copy)
                        .on_hover_text(aurora_i18n::tr!("common-copy"))
                        .clicked()
                        && copy
                    {
                        ctx.copy_text(st.slurl.clone());
                    }
                    if widgets::action_button(ui, p, "x", "", widgets::ActionKind::Flat, Vec2::splat(26.0))
                        .on_hover_text(aurora_i18n::tr!("common-close"))
                        .clicked()
                    {
                        open = false;
                    }
                });
            });
        });
    // Escape dismisses the editor even while the text-menu hold is active
    // (the previous frame's hold used to leave the editor open after Escape
    // only closed the menu). Other egui popups still take Escape first.
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape)) && !egui::Popup::is_any_open(&ctx);
    let outside = ctx.input(|input| input.pointer.any_pressed())
        && crate::ui::bar_scale::pointer(&ctx).is_some_and(|pos| {
            !shown.response.rect.contains(pos)
                && !anchor.rect.contains(pos)
                && crate::ui::bar_scale::layer_at(&ctx, pos)
                    != Some(egui::LayerId::new(egui::Order::Foreground, field_id().with("suggestions")))
                // text_menu::popup_at uses open_bool, so is_any_open misses it:
                // a Paste (or other) row must not count as an outside press.
                // The menu rect is published in screen points (after runs
                // outside bar_scale::scope); pos is bar-local: convert first.
                && !crate::ui::text_menu::open_menu_rect(&ctx)
                    .is_some_and(|r| crate::ui::bar_scale::to_local(&ctx, r).contains(pos))
        })
        && !egui::Popup::is_any_open(&ctx);
    // Enter / a suggestion teleports through location_field_scoped: close
    // with that action, or the field would reopen next frame with the old SLURL.
    if action.is_some() || !open || escape || outside {
        close(&ctx);
    } else {
        ctx.data_mut(|data| data.insert_temp(state_id(), Some(state)));
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::text_menu::TextMenu;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput};

    fn status() -> super::super::StatusInfo<'static> {
        let mut st = super::super::islands::tests::status(true, false);
        st.slurl = "secondlife://Aurora%20Demo/128/128/25".into();
        st
    }

    struct Bench {
        ctx: egui::Context,
        theme: crate::theme::Theme,
        panels: Panels,
        st: super::super::StatusInfo<'static>,
        menu: TextMenu,
        clipboard: Option<String>,
    }

    impl Bench {
        fn new() -> Self {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let panels = Panels::from_settings(&crate::settings::Settings::default());
            let mut bench = Self {
                ctx,
                theme,
                panels,
                st: status(),
                menu: TextMenu::default(),
                clipboard: None,
            };
            toggle(&bench.ctx);
            // settle focus and select-all of the freshly opened field
            for _ in 0..4 {
                bench.frame(Vec::new());
            }
            assert!(is_open(&bench.ctx), "SLURL popup open");
            assert!(
                bench
                    .ctx
                    .data(|data| data.get_temp::<Option<State>>(state_id()))
                    .flatten()
                    .is_some_and(|s| s.text.is_some()),
                "field text is live"
            );
            assert!(bench.ctx.memory(|m| m.has_focus(field_id())));
            bench
        }

        fn field_text(&self) -> Option<String> {
            self.ctx
                .data(|data| data.get_temp::<Option<State>>(state_id()))
                .flatten()
                .and_then(|s| s.text)
        }

        fn frame(&mut self, events: Vec<Event>) {
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                events,
                ..Default::default()
            };
            let clipboard = self.clipboard.clone();
            self.menu.prepare_clipboard(|| clipboard.clone());
            self.menu.before(&self.ctx, &mut raw.events, None);
            let p = self.theme.palette();
            let _ = crate::ui::login::test_output(self.ctx.run_ui(raw, |ui| {
                // production draws the SLURL popup inside bar_scale::scope
                let ctx = ui.ctx().clone();
                crate::ui::bar_scale::scope(&ctx, || {
                    show(ui, &p, &mut self.panels, &self.st);
                });
                crate::ui::bar_scale::end_frame(&ctx);
                self.menu.after(&ctx, &p);
            }));
        }

        fn click(&mut self, pos: Pos2, button: PointerButton) {
            let event = |pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(pos), event(true)]);
            self.frame(vec![event(false)]);
        }

        fn field_center(&self) -> Pos2 {
            self.ctx.read_response(field_id()).expect("field laid out").rect.center()
        }

        fn paste_row(&self) -> Pos2 {
            let rect = self.menu.open_rect(&self.ctx).expect("menu laid out");
            // Cut, Copy, Paste: third of five rows, mid-row
            Pos2::new(rect.center().x, rect.top() + rect.height() * 0.5)
        }
    }

    #[test]
    fn popup_rendering_keeps_integrated_text_and_fresh_state_in_its_own_scope() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        panels.nav_edit = Some("independent integrated edit".into());
        panels.nav_edit_new = true;
        toggle(&ctx);
        for _ in 0..3 {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                    ..Default::default()
                },
                |ui| {
                    show(
                        ui,
                        &theme.palette(),
                        &mut panels,
                        &super::super::islands::tests::status(true, false),
                    );
                },
            )
            .textures_delta
            .clear();
            assert_eq!(panels.nav_edit.as_deref(), Some("independent integrated edit"));
            assert!(panels.nav_edit_new);
            assert!(ctx.read_response(field_id()).is_some());
        }
    }

    #[test]
    fn address_popup_opens_towards_the_viewport_on_every_edge() {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 700.0));
        for (bar, point) in [
            (Bar::Top, egui::pos2(500.0, 8.0)),
            (Bar::Bottom, egui::pos2(500.0, 656.0)),
            (Bar::Left, egui::pos2(8.0, 350.0)),
            (Bar::Right, egui::pos2(956.0, 350.0)),
        ] {
            let anchor = Anchor {
                rect: Rect::from_min_size(point, Vec2::splat(36.0)),
                bar,
            };
            let rect = Rect::from_min_size(position(screen, anchor, Vec2::new(400.0, 44.0)), Vec2::new(400.0, 44.0));
            assert!(screen.shrink(8.0).contains_rect(rect));
            assert!(match bar {
                Bar::Top => rect.top() > anchor.rect.bottom(),
                Bar::Bottom => rect.bottom() < anchor.rect.top(),
                Bar::Left => rect.left() > anchor.rect.right(),
                Bar::Right => rect.right() < anchor.rect.left(),
            });
        }
    }

    /// Right-click Paste must keep the SLURL editor open and put the
    /// clipboard text in the field on the next frame (the menu click takes
    /// focus for one frame).
    #[test]
    fn right_click_paste_keeps_the_slurl_editor_and_pastes_next_frame() {
        let mut b = Bench::new();
        let original = b.field_text().expect("opened with the current SLURL");
        let pasted = "secondlife://Somewhere%20Else/10/20/30";
        b.clipboard = Some(pasted.into());
        b.click(b.field_center(), PointerButton::Secondary);
        assert!(b.menu.is_open(), "context menu on the SLURL field");
        b.frame(Vec::new());
        b.click(b.paste_row(), PointerButton::Primary);
        assert!(is_open(&b.ctx), "Paste must not dismiss the SLURL editor while the menu click runs");
        assert!(!b.menu.is_open(), "Paste closes the context menu");
        b.frame(Vec::new());
        assert!(is_open(&b.ctx), "editor still open after the paste frame");
        assert_eq!(b.field_text().as_deref(), Some(pasted));
        assert_ne!(b.field_text().as_deref(), Some(original.as_str()));
        assert!(b.ctx.memory(|m| m.has_focus(field_id())));
    }

    #[test]
    fn keyboard_paste_replaces_the_selected_slurl() {
        let mut b = Bench::new();
        let pasted = "secondlife://Keyboard%20Paste/1/2/3";
        b.frame(vec![Event::Paste(pasted.into())]);
        assert!(is_open(&b.ctx));
        assert_eq!(b.field_text().as_deref(), Some(pasted));
    }

    #[test]
    fn escape_and_an_outside_click_still_dismiss_the_slurl_editor() {
        let mut b = Bench::new();
        b.frame(vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(!is_open(&b.ctx), "Escape closes the editor");

        let mut b = Bench::new();
        b.click(Pos2::new(900.0, 600.0), PointerButton::Primary);
        assert!(!is_open(&b.ctx), "a click outside closes the editor");
    }

    /// Escape must dismiss the SLURL editor even when the text-menu hold from
    /// the previous frame is still published (closing only the menu used to
    /// leave the editor open).
    #[test]
    fn escape_dismisses_the_slurl_editor_while_its_text_menu_is_open() {
        let mut b = Bench::new();
        b.click(b.field_center(), PointerButton::Secondary);
        assert!(b.menu.is_open(), "context menu on the SLURL field");
        assert!(is_open(&b.ctx), "editor stays open under the menu");
        assert!(
            crate::ui::text_menu::holds_field(&b.ctx, field_id()),
            "previous frame published the text-menu hold"
        );
        b.frame(vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(!is_open(&b.ctx), "Escape closes the editor while the menu hold is active");
        assert!(!b.menu.is_open(), "and the text menu is gone with it");
        assert!(
            !b.ctx.memory(|m| m.has_focus(field_id())),
            "Escape does not restore focus to the closed field"
        );
    }

    /// When bar scale differs from the window scale, the TextMenu rect is in
    /// screen points while the outside check reads a bar-local pointer:
    /// convert before comparing, or a Paste-row press looks outside.
    #[test]
    fn text_menu_hit_test_matches_bar_local_coordinates() {
        use crate::ui::bar_scale;
        use crate::ui::text_menu::publish;

        let mut b = Bench::new();
        bar_scale::set_ratio(&b.ctx, 2.0);
        for _ in 0..3 {
            b.frame(Vec::new());
        }
        assert!(is_open(&b.ctx), "editor open at bar scale 2");

        // Well below the SLURL popup in local points once halved.
        let menu = Rect::from_min_max(Pos2::new(400.0, 400.0), Pos2::new(560.0, 560.0));
        publish(&b.ctx, b.ctx.viewport_id(), Some(field_id()), Some(menu));
        b.click(menu.center(), PointerButton::Primary);
        assert!(is_open(&b.ctx), "a click inside the scaled menu rect must not dismiss the editor");

        publish(&b.ctx, b.ctx.viewport_id(), None, None);
        b.click(Pos2::new(900.0, 600.0), PointerButton::Primary);
        assert!(!is_open(&b.ctx), "a click outside still dismisses");
    }

    #[test]
    fn enter_teleports_the_typed_slurl_and_closes_the_editor() {
        let mut b = Bench::new();
        let dest = "secondlife://Enter%20Goes/5/5/5";
        b.frame(vec![Event::Paste(dest.into())]);
        assert_eq!(b.field_text().as_deref(), Some(dest));
        // Enter on a single-line field: egui drops focus, then the editor
        // teleports and closes (location_field_scoped).
        let mut action = None;
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))),
            events: vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        b.menu.before(&b.ctx, &mut raw.events, None);
        let p = b.theme.palette();
        let _ = crate::ui::login::test_output(b.ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            crate::ui::bar_scale::scope(&ctx, || {
                action = show(ui, &p, &mut b.panels, &b.st);
            });
            crate::ui::bar_scale::end_frame(&ctx);
            b.menu.after(&ctx, &p);
        }));
        assert!(!is_open(&b.ctx), "Enter closes the editor");
        match action {
            Some(BarAction::TeleportTo(typed)) => assert_eq!(typed, dest),
            _ => panic!("expected TeleportTo from Enter"),
        }
    }
}
