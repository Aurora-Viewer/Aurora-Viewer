//! Generic in-window Quick-Jump (`Ctrl+/`, or `Cmd+/` on macOS) for floaters:
//! lets keyboard users jump straight to a labeled or icon-only control inside
//! the active floater without interfering with WASD movement or single-key
//! shortcuts.

use std::collections::HashMap;

use egui::{Context, Event, Id, Key, LayerId, Modifiers, Order, PointerButton, Rect, RichText, Stroke, StrokeKind, Ui, WidgetRect};

use super::{is_focusable_widget, pills, workspace};
use crate::theme::Palette;
use crate::ui::search_words;

const LABELS_KEY: &str = "floater_quick_jump_labels";
const STATE_KEY: &str = "quick_jump";
const OPEN_FLOATERS_KEY: &str = "floater_open_order";
const LAST_CYCLE_KEY: &str = "floater_last_cycle_layer";
const PENDING_CONTEXT_KEY: &str = "floater_pending_context_click";

fn cmd_key() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }
}

fn paint_icon(ui: &mut Ui, name: &str, size: f32, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    if let Some(tex) = crate::ui::icons::global(name) {
        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(tex.id(), rect, uv, color);
    }
}

/// Register a searchable Quick-Jump (`Ctrl+/`) label for an icon-only control
/// during the current pass. Labels are cleared automatically when the pass
/// number advances so stale entries never linger.
pub fn label(ctx: &Context, id: Id, text: impl Into<String>) {
    let owned = text.into();
    let trimmed = owned.trim();
    if trimmed.is_empty() {
        return;
    }
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let key = Id::unique(LABELS_KEY);
    ctx.data_mut(|d| {
        let store = d.get_temp_mut_or_default::<(u64, HashMap<Id, String>)>(key);
        if store.0 != pass {
            store.0 = pass;
            store.1.clear();
        }
        store.1.insert(id, trimmed.to_owned());
    });
}

/// Append the brief `Ctrl+/` Quick-Jump hint to a floater's `?` tooltip
/// without duplicating it when the floater already includes it.
pub(super) fn help_text(help: &str) -> String {
    let note = aurora_i18n::tr!("floater-quick-jump-help", cmd = cmd_key());
    if help.contains(&note) {
        help.to_owned()
    } else {
        format!("{help}\n\n{note}")
    }
}

#[derive(Clone, Default)]
pub(super) struct State {
    pub(super) open: bool,
    query: String,
    selected: usize,
    prev_focus: Option<Id>,
    just_opened: bool,
    navigated: bool,
    pending_enter: bool,
    candidates: Vec<(Id, String, Rect)>,
    last_matches: Vec<(Id, String, Rect)>,
}

impl State {
    fn close(&mut self, ctx: &Context, restore_focus: bool) {
        self.open = false;
        self.query.clear();
        self.candidates.clear();
        self.last_matches.clear();
        self.just_opened = false;
        self.navigated = false;
        self.pending_enter = false;
        let prev = self.prev_focus.take();
        if restore_focus && let Some(prev) = prev {
            ctx.memory_mut(|m| m.request_focus(prev));
        }
    }

    fn rebuild_matches(&mut self) {
        let query_lower = self.query.trim().to_lowercase();
        let mut scored: Vec<((u8, usize, usize, usize), (Id, String, Rect))> = Vec::new();
        for (orig_idx, (id, label, rect)) in self.candidates.iter().enumerate() {
            if let Some((tier, gap, len)) = score(label, &query_lower) {
                scored.push(((tier, gap, len, orig_idx), (*id, label.clone(), *rect)));
            }
        }
        scored.sort_by_key(|(key, _)| *key);
        self.last_matches = scored.into_iter().map(|(_, item)| item).collect();
        self.selected = self.selected.min(self.last_matches.len().saturating_sub(1));
    }

    #[cfg(test)]
    pub(super) fn has_no_matches(&self) -> bool {
        self.last_matches.is_empty()
    }

    #[cfg(test)]
    pub(super) fn query(&self) -> &str {
        &self.query
    }
}

/// Drop any stored Quick-Jump state when its floater closes so reopening
/// starts clean and can auto-focus normally.
pub(super) fn clear(ctx: &Context, window_id: Id) {
    ctx.data_mut(|d| d.remove_temp::<State>(window_id.with(STATE_KEY)));
    remove_open_floater(ctx, window_id);
}

/// Remove a floater from the `Ctrl+F6` cycling registry (for example when it
/// closes, minimizes, or detaches to an outside window during the current pass).
pub(super) fn remove_open_floater(ctx: &Context, window_id: Id) {
    let open_key = Id::unique(OPEN_FLOATERS_KEY);
    let last_key = Id::unique(LAST_CYCLE_KEY);
    ctx.data_mut(|d| {
        let mut removed_layer = None;
        if let Some(mut store) = d.get_temp::<(u64, Vec<(Id, LayerId, Option<Id>)>)>(open_key)
            && let Some(pos) = store.1.iter().position(|(id, _, _)| *id == window_id)
        {
            removed_layer = Some(store.1.remove(pos).1);
            d.insert_temp(open_key, store);
        }
        if let Some(layer) = removed_layer
            && d.get_temp::<Option<(LayerId, Option<Id>)>>(last_key)
                .flatten()
                .is_some_and(|(l, _)| l == layer)
        {
            d.remove_temp::<Option<(LayerId, Option<Id>)>>(last_key);
        }
    });
}

/// Clear the `Ctrl+F6` cycle fallback once the destination floater receives
/// body focus so independent focus navigation (`Tab`/`Shift+Tab`) drives the
/// next cycle from the newly focused floater.
pub(super) fn clear_last_cycle(ctx: &Context, layer: LayerId) {
    let key = Id::unique(LAST_CYCLE_KEY);
    if ctx.data(|d| {
        d.get_temp::<Option<(LayerId, Option<Id>)>>(key)
            .flatten()
            .is_some_and(|(l, _)| l == layer)
    }) {
        ctx.data_mut(|d| d.remove_temp::<Option<(LayerId, Option<Id>)>>(key));
    }
}

/// Record an expanded, non-headless `Order::Middle` floater drawn during this
/// root pass (along with its first visible non-text body control) so
/// `Ctrl+F6` / `Ctrl+Shift+F6` can cycle across open windows and focus the
/// destination before the next frame processes keys.
pub(super) fn note_open_floater(ctx: &Context, window_id: Id, layer: LayerId, first_target: Option<Id>) {
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let key = Id::unique(OPEN_FLOATERS_KEY);
    ctx.data_mut(|d| {
        let mut store = d.get_temp::<(u64, Vec<(Id, LayerId, Option<Id>)>)>(key).unwrap_or_default();
        if store.0 != pass {
            store.0 = pass;
            store.1.clear();
        }
        if let Some(entry) = store.1.iter_mut().find(|(id, _, _)| *id == window_id) {
            entry.1 = layer;
            entry.2 = first_target;
        } else {
            store.1.push((window_id, layer, first_target));
        }
        d.insert_temp(key, store);
    });
}

/// Handle global keyboard floater navigation at the end of the frame:
/// `Ctrl+F6` / `Ctrl+Shift+F6` cycles focus across open floaters, and
/// `Shift+F10` opens the focused widget's right-click context menu (when no
/// panel-specific handler such as Inventory's `InvContextMenu` consumed it).
pub fn finish_floater_navigation(ctx: &Context) {
    if crate::ui::menu::menu_or_dialog_open(ctx) {
        return;
    }
    // Check Ctrl+Shift+F6 before Ctrl+F6 so the shifted chord goes backward.
    let backward = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::F6));
    let forward = !backward && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F6));
    if forward || backward {
        let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
        let key = Id::unique(OPEN_FLOATERS_KEY);
        let floaters: Vec<(Id, LayerId, Option<Id>)> = ctx.data(|d| {
            let Some((stored_pass, list)) = d.get_temp::<(u64, Vec<(Id, LayerId, Option<Id>)>)>(key) else {
                return Vec::new();
            };
            if stored_pass == pass || stored_pass + 1 == pass {
                list
            } else {
                Vec::new()
            }
        });
        if !floaters.is_empty() {
            let focused = ctx.memory(|m| m.focused());
            let cur_layer = focused.and_then(|f| {
                ctx.viewport(|v| {
                    v.this_pass
                        .widgets
                        .get(f)
                        .or_else(|| v.prev_pass.widgets.get(f))
                        .map(|w| w.layer_id)
                })
            });
            let last_cycle_key = Id::unique(LAST_CYCLE_KEY);
            let last_cycled = ctx.data(|d| d.get_temp::<Option<(LayerId, Option<Id>)>>(last_cycle_key).flatten());
            let top_layer = ctx.memory(|m| m.layer_ids().filter(|l| m.areas().is_visible(l) && l.order == Order::Middle).last());
            let qj_owner = focused.and_then(|f| floaters.iter().position(|(win, _, _)| f == win.with("quick_jump_input")));
            let cur = if let Some((cycled_layer, prev_focus)) = last_cycled
                && top_layer == Some(cycled_layer)
                && focused == prev_focus
            {
                floaters.iter().position(|(_, l, _)| *l == cycled_layer)
            } else {
                None
            }
            .or(qj_owner)
            .or_else(|| cur_layer.and_then(|layer| floaters.iter().position(|(_, l, _)| *l == layer)))
            .or_else(|| top_layer.and_then(|top| floaters.iter().position(|(_, l, _)| *l == top)));
            let next_idx = match (cur, backward) {
                (Some(i), false) => (i + 1) % floaters.len(),
                (Some(i), true) => (i + floaters.len() - 1) % floaters.len(),
                (None, false) => 0,
                (None, true) => floaters.len() - 1,
            };
            let (next_window, next_layer, next_target) = floaters[next_idx];
            for (win, _, _) in &floaters {
                clear(ctx, *win);
            }
            if cur_layer != Some(next_layer) {
                if let Some(target) = next_target {
                    ctx.memory_mut(|m| m.request_focus(target));
                    ctx.data_mut(|d| d.remove_temp::<Option<(LayerId, Option<Id>)>>(last_cycle_key));
                } else {
                    if let Some(prev) = focused {
                        ctx.memory_mut(|m| m.surrender_focus(prev));
                    }
                    ctx.data_mut(|d| d.insert_temp(last_cycle_key, Some((next_layer, None::<Id>))));
                    super::focus_floater_id(ctx, next_window);
                }
            } else if next_target.is_none() {
                ctx.data_mut(|d| d.insert_temp(last_cycle_key, Some((next_layer, focused))));
            }
            super::to_front_id(ctx, next_window, next_layer);
            crate::ui::keyboard_focus::show_for_viewport(ctx);
            ctx.request_repaint();
        }
        return;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F10)) {
        request_context_menu_for_focused_with_pass(ctx, true);
    }
}

/// Queue a synthetic secondary click at the center of the currently focused
/// widget so any `menu::context_menu` opens from `Shift+F10` or the Menu key.
/// Raises an `Order::Middle` floater holding the focused widget so an
/// overlapping panel cannot intercept the click.
pub fn request_context_menu_for_focused(ctx: &Context) {
    request_context_menu_for_focused_with_pass(ctx, false);
}

fn request_context_menu_for_focused_with_pass(ctx: &Context, in_pass: bool) {
    if ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    let Some(focused) = ctx.memory(|m| m.focused()) else {
        return;
    };
    let target = ctx.viewport(|v| {
        let w = if in_pass {
            v.this_pass.widgets.get(focused).or_else(|| v.prev_pass.widgets.get(focused))
        } else {
            v.prev_pass.widgets.get(focused)
        };
        w.filter(|w| w.enabled && w.visible && w.interact_rect.is_positive())
            .map(|w| (w.layer_id, w.interact_rect.center()))
    });
    if let Some((layer, _pos)) = target {
        if layer.order == Order::Middle {
            ctx.memory_mut(|m| m.areas_mut().move_to_top(layer));
        }
        ctx.data_mut(|d| d.insert_temp(Id::unique(PENDING_CONTEXT_KEY), Some(focused)));
        ctx.request_repaint();
    }
}

/// Drain the synthetic secondary click queued by
/// [`request_context_menu_for_focused`] for injection into the next frame's
/// `RawInput`. Revalidates the focused widget identity and checks that no
/// other layer covers its target position.
pub fn take_synthetic_context_click(ctx: &Context) -> Vec<Event> {
    let Some(owner) = ctx
        .data_mut(|d| d.remove_temp::<Option<Id>>(Id::unique(PENDING_CONTEXT_KEY)))
        .flatten()
    else {
        return Vec::new();
    };
    if ctx.input(|i| i.pointer.any_down()) {
        return Vec::new();
    }
    if ctx.memory(|m| m.focused()) != Some(owner) {
        return Vec::new();
    }
    let target = ctx.viewport(|v| {
        v.prev_pass
            .widgets
            .get(owner)
            .filter(|w| w.enabled && w.visible && w.interact_rect.is_positive())
            .map(|w| (w.layer_id, w.interact_rect))
    });
    let Some((layer, rect)) = target else {
        return Vec::new();
    };
    let pos = crate::ui::bar_scale::layer_rect_on_screen(ctx, layer, rect).center();
    if ctx.layer_id_at(pos).is_some_and(|top| top != layer) {
        return Vec::new();
    }
    crate::ui::menu::enter_keyboard_mode_next_frame(ctx, Some(owner));
    vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
        Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
    ]
}

/// Discard any queued synthetic context click without arming keyboard menu
/// mode (used when a newer pointer press or touch start arrives in the same
/// input batch).
pub fn clear_pending_context_click(ctx: &Context) {
    ctx.data_mut(|d| d.remove_temp::<Option<Id>>(Id::unique(PENDING_CONTEXT_KEY)));
}

pub(super) fn load(ctx: &Context, window_id: Id) -> State {
    ctx.data(|d| d.get_temp::<State>(window_id.with(STATE_KEY)).unwrap_or_default())
}

pub(super) fn save(ctx: &Context, window_id: Id, state: State) {
    if !state.open && state.query.is_empty() && state.candidates.is_empty() && state.last_matches.is_empty() && state.prev_focus.is_none() {
        ctx.data_mut(|d| d.remove_temp::<State>(window_id.with(STATE_KEY)));
    } else {
        ctx.data_mut(|d| d.insert_temp(window_id.with(STATE_KEY), state));
    }
}

pub(super) fn handle_toggle(ctx: &Context, window_id: Id, layer: LayerId, state: &mut State) {
    if crate::ui::menu::menu_or_dialog_open(ctx) {
        return;
    }
    if !state.open && crate::ui::scripts::source_focused(ctx) {
        return;
    }
    let focused = ctx.memory(|m| m.focused());
    let owns =
        state.open || focused.is_some_and(|f| ctx.viewport(|v| v.prev_pass.widgets.get(f).is_some_and(|w| w.layer_id == layer))) || {
            let focused_in_middle =
                focused.is_some_and(|f| ctx.viewport(|v| v.prev_pass.widgets.get(f).is_some_and(|w| w.layer_id.order == Order::Middle)));
            !focused_in_middle
                && ctx.memory(|m| m.layer_ids().filter(|l| m.areas().is_visible(l) && l.order == Order::Middle).last()) == Some(layer)
        };
    if owns && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, egui::Key::Slash)) {
        if state.open {
            state.close(ctx, true);
        } else {
            state.open = true;
            state.prev_focus = focused;
            state.query.clear();
            state.selected = 0;
            state.just_opened = true;
            state.navigated = false;
            state.pending_enter = false;
            state.candidates.clear();
            state.last_matches.clear();
            ctx.memory_mut(|m| m.request_focus(window_id.with("quick_jump_input")));
        }
        ctx.request_repaint();
    }
}

pub(super) fn handle_keys(ctx: &Context, window_id: Id, state: &mut State) {
    let input_id = window_id.with("quick_jump_input");
    let (has_focus, had_focus) = ctx.memory(|m| (m.has_focus(input_id), m.had_focus_last_frame(input_id)));
    if !state.just_opened && !has_focus && !had_focus {
        state.close(ctx, false);
        return;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, egui::Key::Escape)) {
        state.close(ctx, true);
        ctx.request_repaint();
        return;
    }
    if !state.just_opened && !has_focus {
        state.close(ctx, false);
        return;
    }
    if !state.last_matches.is_empty() {
        let len = state.last_matches.len();
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, egui::Key::ArrowDown)) {
            state.selected = (state.selected + 1) % len;
            state.navigated = true;
            ctx.request_repaint();
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, egui::Key::ArrowUp)) {
            state.selected = if state.selected == 0 { len - 1 } else { state.selected - 1 };
            state.navigated = true;
            ctx.request_repaint();
        }
    }
    state.pending_enter = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, egui::Key::Enter));
}

/// Draw the floating Quick-Jump search pill anchored at the top of the
/// floater and constrained to `work` so it stays on screen near edges.
/// Refreshes matches from the current frame's query before resolving Enter
/// and before painting the target highlight.
pub(super) fn show_area(ctx: &Context, p: &Palette, window_id: Id, layer: LayerId, floater_rect: Rect, work: Rect, state: &mut State) {
    egui::Area::new(window_id.with("quick_jump_area"))
        .order(Order::Foreground)
        .fixed_pos(egui::pos2(floater_rect.left() + 8.0, floater_rect.top() + 30.0))
        .constrain_to(work)
        .show(ctx, |ui| show_bar(ui, p, window_id, state));
    if state.open
        && let Some((_, _, rect)) = state.last_matches.get(state.selected)
    {
        ctx.layer_painter(layer).rect_stroke(
            *rect,
            super::inner_radius(&ctx.global_style().visuals),
            Stroke::new(2.0, p.violet),
            StrokeKind::Outside,
        );
    }
}

fn show_bar(ui: &mut Ui, p: &Palette, window_id: Id, state: &mut State) {
    let input_id = window_id.with("quick_jump_input");
    let was_just_opened = state.just_opened;
    workspace::overlay(ui, p, egui::Margin::symmetric(6, 4), |ui| {
        ui.horizontal(|ui| {
            let edit_resp = pills::search_text_edit(ui, p, &mut state.query, |edit| {
                edit.id(input_id)
                    .hint_text(aurora_i18n::tr!("floater-quick-jump-placeholder"))
                    .desired_width(140.0)
            });
            if was_just_opened {
                edit_resp.request_focus();
                state.just_opened = false;
            }
            if edit_resp.changed() {
                state.selected = 0;
                ui.ctx().request_repaint();
            }
            let prev_matches_len = state.last_matches.len();
            let prev_top = state.last_matches.get(state.selected).map(|(id, _, _)| *id);
            state.rebuild_matches();
            let cur_top = state.last_matches.get(state.selected).map(|(id, _, _)| *id);
            if state.last_matches.len() != prev_matches_len || cur_top != prev_top {
                ui.ctx().request_repaint();
            }
            if std::mem::take(&mut state.pending_enter)
                && (was_just_opened || edit_resp.has_focus() || edit_resp.gained_focus())
                && let Some(target) = state.last_matches.get(state.selected).map(|(id, _, _)| *id)
            {
                state.close(ui.ctx(), false);
                ui.ctx().memory_mut(|m| m.request_focus(target));
                crate::ui::keyboard_focus::show_for_viewport(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            if state.query.is_empty() && !state.navigated {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    paint_icon(ui, "arrow-up", 11.0, p.muted);
                    paint_icon(ui, "arrow-down", 11.0, p.muted);
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(aurora_i18n::tr!("floater-quick-jump-hint", cmd = cmd_key()))
                            .size(11.0)
                            .color(p.muted),
                    )
                    .truncate(),
                );
            } else if let Some((_, label, _)) = state.last_matches.get(state.selected) {
                paint_icon(ui, "arrow-right", 12.0, p.violet_light);
                let text = if state.last_matches.len() > 1 {
                    format!("{label} ({}/{})", state.selected + 1, state.last_matches.len())
                } else {
                    label.clone()
                };
                ui.add(egui::Label::new(RichText::new(text).size(11.5).color(p.violet_light)).truncate());
            } else if !state.query.is_empty() {
                ui.label(
                    RichText::new(aurora_i18n::tr!("floater-quick-jump-no-match"))
                        .size(11.5)
                        .color(p.muted),
                );
            }
            if !was_just_opened && !edit_resp.has_focus() && !edit_resp.gained_focus() && !edit_resp.changed() {
                state.close(ui.ctx(), false);
            }
        });
    });
}

fn collect_texts(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
    match shape {
        egui::Shape::Text(t) => {
            let s = t.galley.text().trim();
            if !s.is_empty() {
                out.push((s.to_owned(), Rect::from_min_size(t.pos, t.galley.size())));
            }
        }
        egui::Shape::Vec(shapes) => {
            for s in shapes {
                collect_texts(s, out);
            }
        }
        _ => {}
    }
}

fn score(label: &str, query_lower: &str) -> Option<(u8, usize, usize)> {
    if query_lower.is_empty() {
        return Some((0, 0, label.len()));
    }
    let lower = label.to_lowercase();
    if lower == query_lower {
        return Some((0, 0, lower.len()));
    }
    if lower.starts_with(query_lower) {
        return Some((1, 0, lower.len()));
    }
    if lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| !word.is_empty() && word.starts_with(query_lower))
    {
        return Some((2, 0, lower.len()));
    }
    if let Some(pos) = lower.find(query_lower) {
        return Some((3, pos, lower.len()));
    }
    let mut qi = query_lower.chars();
    let mut need = qi.next()?;
    let mut first = None;
    for (idx, ch) in lower.chars().enumerate() {
        if ch == need {
            if first.is_none() {
                first = Some(idx);
            }
            match qi.next() {
                Some(next) => need = next,
                None => {
                    let span = idx - first.unwrap_or(idx);
                    return Some((4, span, lower.len()));
                }
            }
        }
    }
    if search_words::near(query_lower, &lower) {
        return Some((5, 0, lower.len()));
    }
    None
}

pub(super) fn finish(ui: &mut Ui, _p: &Palette, layer: LayerId, w_start: usize, s_start: usize, state: &mut State) {
    let ctx = ui.ctx();
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let widgets: Vec<WidgetRect> = ctx.viewport(|v| {
        v.this_pass
            .widgets
            .get_layer(layer)
            .filter(|w| is_focusable_widget(w))
            .skip(w_start)
            .filter(|w| w.interact_rect.is_positive())
            .copied()
            .collect()
    });
    let mut texts: Vec<(String, Rect)> = Vec::new();
    ctx.graphics(|g| {
        if let Some(list) = g.get(layer) {
            for clipped in list.all_entries().skip(s_start) {
                collect_texts(&clipped.shape, &mut texts);
            }
        }
    });
    let labels_key = Id::unique(LABELS_KEY);
    let labels = ctx
        .data(|d| d.get_temp::<(u64, HashMap<Id, String>)>(labels_key))
        .and_then(|(p, map)| (p == pass).then_some(map));
    let mut candidates = Vec::new();
    for w in &widgets {
        let info = ctx.viewport(|v| v.this_pass.widgets.info(w.id).map(|i| (i.role, i.label.clone())));
        let prefer_adjacent = w.sense.senses_drag()
            || egui::text_edit::TextEditState::load(ctx, w.id).is_some()
            || info
                .as_ref()
                .is_some_and(|(role, _)| matches!(role, egui::Role::SpinButton | egui::Role::Slider | egui::Role::TextInput));
        let label = labels
            .as_ref()
            .and_then(|map| map.get(&w.id).cloned())
            .or_else(|| info.and_then(|(_, l)| l).filter(|s| !s.trim().is_empty()))
            .or_else(|| infer_text_label(w, &texts, prefer_adjacent));
        if let Some(label) = label {
            candidates.push((w.id, label, w.rect));
        }
    }
    state.candidates = candidates;
    state.rebuild_matches();
}

fn infer_text_label(w: &WidgetRect, texts: &[(String, Rect)], prefer_adjacent: bool) -> Option<String> {
    let inside_text = || {
        let expanded = w.rect.expand(2.0);
        let mut inside: Vec<((i32, i32), &str)> = texts
            .iter()
            .filter(|(_, tr)| expanded.contains(tr.center()))
            .map(|(t, tr)| (((tr.center().y / 4.0) as i32, tr.min.x as i32), t.as_str()))
            .collect();
        if inside.is_empty() {
            return None;
        }
        inside.sort_by_key(|(k, _)| *k);
        let joined = inside.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join(" ");
        (!joined.is_empty()).then_some(joined)
    };
    let adjacent_text = || {
        let same_band = |tr: &Rect| (tr.center().y - w.rect.center().y).abs() <= w.rect.height().max(tr.height()) * 0.65;
        texts
            .iter()
            .filter(|(_, tr)| same_band(tr))
            .filter_map(|(t, tr)| {
                let dist = w.rect.left() - tr.right();
                (-4.0..=140.0).contains(&dist).then_some((dist.max(0.0), t))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, t)| t.clone())
            .or_else(|| {
                texts
                    .iter()
                    .filter(|(_, tr)| same_band(tr))
                    .filter_map(|(t, tr)| {
                        let dist = tr.left() - w.rect.right();
                        (-4.0..=80.0).contains(&dist).then_some((dist.max(0.0), t))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, t)| t.clone())
            })
    };
    if prefer_adjacent {
        adjacent_text().or_else(inside_text)
    } else {
        inside_text().or_else(adjacent_text)
    }
}
