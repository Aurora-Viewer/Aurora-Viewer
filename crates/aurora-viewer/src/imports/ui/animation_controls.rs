//! The animation preview's controls (human design, 2026-12-05: version B of
//! the mockup): the preview model's menu (our own avatar, the default;
//! Standard; the saved models; Add model), one player (the scrubber with its
//! times, Play and Pause as one button, Stop) and Preview in-world, a teal
//! pill with a live dot. They sit in the preview column, over the stage; with
//! the column hidden, a Preview card at the top of the settings holds them,
//! and Preview in-world stays on (nothing else shows the animation then).

use super::*;
use crate::imports::animation_model::Selection;
use crate::ui::menu;

/// The player's height: the scrubber over its row of buttons.
pub(super) const TRANSPORT: f32 = 98.0;
/// The scrubber: the ramps' lane over the track with the loop.
const SCRUB: f32 = 44.0;
/// The ramps' lane, at the top of the scrubber.
const EASE_LANE: f32 = 14.0;
const BUTTON: f32 = 32.0;
const PAD: f32 = 9.0;

/// What the preview model menu shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Choice {
    Own,
    Standard,
    Saved(Uuid),
    /// A model file that is not in the saved list.
    File,
}

fn choice(prefs: &Preferences, model: &Selection) -> Choice {
    if prefs.animation_own_avatar {
        Choice::Own
    } else if let Some(saved) = model.saved {
        Choice::Saved(saved)
    } else if model.current.is_some() {
        Choice::File
    } else {
        Choice::Standard
    }
}

fn choice_face(choice: Choice, prefs: &Preferences, model: &Selection) -> (&'static str, String) {
    match choice {
        Choice::Own => ("user-filled", aurora_i18n::tr!("import-animation-model-own").to_owned()),
        Choice::Standard => ("man-filled", aurora_i18n::tr!("import-animation-model-default").to_owned()),
        Choice::Saved(id) => (
            "cube-3d-sphere",
            prefs.animation_models.iter().find(|saved| saved.id == id).map_or_else(
                || aurora_i18n::tr!("import-animation-model-default").to_owned(),
                |saved| saved.name.clone(),
            ),
        ),
        Choice::File => (
            "cube-3d-sphere",
            model
                .current
                .as_ref()
                .and_then(|current| current.path.file_stem())
                .and_then(|name| name.to_str())
                .unwrap_or(aurora_i18n::tr!("import-animation-model-default"))
                .to_owned(),
        ),
    }
}

/// The preview model as a menu: a pill over the stage, or a field as wide
/// as the card (`wide`, the column hidden). `possible`: our avatar is in
/// the world (else Standard stands in for it, and the pill says so).
#[allow(clippy::too_many_arguments)]
pub(super) fn model_menu(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    prefs: &mut Preferences,
    model: &Selection,
    possible: bool,
    wide: bool,
    actions: &mut Vec<Action>,
) {
    let chosen = choice(prefs, model);
    let (icon, name) = choice_face(chosen, prefs, model);
    let ink = if model.error.is_some() { p.danger } else { p.ink };
    let response = menu_pill(
        ui,
        p,
        aurora_i18n::tr!("import-animation-model"),
        icon,
        name,
        ink,
        wide,
        model.pending,
    );
    let rect = response.rect;
    let mut tip = aurora_i18n::tr!("import-animation-model-help").to_owned();
    if chosen == Choice::Own && !possible {
        tip = aurora_i18n::tr!("import-animation-model-own-away").to_owned();
    }
    if let Some(error) = &model.error {
        tip = format!("{error}\n{}", aurora_i18n::tr!("import-animation-model-kept"));
    }
    let response = response.on_hover_text(tip);
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("animation_model_menu", id)), rect));
    let mut picked = None;
    menu::dropdown(&response, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        // over the stage, which is opaque (preview_column.rs)
        menu::distinct_surface(ui);
        ui.set_min_width(rect.width().max(230.0));
        if menu::check(
            ui,
            p,
            "user-filled",
            aurora_i18n::tr!("import-animation-model-own"),
            chosen == Choice::Own,
            true,
        ) {
            picked = Some(Choice::Own);
        }
        if menu::check(
            ui,
            p,
            "man-filled",
            aurora_i18n::tr!("import-animation-model-default"),
            chosen == Choice::Standard,
            true,
        ) {
            picked = Some(Choice::Standard);
        }
        for saved in &prefs.animation_models {
            ui.push_id(saved.id, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 26.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let label = aurora_i18n::tr!("import-animation-model-remove", name = saved.name.clone());
                        let remove = action_button(ui, p, "trash-filled", "", ActionKind::Flat, Vec2::splat(24.0)).on_hover_text(&label);
                        remove.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
                        if remove.clicked() {
                            actions.push(Action::RemoveAnimationModel(saved.id));
                        }
                        #[cfg(test)]
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(egui::Id::unique(("animation_model_remove", id, saved.id)), remove.rect);
                        });
                        if menu::check(ui, p, "cube-3d-sphere", &saved.name, chosen == Choice::Saved(saved.id), true) {
                            picked = Some(Choice::Saved(saved.id));
                        }
                    },
                );
            });
        }
        menu::separator(ui, p);
        // our avatar gives way once the dialog opens, and comes back if
        // it is cancelled (`Imports::animation_model_file`)
        if !model.pending && menu::item(ui, p, "plus", aurora_i18n::tr!("import-animation-model-choose")) {
            actions.push(Action::AnimationModel(id));
        }
    });
    match picked {
        Some(Choice::Own) => prefs.animation_own_avatar = true,
        Some(Choice::Standard) => {
            prefs.animation_own_avatar = false;
            if model.current.is_some() || model.pending || model.saved.is_some() {
                actions.push(Action::DefaultAnimationModel(id));
            }
        }
        Some(Choice::Saved(saved)) => {
            prefs.animation_own_avatar = false;
            if model.saved != Some(saved) {
                actions.push(Action::SelectAnimationModel(id, saved));
            }
        }
        Some(Choice::File) | None => {}
    }
}

/// A menu's face over the stage, as the preview model's: the choice's
/// icon on a violet tile, its name and a chevron (a spinner while
/// `pending`); as wide as the row when `wide`. A screen reader hears it as
/// a menu named `title` whose value is `name`.
#[allow(clippy::too_many_arguments)]
pub(super) fn menu_pill(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    icon: &str,
    name: String,
    ink: egui::Color32,
    wide: bool,
    pending: bool,
) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let galley = ui.painter().layout_no_wrap(name.clone(), font, ink);
    let height = if wide { 30.0 } else { 28.0 };
    let width = if wide { ui.available_width() } else { pill_width(galley.size().x) };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::click());
    let visuals = ui.visuals();
    let face = if wide {
        p.field
    } else if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        visuals.widgets.inactive.weak_bg_fill
    };
    let radius = visuals.widgets.inactive.corner_radius;
    ui.painter().rect_filled(rect, radius, face);
    let tile = egui::Rect::from_min_size(egui::pos2(rect.left() + 6.0, rect.center().y - 10.0), Vec2::splat(20.0));
    ui.painter().rect_filled(tile, radius, p.violet.gamma_multiply(0.25));
    widgets::paint_glyph(ui.painter(), icon, tile.center(), 13.0, p.violet_pale);
    let text = egui::pos2(tile.right() + 7.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(text, galley, ink);
    let end = egui::pos2(rect.right() - 7.0 - 7.0, rect.center().y);
    if pending {
        ui.put(
            egui::Rect::from_center_size(end, Vec2::splat(14.0)),
            egui::Spinner::new().size(12.0),
        );
    } else {
        widgets::paint_glyph(ui.painter(), "chevron-down", end, 14.0, p.muted);
    }
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo {
        current_text_value: Some(name.clone()),
        ..egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, title)
    });
    response
}

/// A menu pill's width around a name `text` wide.
fn pill_width(text: f32) -> f32 {
    6.0 + 20.0 + 7.0 + text + 6.0 + 14.0 + 7.0
}

/// Preview in-world: a teal pill with a live dot while our avatar in the
/// world plays the animation too (in this viewer only). `locked`: on while
/// the preview column is hidden, and not to be turned off.
pub(super) fn in_world_pill(ui: &mut egui::Ui, p: &Palette, on: &mut bool, locked: bool, compact: bool) -> egui::Response {
    let lit = *on || locked;
    let word = if compact {
        aurora_i18n::tr!("import-preview-in-world-short")
    } else {
        aurora_i18n::tr!("import-preview-in-world")
    };
    let font = egui::FontId::proportional(12.0);
    let color = if lit { p.teal } else { p.muted };
    let galley = ui.painter().layout_no_wrap(word.to_owned(), font, color);
    let size = Vec2::new(10.0 + 8.0 + 8.0 + galley.size().x + 11.0, BUTTON);
    let sense = if locked { egui::Sense::hover() } else { egui::Sense::click() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let visuals = ui.visuals();
    let face = match (lit, response.hovered() && !locked) {
        (true, false) => p.teal.gamma_multiply(0.12),
        (true, true) => p.teal.gamma_multiply(0.18),
        (false, false) => visuals.widgets.inactive.weak_bg_fill,
        (false, true) => visuals.widgets.hovered.weak_bg_fill,
    };
    ui.painter().rect_filled(rect, visuals.widgets.inactive.corner_radius, face);
    let dot = egui::pos2(rect.left() + 14.0, rect.center().y);
    if lit {
        let reduced = ui.style().animation_time <= 0.0;
        super::try_band::pulse(ui, dot, p.teal, ui.input(|i| i.time), reduced);
        if !reduced {
            ui.ctx().request_repaint();
        }
    } else {
        ui.painter().circle_filled(dot, 4.0, p.muted_dim);
    }
    ui.painter()
        .galley(egui::pos2(dot.x + 10.0, rect.center().y - galley.size().y / 2.0), galley, color);
    let tip = if locked {
        aurora_i18n::tr!("import-preview-in-world-locked")
    } else {
        aurora_i18n::tr!("import-preview-in-world-tip")
    };
    let response = response.on_hover_text(tip);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, !locked, lit, word));
    if response.clicked() {
        *on = !*on;
    }
    response
}

/// What a drag on the player changed: the loop's ends and the ramps, and
/// whether the drag is over (the in-world preview restarts only then).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Timing {
    pub loop_in: f32,
    pub loop_out: f32,
    pub ease_in: f32,
    pub ease_out: f32,
    pub settled: bool,
}

/// The handles on the player (human pick, 2026-12-05, mockup C).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Handle {
    EaseIn,
    EaseOut,
    LoopIn,
    LoopOut,
}

/// Applies a drag on the player to the entry's animation, as the Playback
/// card's own edits are; the in-world preview restarts once it is over.
pub(super) fn apply_timing(entry: &mut Entry, timing: Timing, actions: &mut Vec<Action>) {
    let Some(Source::Animation { animation, .. }) = &mut entry.source else {
        return;
    };
    let current = Arc::make_mut(animation);
    current.loop_in = timing.loop_in;
    current.loop_out = timing.loop_out;
    current.ease_in = timing.ease_in;
    current.ease_out = timing.ease_out;
    // a paused player keeps its moment: the new timing plays at the next Play
    if timing.settled && entry.player.bound.is_some() && entry.player.playing {
        actions.push(Action::Play(entry.id, true));
    }
}

/// The player, in `ui`'s whole rect: the scrubber with the moment shown, the
/// ramps drawn over it as a shape with a diamond at each end and the loop as
/// a lit stretch between two bars, all dragged where the result is watched
/// (a tooltip gives the value, and the frame for a BVH, whose frames they
/// snap to); under it Play or Pause, Stop, the times and Preview in-world.
/// `active`: this animation is the one being played (Play then goes on from
/// where it stands; otherwise it starts it). Returns what a drag changed,
/// for the caller to apply (`apply_timing`).
#[allow(clippy::too_many_arguments)]
pub(super) fn transport(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    player: &mut super::super::animation::Player,
    animation: &Animation,
    frame: Option<f32>,
    active: bool,
    prefs: &mut Preferences,
    locked: bool,
    face: egui::Color32,
    actions: &mut Vec<Action>,
) -> Option<Timing> {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, face);
    let inner = rect.shrink2(Vec2::new(PAD + 1.0, PAD - 1.0));
    // the scrubber
    let scrub = egui::Rect::from_min_size(inner.min, Vec2::new(inner.width(), SCRUB));
    let lane = egui::Rect::from_min_size(scrub.min, Vec2::new(scrub.width(), EASE_LANE));
    let track_zone = egui::Rect::from_min_max(egui::pos2(scrub.left(), lane.bottom()), scrub.max);
    let track_y = track_zone.center().y;
    let duration = animation.duration.max(0.0);
    let frame = frame.filter(|time| *time > 0.0);
    let position = (animation.local_time(f64::from(player.position)) as f32).clamp(0.0, duration);
    let x_of = |t: f32| scrub.left() + scrub.width() * if duration > 0.0 { (t / duration).clamp(0.0, 1.0) } else { 0.0 };
    let t_of = |x: f32| ((x - scrub.left()) / scrub.width().max(1.0)).clamp(0.0, 1.0) * duration;
    let response = ui.interact(
        track_zone,
        ui.scope_id().with(("import_animation_scrub", id)),
        egui::Sense::click_and_drag(),
    );
    if (response.dragged() || response.clicked())
        && let Some(at) = response.interact_pointer_pos()
        && duration > 0.0
    {
        player.seek(t_of(at.x));
    }
    // a slider for the keyboard and screen readers too: Left and Right a
    // frame (or a fiftieth) at a time, within the same bounds
    if duration > 0.0 {
        let label = aurora_i18n::tr!("import-animation-seek");
        response.widget_info(|| egui::WidgetInfo::slider(true, f64::from(position), label));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            use egui::accesskit::Action;
            node.set_min_numeric_value(0.0);
            node.set_max_numeric_value(f64::from(duration));
            node.set_numeric_value_step(f64::from(frame.unwrap_or(duration / 50.0)));
            node.add_action(Action::SetValue);
            node.add_action(Action::Decrement);
            node.add_action(Action::Increment);
        });
        if let Some(target) = super::sound_panel::seek_step(ui, &response, position, frame.unwrap_or(duration / 50.0)) {
            player.seek(target.clamp(0.0, duration));
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                track_zone,
                ui.visuals().widgets.inactive.corner_radius,
                egui::Stroke::new(1.0, p.violet_light.gamma_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
        }
    }
    // the handles, over the track: dragged, they change the header
    let mut timing = Timing {
        loop_in: animation.loop_in,
        loop_out: animation.loop_out,
        ease_in: animation.ease_in,
        ease_out: animation.ease_out,
        settled: false,
    };
    let mut edited = false;
    let mut shown: Option<Handle> = None;
    let one = frame.unwrap_or(0.01);
    let mut handles = vec![Handle::EaseIn, Handle::EaseOut];
    if animation.looping {
        handles.extend([Handle::LoopIn, Handle::LoopOut]);
    }
    // the diamonds where they are drawn (ramps that cross meet halfway),
    // each still reachable on its own side of the meeting point, and so
    // are two that meet or nearly meet (the times shown stay)
    let (ease_a, ease_b) = {
        let (a, b) = (x_of(timing.ease_in), x_of(duration - timing.ease_out));
        if b - a < 10.0 {
            let middle = (a + b) * 0.5;
            (a.min(middle - 5.0), b.max(middle + 5.0))
        } else {
            (a, b)
        }
    };
    // a looping clip's ramps stop where the Playback card stops them
    // (`MAX_LOOP_FADE_INPUT`), as the earlier editor did; a value the file
    // brought is kept until a handle moves
    let fade_limit = if animation.looping {
        super::super::animation::MAX_LOOP_FADE_INPUT.min(duration)
    } else {
        duration
    };
    // the loop's ends the same way: typed to one time, they stand at one
    // place, and each is grabbed on its own side of it (the times shown stay)
    let (loop_a, loop_b) = {
        let (a, b) = (x_of(timing.loop_in), x_of(timing.loop_out));
        if b - a < 10.0 {
            let middle = (a + b) * 0.5;
            (a.min(middle - 5.0), b.max(middle + 5.0))
        } else {
            (a, b)
        }
    };
    for handle in handles {
        let (x, center, height) = match handle {
            Handle::EaseIn => (ease_a, lane.center().y, EASE_LANE),
            Handle::EaseOut => (ease_b, lane.center().y, EASE_LANE),
            Handle::LoopIn => (loop_a, track_y, track_zone.height()),
            Handle::LoopOut => (loop_b, track_y, track_zone.height()),
        };
        let hit = egui::Rect::from_center_size(egui::pos2(x, center), Vec2::new(14.0, height));
        let grab = ui.interact(
            hit,
            ui.scope_id().with(("import_animation_handle", id, handle)),
            egui::Sense::drag(),
        );
        if grab.hovered() || grab.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            shown = Some(handle);
        }
        if grab.dragged()
            && duration > 0.0
            && let Some(at) = grab.interact_pointer_pos()
        {
            let mut t = t_of(at.x);
            t = match frame {
                Some(frame) => (t / frame).round() * frame,
                None => (t * 100.0).round() / 100.0,
            };
            match handle {
                Handle::EaseIn => timing.ease_in = t.clamp(0.0, fade_limit),
                Handle::EaseOut => timing.ease_out = (duration - t).clamp(0.0, fade_limit),
                Handle::LoopIn => timing.loop_in = t.clamp(0.0, (timing.loop_out - one).max(0.0)),
                Handle::LoopOut => timing.loop_out = t.clamp((timing.loop_in + one).min(duration), duration),
            }
            edited = true;
        }
        if grab.drag_stopped() {
            timing.settled = true;
            edited = true;
        }
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique(("import_animation_handle", id, handle)), hit));
    }
    let radius = ui.visuals().widgets.inactive.corner_radius;
    let painter = ui.painter();
    // the ramps: up from the start, flat, down to the end
    if duration > 0.0 {
        let (mut a, mut b) = (x_of(timing.ease_in), x_of(duration - timing.ease_out));
        if a > b {
            let middle = (a + b) * 0.5;
            (a, b) = (middle, middle);
        }
        let (top, bottom) = (lane.top() + 4.0, lane.bottom() - 1.0);
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(scrub.left(), bottom),
                egui::pos2(a, top),
                egui::pos2(b, top),
                egui::pos2(scrub.right(), bottom),
            ],
            p.violet.gamma_multiply(0.16),
            egui::Stroke::new(1.0, p.violet_light.gamma_multiply(0.7)),
        ));
        for (handle, x) in [(Handle::EaseIn, a), (Handle::EaseOut, b)] {
            let size = if shown == Some(handle) { 6.0 } else { 4.5 };
            let c = egui::pos2(x, top);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x, c.y - size),
                    egui::pos2(c.x + size, c.y),
                    egui::pos2(c.x, c.y + size),
                    egui::pos2(c.x - size, c.y),
                ],
                p.ink,
                egui::Stroke::NONE,
            ));
        }
    }
    // the track, the loop lit on it, its two ends
    let track = egui::Rect::from_center_size(egui::pos2(scrub.center().x, track_y), Vec2::new(scrub.width(), 5.0));
    painter.rect_filled(track, radius, p.raised);
    if animation.looping && duration > 0.0 {
        let (a, b) = (x_of(timing.loop_in), x_of(timing.loop_out));
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(a, track.top()), egui::pos2(b, track.bottom())),
            radius,
            p.violet.gamma_multiply(0.6),
        );
        for (handle, x) in [(Handle::LoopIn, a), (Handle::LoopOut, b)] {
            let ink = if shown == Some(handle) { p.violet_pale } else { p.violet_light };
            painter.rect_filled(
                egui::Rect::from_center_size(egui::pos2(x, track_y), Vec2::new(5.0, 20.0)),
                radius,
                ink,
            );
        }
    }
    let t = if duration > 0.0 { position / duration } else { 0.0 };
    let x = track.left() + track.width() * t;
    let knob = if response.hovered() || response.dragged() { 13.0 } else { 11.0 };
    painter.rect_filled(
        egui::Rect::from_center_size(egui::pos2(x, track_y), Vec2::splat(knob)),
        radius,
        p.ink,
    );
    if let Some(handle) = shown {
        handle_tip(ui, p, id, handle, &timing, duration, frame, (scrub, x_of));
    }
    let time = aurora_i18n::tr!(
        "import-animation-time",
        at = format!("{position:.2}"),
        length = format!("{duration:.2}")
    );
    response.on_hover_text(time);
    // the row under it
    let row = egui::Rect::from_min_max(egui::pos2(inner.left() - 1.0, inner.bottom() - BUTTON), inner.max);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("import_animation_row", id))
            .max_rect(row)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 4.0;
    let (icon, tip) = if player.playing {
        ("player-pause-filled", aurora_i18n::tr!("import-pause"))
    } else {
        ("player-play-filled", aurora_i18n::tr!("common-play"))
    };
    let play = action_button(ui, p, icon, "", ActionKind::Flat, Vec2::splat(BUTTON)).on_hover_text(tip);
    if play.clicked() {
        if player.playing {
            player.playing = false;
        } else if active
            && let Some(bound) = &player.bound
            && super::super::animation::metadata(animation) != super::super::animation::metadata(&bound.anim)
        {
            // its timing changed while paused: bound again with it, and on
            // from where it stood
            player.resume_at = Some(player.position);
            actions.push(Action::Play(id, true));
        } else if active && player.bound.is_some() {
            // (at its end, it starts again)
            if !animation.looping && player.position >= duration {
                player.seek(0.0);
            }
            player.playing = true;
        } else {
            actions.push(Action::Play(id, true));
        }
    }
    let stop = widgets::action_button_if(ui, p, "player-stop-filled", "", ActionKind::Flat, Vec2::splat(BUTTON), active)
        .on_hover_text(aurora_i18n::tr!("common-stop"));
    if stop.clicked() {
        player.playing = false;
        player.resume_at = None;
        player.seek(0.0);
        actions.push(Action::Play(id, false));
    }
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::unique(("import_animation_play", id)), play.rect);
        data.insert_temp(egui::Id::unique(("import_animation_stop", id)), stop.rect);
    });
    ui.add_space(6.0);
    let font = egui::FontId::proportional(11.5);
    let at = format!("{position:.2} s");
    let words = aurora_i18n::tr!(
        "import-animation-time",
        at = format!("{position:.2}"),
        length = format!("{duration:.2}")
    );
    let rest = words.strip_prefix(at.as_str()).unwrap_or("").to_owned();
    let mut job = egui::text::LayoutJob::default();
    job.append(&at, 0.0, egui::TextFormat::simple(font.clone(), p.ink));
    job.append(&rest, 0.0, egui::TextFormat::simple(font, p.muted));
    if rest.is_empty() {
        job = egui::text::LayoutJob::simple_singleline(words.to_owned(), egui::FontId::proportional(11.5), p.ink);
    }
    let galley = ui.painter().layout_job(job);
    let pill_width = in_world_width(ui, true);
    if ui.available_width() > galley.size().x + pill_width + 8.0 {
        ui.label(galley);
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let compact = ui.available_width() < in_world_width(ui, false);
        let pill = in_world_pill(ui, p, &mut prefs.preview_on_avatar, locked, compact);
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique(("import_animation_in_world", id)), pill.rect));
        let _ = pill;
    });
    edited.then_some(timing)
}

/// The value of the handle under the pointer, in a small label over it:
/// its name and time, and its frame for a BVH.
#[allow(clippy::too_many_arguments)]
fn handle_tip(
    ui: &egui::Ui,
    p: &Palette,
    id: Uuid,
    handle: Handle,
    timing: &Timing,
    duration: f32,
    frame: Option<f32>,
    (scrub, x_of): (egui::Rect, impl Fn(f32) -> f32),
) {
    let (name, value, at) = match handle {
        Handle::EaseIn => (aurora_i18n::tr!("import-ease-in"), timing.ease_in, timing.ease_in),
        Handle::EaseOut => (aurora_i18n::tr!("import-ease-out"), timing.ease_out, duration - timing.ease_out),
        Handle::LoopIn => (aurora_i18n::tr!("import-loop-in"), timing.loop_in, timing.loop_in),
        Handle::LoopOut => (aurora_i18n::tr!("import-loop-out"), timing.loop_out, timing.loop_out),
    };
    let text = match frame {
        Some(frame) => aurora_i18n::tr!(
            "import-handle-at-frame",
            name = name,
            at = format!("{value:.2}"),
            frame = (at / frame).round() as usize
        ),
        None => aurora_i18n::tr!("import-handle-at", name = name, at = format!("{value:.2}")),
    };
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique(("import_animation_handle_tip", id)),
    ));
    let galley = painter.layout_no_wrap(text, egui::FontId::proportional(11.0), p.ink);
    let size = galley.size() + Vec2::new(14.0, 8.0);
    let room = ui.clip_rect();
    let left = (x_of(at) - size.x * 0.5).clamp(room.left(), (room.right() - size.x).max(room.left()));
    let label = egui::Rect::from_min_size(egui::pos2(left, scrub.top() - size.y - 4.0), size);
    painter.rect_filled(label, ui.visuals().widgets.inactive.corner_radius, p.raised);
    painter.galley(label.center() - galley.size() * 0.5, galley, p.ink);
}

/// The room Preview in-world takes, worded in full or short.
fn in_world_width(ui: &egui::Ui, compact: bool) -> f32 {
    let word = if compact {
        aurora_i18n::tr!("import-preview-in-world-short")
    } else {
        aurora_i18n::tr!("import-preview-in-world")
    };
    let galley = ui
        .painter()
        .layout_no_wrap(word.to_owned(), egui::FontId::proportional(12.0), ui.visuals().text_color());
    10.0 + 8.0 + 8.0 + galley.size().x + 11.0
}

/// The base poses the preview plays the animation over (not uploaded):
/// our AO first (what it plays now), then the stock stand, walk, sit and
/// fly. Their tabs when the row has room for them beside `reserve` points
/// kept for the tools on its right, else a menu like the preview model's.
pub(super) fn bases(ui: &mut egui::Ui, p: &Palette, player: &mut super::super::animation::Player, animation: &Animation, reserve: f32) {
    let old = player.base;
    let names = [
        aurora_i18n::tr!("import-base-ao"),
        aurora_i18n::tr!("import-base-standing"),
        aurora_i18n::tr!("import-base-walking"),
        aurora_i18n::tr!("import-base-sitting"),
        aurora_i18n::tr!("import-base-flying"),
    ];
    const ICONS: [&str; 5] = ["repeat", "man-filled", "walk", "armchair", "plane-tilt-filled"];
    let options = names.map(|name| (name, false));
    let tip = aurora_i18n::tr!("import-animation-base-help");
    if widgets::segmented_size(ui, &options).x <= ui.available_width() - reserve {
        ui.scope(|ui| widgets::segmented(ui, p, &mut player.base, &options))
            .response
            .on_hover_text(tip);
    } else {
        let index = player.base.min(names.len() - 1);
        let response = menu_pill(
            ui,
            p,
            aurora_i18n::tr!("import-animation-base"),
            ICONS[index],
            names[index].to_owned(),
            p.ink,
            false,
            false,
        )
        .on_hover_text(tip);
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique("animation_base_menu"), response.rect));
        menu::dropdown(&response, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
            menu::distinct_surface(ui);
            ui.set_min_width(180.0);
            for (choice, (icon, name)) in ICONS.into_iter().zip(names).enumerate() {
                if menu::check(ui, p, icon, name, player.base == choice, true) {
                    player.base = choice;
                }
            }
        });
    }
    if old != player.base {
        player.seek(animation.local_time(f64::from(player.position)) as f32);
    }
}

/// With the preview column hidden: the Preview card at the top of the
/// settings, with the base poses, the model, the player and Preview
/// in-world, locked on.
pub(super) fn preview_card(
    ui: &mut egui::Ui,
    p: &Palette,
    entry: &mut Entry,
    prefs: &mut Preferences,
    active: bool,
    possible: bool,
    actions: &mut Vec<Action>,
) {
    let Some(Source::Animation { animation, bvh, .. }) = &entry.source else {
        return;
    };
    let id = entry.id;
    let frame = bvh.as_ref().map(|bvh| bvh.frame_time);
    let mut timed = None;
    type_cards::card(
        ui,
        p,
        aurora_i18n::tr!("import-preview-card"),
        aurora_i18n::tr!("import-preview-card-help"),
        |ui| {
            bases(ui, p, &mut entry.player, animation, 0.0);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(104.0, 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(RichText::new(aurora_i18n::tr!("import-animation-model")).color(p.muted).size(12.0))
                });
                model_menu(ui, p, id, prefs, &entry.animation_model, possible, true, actions);
            });
            ui.add_space(8.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), TRANSPORT), egui::Sense::hover());
            let mut bar = ui.new_child(egui::UiBuilder::new().id_salt("import_animation_card_transport").max_rect(rect));
            timed = transport(
                &mut bar,
                p,
                id,
                &mut entry.player,
                animation,
                frame,
                active,
                prefs,
                true,
                p.field,
                actions,
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("import-preview-in-world-locked"))
                    .small()
                    .color(p.muted_dim),
            );
        },
    );
    if let Some(timing) = timed {
        apply_timing(entry, timing, actions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The playhead moves from the keyboard too: the scrubber takes the
    /// focus, and Right and Left step it within the animation.
    #[test]
    fn the_playhead_moves_with_the_arrow_keys() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let animation = crate::imports::demo::tail_animation();
        let mut player = crate::imports::animation::Player::default();
        let mut prefs = Preferences::default();
        let id = Uuid::new_v4();
        let scrub = std::cell::Cell::new(None);
        let frame = |events: Vec<egui::Event>, player: &mut crate::imports::animation::Player, prefs: &mut Preferences| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                scrub.set(Some(ui.scope_id().with(("import_animation_scrub", id))));
                let mut actions = Vec::new();
                let _ = transport(ui, &p, id, player, &animation, None, true, prefs, false, p.raised, &mut actions);
            }));
        };
        frame(Vec::new(), &mut player, &mut prefs);
        ctx.memory_mut(|memory| memory.request_focus(scrub.get().expect("scrubber")));
        frame(Vec::new(), &mut player, &mut prefs);
        let key = |key| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        frame(key(egui::Key::ArrowRight), &mut player, &mut prefs);
        let step = animation.duration / 50.0;
        assert!((player.position - step).abs() < 1e-3, "{} vs {step}", player.position);
        frame(key(egui::Key::ArrowLeft), &mut player, &mut prefs);
        frame(key(egui::Key::ArrowLeft), &mut player, &mut prefs);
        assert!(player.position.abs() < 1e-3, "never before the start: {}", player.position);
    }

    /// Ramps that cross meet halfway, and both diamonds are grabbed there,
    /// each on its own side.
    #[test]
    fn crossed_ease_handles_are_grabbed_where_they_are_drawn() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut animation = crate::imports::demo::tail_animation();
        animation.duration = 2.0;
        animation.ease_in = 1.5;
        animation.ease_out = 1.5;
        let mut player = crate::imports::animation::Player::default();
        let mut prefs = Preferences::default();
        let id = Uuid::new_v4();
        crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| {
            let mut actions = Vec::new();
            let _ = transport(
                ui,
                &p,
                id,
                &mut player,
                &animation,
                None,
                true,
                &mut prefs,
                false,
                p.raised,
                &mut actions,
            );
        }));
        let rect = |handle: Handle| {
            ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_animation_handle", id, handle))))
                .expect("handle")
        };
        let (ease_in, ease_out) = (rect(Handle::EaseIn).center().x, rect(Handle::EaseOut).center().x);
        assert!(ease_in < ease_out, "each on its side: {ease_in} {ease_out}");
        assert!(ease_out - ease_in < 14.0, "both at the meeting point: {ease_in} {ease_out}");
    }

    /// The loop's two ends typed to one time are grabbed each on its own
    /// side of where they stand.
    #[test]
    fn coincident_loop_ends_are_grabbed_each_on_its_side() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut animation = crate::imports::demo::tail_animation();
        animation.duration = 2.0;
        animation.looping = true;
        animation.loop_in = 1.0;
        animation.loop_out = 1.0;
        let mut player = crate::imports::animation::Player::default();
        let mut prefs = Preferences::default();
        let id = Uuid::new_v4();
        crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| {
            let mut actions = Vec::new();
            let _ = transport(
                ui,
                &p,
                id,
                &mut player,
                &animation,
                None,
                true,
                &mut prefs,
                false,
                p.raised,
                &mut actions,
            );
        }));
        let rect = |handle: Handle| {
            ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_animation_handle", id, handle))))
                .expect("handle")
        };
        let (start, end) = (rect(Handle::LoopIn).center().x, rect(Handle::LoopOut).center().x);
        assert!(end - start >= 10.0, "two targets: {start} {end}");
        assert!(end - start < 14.0, "both where the ends stand: {start} {end}");
    }

    /// A paused animation stays paused when its timing is dragged.
    #[test]
    fn a_timing_edit_keeps_a_paused_animation_paused() {
        let animation = crate::imports::demo::tail_animation();
        let mut entry = Entry::new(
            "tail.anim".into(),
            Ok(Source::Animation {
                bytes: Arc::new(Vec::new()),
                animation: Arc::new(animation.clone()),
                bvh: None,
            }),
            Default::default(),
        );
        let rig = crate::scene::anim::Rig::new(
            &aurora_assets::Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml()).expect("skeleton"),
        );
        entry.player.bound = Some(Arc::new(crate::scene::anim::BoundAnim::bind(animation.clone(), &rig)));
        let timing = Timing {
            loop_in: animation.loop_in,
            loop_out: animation.loop_out,
            ease_in: 0.2,
            ease_out: 0.2,
            settled: true,
        };
        for (playing, plays) in [(false, false), (true, true)] {
            entry.player.playing = playing;
            let mut actions = Vec::new();
            apply_timing(&mut entry, timing, &mut actions);
            assert_eq!(matches!(actions.as_slice(), [Action::Play(_, true)]), plays, "playing: {playing}");
        }
    }

    /// Play after a timing edit made while paused binds the animation again
    /// with the new timing, and goes on from where it stood.
    #[test]
    fn play_after_a_paused_timing_edit_binds_the_new_timing() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let original = crate::imports::demo::tail_animation();
        let rig = crate::scene::anim::Rig::new(
            &aurora_assets::Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml()).expect("skeleton"),
        );
        let mut player = crate::imports::animation::Player::default();
        player.bound = Some(Arc::new(crate::scene::anim::BoundAnim::bind(original.clone(), &rig)));
        player.seek(0.3);
        let mut edited = original.clone();
        edited.loop_out = (edited.loop_out * 0.5).max(edited.loop_in);
        edited.ease_in += 0.1;
        let mut prefs = Preferences::default();
        let id = Uuid::new_v4();
        let mut actions = Vec::new();
        let mut frame = |events: Vec<egui::Event>, actions: &mut Vec<Action>, player: &mut crate::imports::animation::Player| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 300.0))),
                events,
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                let _ = transport(ui, &p, id, player, &edited, None, true, &mut prefs, false, p.raised, actions);
            }));
        };
        frame(Vec::new(), &mut actions, &mut player);
        let play = ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("import_animation_play", id))))
            .expect("play drawn");
        let button = |pressed| egui::Event::PointerButton {
            pos: play.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            vec![egui::Event::PointerMoved(play.center()), button(true)],
            &mut actions,
            &mut player,
        );
        frame(vec![button(false)], &mut actions, &mut player);
        assert!(
            matches!(actions.as_slice(), [Action::Play(target, true)] if *target == id),
            "bound again"
        );
        assert_eq!(player.resume_at, Some(0.3));
        assert!(!player.playing, "the old binding is not resumed");
    }
}
