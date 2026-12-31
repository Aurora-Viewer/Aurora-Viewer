//! The lights' row of the Director's timeline strip and the "Light change"
//! section of its window (`director::lights`): the moments the studio lights of
//! the track change, each with its fade, under the camera's keyframes and on
//! the same seconds. What a change does to a light is set in the Studio lights
//! window (`ui::viewfinder::placed_lights`). Aurora's own.
//!
//! On the row: a dot where a change begins (click: select; drag: move in time;
//! Shift + drag: the later ones too), the bar of its fade behind it (its end
//! dragged: the fade), and the playhead, held anywhere else as on the ruler.

use super::director::{Action, LANE_H, Live, clock, text_button_size};
use super::director_ruler::{View, mark};
use super::widgets::{self, ActionKind};
use crate::camera::track;
use crate::director::Director;
use crate::director::lights::{FADE, MAX_CHANGES, Strength, TrackLights};
use crate::snapshot::placed_lights::{Kind, Tint};
use crate::theme::Palette;
use aurora_i18n::{number, tr};
use egui::{Color32, Id, Pos2, Rect, RichText, Sense, Stroke, Vec2, pos2};

/// The height of the row.
pub const ROW_H: f32 = 30.0;
/// The room between the camera's row and this one.
pub const GAP: f32 = 4.0;
/// Half a change's dot, and how thick the bar of its fade is.
const DOT: f32 = 6.0;
const BAR: f32 = 6.0;
/// The end of a bar is held this far from its dot at least.
const OPEN: f32 = 12.0;
/// What does not play, against what does; and how late past the last keyframe
/// that is (seconds): a change laid on it plays.
const DIMMED: f32 = 0.45;
const PAST: f64 = 1e-3;

/// Where the ruler lays its seconds, for the lights' row to have the same.
#[derive(Debug, Clone, Copy)]
pub struct Lane {
    pub rect: Rect,
    /// The first second shown, and how wide they all are.
    pub left: f32,
    pub width: f32,
    pub view: View,
    /// The seconds of the ruler unzoomed.
    pub full: f32,
}

/// The ruler keeps the seconds it had (their number, unzoomed) while something
/// of either row is dragged: a track that grows under the pointer would move
/// the very marks the pointer aims at.
pub fn held_span_id() -> Id {
    Id::unique("director_ruler_span")
}

fn dot_id(index: usize) -> Id {
    Id::unique(("director_light", index))
}

fn end_id(index: usize) -> Id {
    Id::unique(("director_light_end", index))
}

fn row_id() -> Id {
    Id::unique("director_light_row")
}

/// The row is there: the track has light changes, or there is a light to make
/// the first with.
pub fn shown(d: &Director, live: &Live) -> bool {
    live.lights > 0 || !d.track.lights.is_empty()
}

/// The name of change `index`: the Start, or its number.
pub fn name(index: usize) -> String {
    match index {
        0 => tr!("director-light-start").to_owned(),
        _ => tr!("director-light-number", number = index).to_string(),
    }
}

/// The change that a window edits: its name and its time (seconds).
pub fn title(index: usize, time: f64) -> String {
    if index == 0 {
        return tr!("director-light-start-line").to_owned();
    }
    tr!("director-light-at", name = name(index), time = clock(time as f32, true)).to_string()
}

/// What change `index` does, a line for each light it sets; the Start, how each
/// light is as the film begins.
pub fn describe(lights: &TrackLights, index: usize) -> Vec<String> {
    let line = |slot: u8, strength: Option<Strength>, tint: Option<Tint>| {
        // (a cloud that was a light below 0 is at the 0 its slider shows)
        let kind = lights.lights().iter().find(|l| l.slot == slot).map_or(Kind::Bulb, |l| l.kind);
        let strength = strength.map(|s| {
            if s.on {
                format!("{}%", number(f64::from(s.level(kind) * 100.0), 0))
            } else {
                tr!("photo-vf-off").to_owned()
            }
        });
        let color = tint.map(|tint| match tint {
            Tint::Kelvin(k) => format!("{} K", number(f64::from(k), 0)),
            Tint::Rgb([r, g, b]) => format!("#{r:02X}{g:02X}{b:02X}"),
        });
        let values = match (strength, color) {
            (Some(strength), Some(color)) => tr!("director-light-values", strength = strength, color = color).to_string(),
            (one, other) => one.or(other).unwrap_or_default(),
        };
        let light = tr!("photo-placed-number", number = i64::from(slot) + 1);
        tr!("director-light-sets", light = light, values = values).to_string()
    };
    if index == 0 {
        let start = lights.lights().iter();
        return start.map(|l| line(l.slot, Some(Strength::of(l)), Some(l.tint))).collect();
    }
    let sets = lights.changes().get(index).into_iter().flat_map(|c| &c.sets);
    sets.map(|set| line(set.light, set.strength, set.tint)).collect()
}

/// The width of the row's button, in any language.
pub fn button_w(ui: &egui::Ui) -> f32 {
    let content = widgets::action_button_keyed_content(ui, "bulb-filled", tr!("director-light-change"), None);
    (content + widgets::KEYED_PAD).ceil()
}

/// "Light change", its right side at `right`: one at the playhead, or the one
/// there is.
fn add_button(ui: &mut egui::Ui, p: &Palette, d: &Director, live: &Live, right: Pos2, actions: &mut Vec<Action>) {
    let lights = &d.track.lights;
    let room = lights.changes().len() < MAX_CHANGES || lights.near(f64::from(d.time)).is_some();
    let tip = if live.restricted {
        tr!("director-restricted").to_owned()
    } else if room {
        tr!("director-light-change-tip").to_owned()
    } else {
        tr!("director-light-full", most = MAX_CHANGES).to_string()
    };
    let size = Vec2::new(button_w(ui), ROW_H);
    let place = Rect::from_min_size(right - Vec2::new(size.x, ROW_H / 2.0), size);
    let label = tr!("director-light-change");
    let enabled = room && !live.restricted;
    let button = ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
        widgets::action_button_if(ui, p, "bulb-filled", label, ActionKind::Flat, size, enabled)
    });
    if button.inner.on_hover_text(&tip).on_disabled_hover_text(&tip).clicked() {
        actions.push(Action::LightChange);
    }
}

/// Where a drag of the row's marks takes the one that is `at` (seconds): as far
/// from the pointer as where it was grabbed, and no further than the seconds
/// shown: out of them, it would not be drawn and the view would run after it.
/// None when it is not dragged.
fn dragged(ui: &egui::Ui, response: &egui::Response, at: f64, lane: &Lane) -> Option<f64> {
    let grab = Id::unique("director_light_grab");
    let time_at = |x: f32| f64::from(lane.view.time_at(x, lane.left, lane.width));
    let shown = f64::from(lane.view.start)..=f64::from(lane.view.start + lane.view.span);
    if response.drag_started()
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        ui.data_mut(|data| data.insert_temp(grab, time_at(from.x) - at));
    }
    let pointer = response.interact_pointer_pos().filter(|_| response.dragged())?;
    let off = ui.data(|data| data.get_temp::<f64>(grab)).unwrap_or_default();
    Some((time_at(pointer.x) - off).clamp(*shown.start(), *shown.end()))
}

/// The row, under the camera's (`lane`): the button at the end of the left
/// column (`left`: its right side), then the light changes and the playhead.
pub fn row(ui: &mut egui::Ui, p: &Palette, d: &mut Director, live: &Live, lane: &Lane, left: f32, actions: &mut Vec<Action>) {
    let (band, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::hover());
    add_button(ui, p, d, live, pos2(left, band.center().y), actions);
    let strip = Rect::from_x_y_ranges(lane.rect.x_range(), band.y_range());
    let middle = strip.center().y;
    let Lane { view, left, width, .. } = *lane;
    let x_of = |time: f64| view.x_of(time as f32, left, width);
    let painter = ui.painter_at(strip);
    let field = Rect::from_center_size(strip.center(), Vec2::new(strip.width(), LANE_H));
    painter.rect_filled(field, ui.visuals().widgets.inactive.corner_radius, p.field);

    // the playhead held anywhere on the row, as on the ruler (the changes, laid
    // over it below, take their own clicks)
    let background = ui.interact(strip, row_id(), Sense::click_and_drag());
    if let Some(pointer) = background.interact_pointer_pos().filter(|_| background.is_pointer_button_down_on()) {
        let time = view.time_at(pointer.x, left, width);
        if live.restricted {
            d.time = time;
        } else {
            d.scrub(time);
        }
    }

    let later = ui.input(|i| i.modifiers.shift);
    let end = f64::from(d.track.duration());
    let changes: Vec<(f64, f64)> = d.track.lights.changes().iter().map(|c| (c.time, f64::from(c.fade))).collect();
    let mut held = false;
    // what is past the last keyframe does not play: dimmed
    let played = |color: Color32, time: f64| if time > end + PAST { color.gamma_multiply(DIMMED) } else { color };
    let mut opened = None;
    for (index, &(time, fade)) in changes.iter().enumerate().skip(1) {
        let over = time + fade;
        if over < f64::from(view.start) || time > f64::from(view.start + view.span) {
            continue;
        }
        let bar = |from: f64, to: f64, color: Color32| {
            let bar = Rect::from_x_y_ranges(x_of(from)..=x_of(to), middle - BAR / 2.0..=middle + BAR / 2.0);
            painter.rect_filled(bar, 0.0, color);
        };
        let color = p.violet.gamma_multiply(0.7);
        let cut = end.clamp(time, over);
        bar(time, cut, color);
        bar(cut, over, color.gamma_multiply(DIMMED));
        // its end, held beside the dot at the nearest, for a fade of nothing;
        // where the row cuts the bar is not its end
        let at = x_of(over).max(x_of(time) + OPEN);
        if !view.contains(time as f32) || !view.contains(over as f32) || at > strip.right() {
            continue;
        }
        let hit = Rect::from_center_size(pos2(at, middle), Vec2::new(8.0, LANE_H + 6.0));
        let response = ui
            .interact(hit, end_id(index), Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if let Some(to) = dragged(ui, &response, over, lane) {
            held = true;
            d.track.lights.set_fade(index, (to - time) as f32);
            opened = Some(index);
        } else if response.clicked() {
            opened = Some(index);
        }
        let selected = d.light_change() == Some(index);
        if selected || response.hovered() || response.dragged() {
            let (color, _) = mark(p, selected, true);
            let mark = Rect::from_center_size(pos2(at, middle), Vec2::new(2.0, LANE_H - 4.0));
            painter.rect_filled(mark, 0.0, played(color, over));
        }
    }
    let mut moved = None;
    for (index, &(time, _)) in changes.iter().enumerate() {
        if !view.contains(time as f32) {
            continue;
        }
        let center = pos2(x_of(time), middle);
        let hit = Rect::from_center_size(center, Vec2::new(DOT * 2.0 + 4.0, LANE_H + 6.0));
        let response = ui.interact(hit, dot_id(index), Sense::click_and_drag());
        if let Some(to) = dragged(ui, &response, time, lane) {
            held = true;
            if later {
                d.track.lights.move_from(index, to);
            } else {
                d.track.lights.set_time(index, to);
            }
            moved = Some(index);
        } else if response.clicked() {
            moved = Some(index);
        }
        let (color, larger) = mark(p, d.light_change() == Some(index), response.hovered());
        painter.circle_filled(center, DOT + larger, played(color, time));
        // (its words are made for the one hovered alone)
        if !held && response.hovered() {
            response.on_hover_text(tip(d, index));
        }
    }
    // the one that is moved or whose fade is set is the one selected, and the
    // playhead stays on it
    if let Some(index) = moved.or(opened) {
        d.select_light(index);
    }
    if held {
        ui.data_mut(|data| data.insert_temp(held_span_id(), lane.full));
    }
    // the playhead crosses both rows
    if view.contains(d.time) {
        let x = view.x_of(d.time, left, width);
        ui.painter()
            .line_segment([pos2(x, lane.rect.bottom()), pos2(x, strip.bottom())], Stroke::new(2.0, p.teal));
    }
}

/// What hovering a change tells.
fn tip(d: &Director, index: usize) -> String {
    let lights = &d.track.lights;
    let Some(change) = lights.changes().get(index) else {
        return String::new();
    };
    let told = describe(lights, index);
    if index == 0 {
        return std::iter::once(title(0, 0.0)).chain(told).collect::<Vec<_>>().join("\n");
    }
    let (time, fade) = (clock(change.time as f32, true), f64::from(change.fade));
    let mut lines = vec![tr!("director-light-at-fade", name = name(index), time = time, fade = number(fade, 1)).to_string()];
    if told.is_empty() {
        lines.push(tr!("director-light-nothing").to_owned());
    }
    lines.extend(told);
    lines.push(tr!("director-light-hint").to_owned());
    let end = f64::from(d.track.duration()) + PAST;
    if change.time > end {
        lines.push(tr!("director-light-past").to_owned());
    } else if change.time + fade > end {
        lines.push(tr!("director-light-cut").to_owned());
    }
    lines.join("\n")
}

/// The "Light change" section of the Track tab: the one selected, its time, its
/// fade and what it does, the way to the lights it sets, and the ways to take
/// it away, or all of them.
pub fn section(ui: &mut egui::Ui, p: &Palette, d: &mut Director, actions: &mut Vec<Action>) {
    let size = text_button_size(ui);
    let muted = |text: &str| egui::Label::new(RichText::new(text).size(12.0).color(p.muted)).wrap();
    if let Some(index) = d.light_change() {
        if index > 0 {
            time_rows(ui, p, d, index);
        }
        let told = describe(&d.track.lights, index);
        if told.is_empty() && index > 0 {
            ui.add(muted(tr!("director-light-nothing")));
        }
        for line in told {
            ui.add(egui::Label::new(RichText::new(line).size(12.5).color(p.ink)).wrap());
        }
        ui.horizontal_wrapped(|ui| {
            if widgets::action_button(ui, p, "bulb-filled", tr!("photo-placed-title"), ActionKind::Flat, size).clicked() {
                actions.push(Action::ShowLights);
            }
            let (bin, label) = ("trash-filled", tr!("director-delete"));
            if widgets::action_button_if(ui, p, bin, label, ActionKind::FlatDanger, size, removable(d, index))
                .on_disabled_hover_text(tr!("director-light-start-last"))
                .clicked()
            {
                d.remove_selected();
            }
        });
    } else {
        ui.add(muted(tr!("director-light-none")));
    }
    if d.track.lights.is_empty() {
        return;
    }
    let all = tr!("director-light-remove-all");
    if widgets::action_button(ui, p, "trash-x-filled", all, ActionKind::FlatDanger, size)
        .on_hover_text(tr!("director-light-remove-all-tip"))
        .clicked()
    {
        d.track.lights.clear();
        d.light = None;
    }
}

/// The Start goes last.
pub fn removable(d: &Director, index: usize) -> bool {
    index > 0 || d.track.lights.changes().len() == 1
}

fn time_rows(ui: &mut egui::Ui, p: &Palette, d: &mut Director, index: usize) {
    let Some((mut time, mut fade)) = d.track.lights.changes().get(index).map(|c| (c.time, c.fade)) else {
        return;
    };
    widgets::form_row(ui, p, tr!("director-key-time"), |ui| {
        // (typed, it counts once it is whole: the first digit of "12" is before
        // the change before this one, and would be put right at once; nor is one
        // that a longer track pushed out of the range moved by being shown)
        let field = egui::DragValue::new(&mut time)
            .update_while_editing(false)
            .clamp_existing_to_range(false)
            .speed(0.05)
            .range(0.0..=f64::from(track::MAX_TIME))
            .fixed_decimals(1)
            .custom_parser(aurora_i18n::parse_number)
            .suffix(" s");
        if ui.add(field).changed() {
            d.track.lights.set_time(index, time);
            d.select_light(index);
        }
    });
    widgets::form_row(ui, p, tr!("director-light-fade"), |ui| {
        let field = egui::DragValue::new(&mut fade)
            .speed(0.05)
            .range(FADE)
            .fixed_decimals(1)
            .custom_parser(aurora_i18n::parse_number)
            .suffix(" s");
        if ui.add(field).on_hover_text(tr!("director-light-fade-tip")).changed() {
            d.track.lights.set_fade(index, fade);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::track::Pose;
    use crate::director::lights::MIN_GAP;
    use crate::director::lights::desk::{Side, clear_away, lay};
    use crate::director::{History, Mode};
    use crate::snapshot::placed_lights::{PlacedLight, PlacedLights};
    use crate::ui::director::{ask_clear, clear_prompt, keys, let_go, timeline, undo_keys};
    use crate::ui::widgets::elide_tests::{Frames, Text};
    use egui::{Event, Modifiers};
    use glam::Vec3;
    use uuid::Uuid;

    const BOTTOM_TOP: f32 = 840.0;

    fn light(slot: u8) -> PlacedLight {
        PlacedLight {
            slot,
            id: Uuid::from_u128(200 + u128::from(slot)),
            ..Default::default()
        }
    }

    /// Three keyframes, at 0, 3 and 6 s, nothing selected.
    fn three() -> Director {
        let mut d = Director::default();
        for x in [0.0, 6.0, 12.0] {
            d.add_key(Pose::from_view(Vec3::new(x, 0.0, 22.0), Vec3::Y, Vec3::Z, 1.0));
        }
        d.selected = None;
        d
    }

    /// The same with two lights, which change at 3 s and at 5 s, over 1 s.
    fn lit() -> Director {
        let mut d = three();
        for time in [3.0, 5.0] {
            d.time = time;
            d.add_light_change(&[light(0), light(1)]).expect("room");
        }
        (d.light, d.time) = (None, 0.0);
        d
    }

    /// What `edit` does to a light, set in change `index`.
    fn set(d: &mut Director, index: usize, edit: impl FnOnce(&mut PlacedLight)) {
        d.select_light(index);
        let (mut own, mut open) = (PlacedLights::default(), Some(0));
        let laid = lay(d, open, &mut own);
        edit(own.current().expect("the first"));
        clear_away(laid, d, &mut open, &mut own);
    }

    /// The strip over a window, frame after frame.
    struct Strip {
        frames: Frames,
        p: Palette,
        d: Director,
        live: Live,
        actions: Vec<Action>,
        texts: Vec<Text>,
    }

    impl Strip {
        fn new(d: Director, lights: usize) -> Self {
            let mut frames = Frames::new();
            frames.screen_size = Vec2::new(1600.0, 900.0);
            let theme = crate::theme::Theme::default();
            theme.apply(&frames.ctx, 1.0);
            let live = Live {
                lights,
                ..crate::ui::director::tests::live()
            };
            let p = theme.palette();
            let (actions, texts) = (Vec::new(), Vec::new());
            let mut strip = Self {
                frames,
                p,
                d,
                live,
                actions,
                texts,
            };
            strip.settle();
            strip
        }

        fn frame(&mut self, events: Vec<Event>) {
            let Self {
                frames,
                p,
                d,
                live,
                actions,
                texts,
            } = self;
            *texts = frames.run(events, |ui| {
                timeline(ui.ctx(), p, d, BOTTOM_TOP, live, actions);
            });
        }

        fn settle(&mut self) {
            for _ in 0..4 {
                self.frame(Vec::new());
            }
        }

        fn rect(&self) -> Rect {
            let area = Id::unique("director_timeline");
            self.frames.ctx.memory(|m| m.area_rect(area)).expect("the strip")
        }

        fn at(&self, id: Id) -> Pos2 {
            self.frames.ctx.read_response(id).expect("drawn").rect.center()
        }

        fn text(&self, source: &str) -> Option<Pos2> {
            self.texts.iter().find(|t| t.source == source).map(|t| t.rect.center())
        }

        /// Points a second.
        fn scale(&self) -> f32 {
            (self.at(dot_id(2)).x - self.at(dot_id(1)).x) / 2.0
        }

        fn button(at: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
            Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            }
        }

        fn click(&mut self, at: Pos2) {
            self.drag(at, Vec2::ZERO, Modifiers::NONE);
        }

        /// Pressed at `from`, moved by `by` in ten steps, then let go.
        fn drag(&mut self, from: Pos2, by: Vec2, mods: Modifiers) {
            self.frame(vec![Event::ModifiersChanged(mods), Event::PointerMoved(from)]);
            self.frame(vec![Self::button(from, true, mods)]);
            for step in 1..=10 {
                if by != Vec2::ZERO {
                    self.frame(vec![Event::PointerMoved(from + by * step as f32 / 10.0)]);
                }
            }
            self.frame(vec![Self::button(from + by, false, mods), Event::ModifiersChanged(Modifiers::NONE)]);
            self.frame(Vec::new());
        }

        fn times(&self) -> Vec<f64> {
            self.d.track.lights.changes().iter().map(|c| c.time).collect()
        }
    }

    #[track_caller]
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 0.06, "{a} is not {b}");
    }

    #[test]
    fn without_a_light_the_strip_is_as_before() {
        let mut strip = Strip::new(three(), 0);
        let before = strip.rect();
        let label = tr!("director-light-change");
        assert!(strip.text(label).is_none() && strip.frames.ctx.read_response(row_id()).is_none());
        // the first light placed around: the row comes, under the camera's
        strip.live.lights = 1;
        strip.settle();
        let after = strip.rect();
        assert_eq!((after.x_range(), after.bottom()), (before.x_range(), before.bottom()));
        assert!((after.height() - before.height() - ROW_H - GAP).abs() < 1.0, "{before:?} {after:?}");
        let button = strip.text(label).expect("the button");
        assert!((button.y - strip.at(row_id()).y).abs() < 1.0);
        // none around any more, but the track has its own: it stays
        strip.d = lit();
        strip.live.lights = 0;
        strip.settle();
        assert!(strip.text(label).is_some());
    }

    #[test]
    fn the_button_asks_for_a_light_change() {
        let mut strip = Strip::new(three(), 1);
        let button = strip.text(tr!("director-light-change")).expect("the button");
        strip.live.restricted = true;
        strip.click(button);
        assert_eq!(strip.actions, [], "RLVa keeps the track from the view");
        strip.live.restricted = false;
        strip.click(button);
        assert_eq!(strip.actions, [Action::LightChange]);
        // as many as there can be: on one of them, it selects it
        strip.actions.clear();
        for i in 1..MAX_CHANGES {
            strip.d.time = i as f32;
            strip.d.add_light_change(&[light(0)]);
        }
        (strip.d.light, strip.d.time) = (None, 0.5);
        strip.click(button);
        assert_eq!(strip.actions, []);
        strip.d.time = 7.0;
        strip.click(button);
        assert_eq!(strip.actions, [Action::LightChange]);
    }

    #[test]
    fn a_click_selects_and_moves_the_playhead() {
        let mut strip = Strip::new(lit(), 0);
        let (dot, key) = (strip.at(dot_id(2)), strip.at(Id::unique(("director_ruler_key", 1))));
        strip.click(dot);
        assert_eq!((strip.d.light_change(), strip.d.time, strip.d.selected), (Some(2), 5.0, None));
        strip.click(key);
        assert_eq!((strip.d.light, strip.d.time, strip.d.selected), (None, 3.0, Some(1)));
        let start = strip.at(dot_id(0));
        strip.click(start);
        assert_eq!((strip.d.light_change(), strip.d.selected), (Some(0), None));
        assert!(strip.actions.is_empty());
    }

    #[test]
    fn dragging_moves_it_between_its_neighbours() {
        let mut strip = Strip::new(lit(), 0);
        let (dot, second) = (strip.at(dot_id(1)), strip.scale());
        // (grabbed beside its middle: it does not jump to the pointer)
        strip.drag(dot + Vec2::new(4.0, 2.0), Vec2::new(second, 0.0), Modifiers::NONE);
        close(strip.times()[1], 4.0);
        assert_eq!(strip.d.light_change(), Some(1), "selected, the playhead on it");
        close(f64::from(strip.d.time), 4.0);
        let dot = strip.at(dot_id(1));
        strip.drag(dot, Vec2::new(3.0 * second, 0.0), Modifiers::NONE);
        assert!((strip.times()[1] - (5.0 - MIN_GAP)).abs() < 1e-6, "{:?}", strip.times());
        // the Start stays where the film begins, and the camera's row as it was
        let start = strip.at(dot_id(0));
        strip.drag(start, Vec2::new(second, 0.0), Modifiers::NONE);
        assert_eq!(strip.times()[0], 0.0);
        assert_eq!(strip.d.track.duration(), 6.0);
    }

    #[test]
    fn shift_takes_the_later_ones_along() {
        let mut strip = Strip::new(lit(), 0);
        let (dot, second) = (strip.at(dot_id(1)), strip.scale());
        strip.drag(dot, Vec2::new(3.0 * second, 0.0), Modifiers::SHIFT);
        close(strip.times()[1], 6.0);
        close(strip.times()[2], 8.0);
        assert_eq!(strip.d.light_change(), Some(1));
    }

    #[test]
    fn a_fade_of_nothing_can_be_opened() {
        let mut d = lit();
        d.track.lights.set_fade(1, 0.0);
        let mut strip = Strip::new(d, 0);
        let (dot, end, second) = (strip.at(dot_id(1)), strip.at(end_id(1)), strip.scale());
        assert!(end.x - dot.x >= 11.0, "beside the dot");
        strip.drag(end, Vec2::new(1.5 * second, 0.0), Modifiers::NONE);
        let change = &strip.d.track.lights.changes()[1];
        close(f64::from(change.fade), 1.5);
        assert_eq!((change.time, strip.d.light_change()), (3.0, Some(1)));
        // and closed again
        let end = strip.at(end_id(1));
        strip.drag(end, Vec2::new(-4.0 * second, 0.0), Modifiers::NONE);
        assert_eq!(strip.d.track.lights.changes()[1].fade, 0.0);
    }

    #[test]
    fn the_row_holds_the_playhead_too() {
        let mut strip = Strip::new(lit(), 0);
        let at = pos2(strip.at(dot_id(0)).x + 1.5 * strip.scale(), strip.at(row_id()).y);
        for (restricted, mode) in [(false, Mode::Scrubbing), (true, Mode::Editing)] {
            strip.live.restricted = restricted;
            strip.d.time = 0.0;
            strip.frame(vec![Event::PointerMoved(at)]);
            strip.frame(vec![Strip::button(at, true, Modifiers::NONE)]);
            strip.frame(Vec::new());
            assert_eq!(strip.d.mode, mode, "restricted: {restricted}");
            close(f64::from(strip.d.time), 1.5);
            strip.frame(vec![Strip::button(at, false, Modifiers::NONE)]);
            strip.frame(Vec::new());
            assert_eq!(strip.d.mode, Mode::Editing);
        }
        assert_eq!(strip.times(), [0.0, 3.0, 5.0]);
    }

    /// Zoomed in on either row, a second is at the same place on both, and a
    /// drag keeps the zoom.
    #[test]
    fn both_rows_keep_the_same_seconds_when_zoomed() {
        let mut strip = Strip::new(lit(), 0);
        strip.d.time = 3.0;
        let key = |strip: &Strip, i: usize| strip.at(Id::unique(("director_ruler_key", i)));
        let whole = strip.scale();
        let over = strip.at(dot_id(1));
        strip.frame(vec![Event::PointerMoved(over)]);
        strip.frame(vec![Event::Zoom(2.0)]);
        strip.frame(Vec::new());
        let zoomed = strip.scale();
        assert!((zoomed / whole - 2.0).abs() < 0.01, "{whole} then {zoomed}");
        let same = |strip: &Strip| (key(strip, 1).x - strip.at(dot_id(1)).x).abs() < 0.1;
        assert!(same(&strip));
        // the last keyframe dragged later, then the last light change
        let from = key(&strip, 2);
        strip.drag(from, Vec2::new(0.5 * zoomed, 0.0), Modifiers::NONE);
        close(f64::from(strip.d.track.duration()), 6.5);
        assert!((strip.scale() - zoomed).abs() < 0.6, "{zoomed} then {}", strip.scale());
        let from = strip.at(dot_id(2));
        let scale = strip.scale();
        strip.drag(from, Vec2::new(0.5 * scale, 0.0), Modifiers::NONE);
        close(strip.times()[2], 5.5);
        assert!(same(&strip));
    }

    /// Delete with a dot held takes that one alone: the next one, in its place
    /// on the row, is not in the hand. And what is undone stays undone.
    #[test]
    fn a_key_lets_go_of_what_is_held() {
        for (delete, left) in [(true, vec![0.0, 5.0]), (false, vec![0.0, 3.0, 5.0])] {
            let mut strip = Strip::new(lit(), 0);
            let mut history = History::default();
            history.observe(&strip.d, true);
            let (dot, second) = (strip.at(dot_id(1)), strip.scale());
            strip.frame(vec![Event::PointerMoved(dot)]);
            strip.frame(vec![Strip::button(dot, true, Modifiers::NONE)]);
            let held = dot + Vec2::new(second, 0.0);
            for step in [0.5, 1.0] {
                strip.frame(vec![Event::PointerMoved(dot + Vec2::new(step * second, 0.0))]);
            }
            close(strip.times()[1], 4.0);
            if delete {
                strip.d.remove_selected();
            } else {
                assert!(history.undo(&mut strip.d));
            }
            let_go(&strip.frames.ctx);
            for by in [4.0, 8.0] {
                strip.frame(vec![Event::PointerMoved(held + Vec2::new(by, 0.0))]);
            }
            assert_eq!(strip.times(), left, "delete: {delete}");
            strip.frame(vec![Strip::button(held, false, Modifiers::NONE)]);
            assert_eq!(strip.times(), left);
        }
    }

    /// The Time field shows a change that a longer track pushed out of its own
    /// range, and leaves it there until it is used.
    #[test]
    fn the_section_moves_no_change_by_showing_it() {
        let mut d = lit();
        for (i, time) in [(1, 0.5), (2, 1.0)] {
            d.track.set_time(i, time);
        }
        d.track.set_duration(1800.0);
        let times: Vec<f64> = d.track.lights.changes().iter().map(|c| c.time).collect();
        assert_eq!(times, [0.0, 5400.0, 9000.0]);
        d.select_light(2);
        let mut strip = Strip::new(d, 0);
        for _ in 0..3 {
            section_frame(&mut strip, Vec::new());
        }
        assert_eq!(strip.times(), times);
    }

    /// The second at the right edge of the row.
    fn edge(strip: &Strip) -> f64 {
        let row = strip.frames.ctx.read_response(row_id()).expect("drawn").rect;
        let (dot, scale) = (strip.at(dot_id(1)).x, strip.scale());
        strip.times()[1] + f64::from((row.right() - crate::ui::director::RULER_PAD - dot) / scale)
    }

    /// Zoomed in, a dot held off its middle and taken past the edge stays at
    /// the edge: it neither leaves the view nor runs ahead of the pointer.
    #[test]
    fn a_change_dragged_past_the_edge_stays_at_the_edge() {
        let mut strip = Strip::new(lit(), 0);
        strip.d.time = 3.0;
        let over = strip.at(dot_id(1));
        strip.frame(vec![Event::PointerMoved(over)]);
        strip.frame(vec![Event::Zoom(1.5)]);
        strip.frame(Vec::new());
        let last = edge(&strip);
        assert!(last < 11.0, "{last}: zoomed");
        let from = strip.at(dot_id(2)) - Vec2::new(4.0, 0.0);
        strip.drag(from, Vec2::new(3000.0, 0.0), Modifiers::NONE);
        close(strip.times()[2], last);
        assert!(strip.times()[2] <= last + 1e-3, "{} past {last}", strip.times()[2]);
        assert!(strip.frames.ctx.read_response(dot_id(2)).is_some());
    }

    /// The end of a fade is held where it is, not where the row stops: out of
    /// sight, it has no handle.
    #[test]
    fn the_end_of_a_fade_is_held_only_where_it_is() {
        let mut strip = Strip::new(lit(), 0);
        let last = edge(&strip);
        let end = strip.at(end_id(2)) - Vec2::new(3.0, 0.0);
        strip.drag(end, Vec2::new(3000.0, 0.0), Modifiers::NONE);
        let over = |strip: &Strip| 5.0 + f64::from(strip.d.track.lights.changes()[2].fade);
        close(over(&strip), last);
        assert!(over(&strip) <= last + 1e-3, "{} past {last}", over(&strip));
        assert!(strip.frames.ctx.read_response(end_id(2)).is_some());
        strip.d.track.lights.set_fade(2, 60.0);
        strip.settle();
        assert!(strip.frames.ctx.read_response(end_id(2)).is_none());
        // the part that does not play leaves the film its room on the ruler
        close(edge(&strip), last);
    }

    /// A change left past the last keyframe is on the ruler all the same.
    #[test]
    fn the_ruler_goes_as_far_as_the_last_change() {
        let mut d = lit();
        d.track.lights.set_time(2, 40.0);
        let strip = Strip::new(d, 0);
        assert!(strip.at(dot_id(2)).x < strip.at(row_id()).x * 2.0 - strip.rect().left());
        assert!(strip.at(dot_id(2)).x - strip.at(dot_id(1)).x > 300.0);
    }

    #[test]
    fn a_change_tells_what_it_does() {
        let mut d = lit();
        assert!(describe(&d.track.lights, 1).is_empty());
        set(&mut d, 1, |l| (l.brightness, l.tint) = (0.4, Tint::Kelvin(3200.0)));
        set(&mut d, 2, |l| l.on = false);
        let line = |values: &str| {
            tr!(
                "director-light-sets",
                light = tr!("photo-placed-number", number = 1),
                values = values
            )
            .to_string()
        };
        let both = tr!("director-light-values", strength = "40%", color = "3200 K").to_string();
        assert_eq!(describe(&d.track.lights, 1), [line(&both)]);
        assert_eq!(describe(&d.track.lights, 2), [line(tr!("photo-vf-off"))]);
        set(&mut d, 2, |l| l.tint = Tint::Rgb([154, 60, 255]));
        d.track.lights.unset(2, 0, Side::Strength);
        assert_eq!(describe(&d.track.lights, 2), [line("#9A3CFF")]);
        // below 0 a cloud has nothing to take: it is told as its slider shows it
        set(&mut d, 2, |l| l.brightness = -0.5);
        let below = format!("{}%", number(-50.0, 0));
        assert!(describe(&d.track.lights, 2)[0].contains(&below));
        set(&mut d, 0, |l| (l.kind, l.brightness) = (Kind::Bokeh, -0.5));
        for change in [0, 2] {
            let told = &describe(&d.track.lights, change)[0];
            assert!(told.contains(&format!("{}%", number(0.0, 0))) && !told.contains(&below), "{told}");
        }
        // the Start: every light, as the film begins
        assert_eq!(describe(&d.track.lights, 0).len(), 2);
        assert!(describe(&d.track.lights, 99).is_empty());
    }

    /// The section in a window 316 points wide.
    fn section_frame(strip: &mut Strip, events: Vec<Event>) {
        let Strip {
            frames,
            p,
            d,
            actions,
            texts,
            ..
        } = strip;
        *texts = frames.run(events, |ui| {
            ui.set_width(316.0);
            section(ui, p, d, actions);
        });
    }

    /// Drag the field after `label` by `by` points.
    fn drag_field(strip: &mut Strip, label: &str, by: f32) {
        section_frame(strip, Vec::new());
        section_frame(strip, Vec::new());
        let row = strip.text(label).expect("the row").y;
        let field = strip
            .texts
            .iter()
            .find(|t| (t.rect.center().y - row).abs() < 6.0 && t.source != label);
        let from = field.expect("its field").rect.center();
        let none = Modifiers::NONE;
        section_frame(strip, vec![Event::PointerMoved(from)]);
        section_frame(strip, vec![Strip::button(from, true, none)]);
        for step in 1..=10 {
            section_frame(strip, vec![Event::PointerMoved(from + Vec2::new(by * step as f32 / 10.0, 0.0))]);
        }
        section_frame(strip, vec![Strip::button(from + Vec2::new(by, 0.0), false, none)]);
        section_frame(strip, Vec::new());
    }

    #[test]
    fn the_section_sets_the_time_and_the_fade() {
        let mut d = lit();
        d.select_light(1);
        let mut strip = Strip::new(d, 0);
        drag_field(&mut strip, tr!("director-key-time"), 20.0);
        let time = strip.times()[1];
        assert!(time > 3.2 && time < 5.0, "{time}");
        assert_eq!((strip.d.light_change(), f64::from(strip.d.time)), (Some(1), f64::from(time as f32)));
        drag_field(&mut strip, tr!("director-light-fade"), 20.0);
        assert!(strip.d.track.lights.changes()[1].fade > 1.2);
        assert_eq!(strip.times()[1], time);
        // it says what the change does, or that it does nothing yet
        assert!(strip.text(tr!("director-light-nothing")).is_some());
        set(&mut strip.d, 1, |l| l.on = false);
        section_frame(&mut strip, Vec::new());
        section_frame(&mut strip, Vec::new());
        assert!(strip.text(tr!("director-light-nothing")).is_none());
        let told = describe(&strip.d.track.lights, 1);
        assert!(strip.text(&told[0]).is_some());
        // the way to the lights, then Delete
        let lights = strip.text(tr!("photo-placed-title")).expect("the button");
        for at in [lights, strip.text(tr!("director-delete")).expect("Delete")] {
            for pressed in [true, false] {
                section_frame(
                    &mut strip,
                    vec![Event::PointerMoved(at), Strip::button(at, pressed, Modifiers::NONE)],
                );
            }
        }
        assert_eq!(strip.actions, [Action::ShowLights]);
        assert_eq!((strip.times(), strip.d.track.len()), (vec![0.0, 5.0], 3));
    }

    /// Typed, a time counts once it is whole: its first digit alone would be out
    /// of the way of the change before, and be changed under the next one.
    #[test]
    fn a_time_can_be_typed() {
        let mut d = lit();
        d.select_light(2);
        let mut strip = Strip::new(d, 0);
        section_frame(&mut strip, Vec::new());
        section_frame(&mut strip, Vec::new());
        let row = strip.text(tr!("director-key-time")).expect("the row").y;
        let field = strip
            .texts
            .iter()
            .find(|t| (t.rect.center().y - row).abs() < 6.0 && t.source != tr!("director-key-time"));
        let at = field.expect("its field").rect.center();
        for pressed in [true, false] {
            section_frame(
                &mut strip,
                vec![Event::PointerMoved(at), Strip::button(at, pressed, Modifiers::NONE)],
            );
        }
        section_frame(&mut strip, Vec::new());
        for digit in ["1", "2"] {
            section_frame(&mut strip, vec![Event::Text(digit.to_owned())]);
            section_frame(&mut strip, Vec::new());
            assert_eq!(strip.times(), [0.0, 3.0, 5.0], "not before it is whole: {digit}");
        }
        let enter = |pressed| Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        section_frame(&mut strip, vec![enter(true)]);
        section_frame(&mut strip, vec![enter(false)]);
        assert_eq!((strip.times(), strip.d.time), (vec![0.0, 3.0, 12.0], 12.0));
    }

    #[test]
    fn the_start_has_neither_time_nor_fade() {
        let mut d = lit();
        d.select_light(0);
        let mut strip = Strip::new(d, 0);
        section_frame(&mut strip, Vec::new());
        section_frame(&mut strip, Vec::new());
        assert!(strip.text(tr!("director-key-time")).is_none() && strip.text(tr!("director-light-fade")).is_none());
        // it goes last
        let press = |strip: &mut Strip, label: &str| {
            let at = strip.text(label).expect("the button");
            for pressed in [true, false] {
                section_frame(strip, vec![Event::PointerMoved(at), Strip::button(at, pressed, Modifiers::NONE)]);
            }
            section_frame(strip, Vec::new());
        };
        press(&mut strip, tr!("director-delete"));
        assert_eq!(strip.times().len(), 3);
        // the lights of the track alone go, all at once
        press(&mut strip, tr!("director-light-remove-all"));
        assert!(strip.d.track.lights.is_empty() && strip.d.light.is_none());
        assert_eq!(strip.d.track.len(), 3);
        assert!(strip.text(tr!("director-light-none")).is_some());
        assert!(
            strip.text(tr!("director-light-remove-all")).is_none(),
            "there is nothing left to remove"
        );
    }

    #[test]
    fn the_bin_takes_the_light_change_selected() {
        let mut strip = Strip::new(lit(), 0);
        // (the first of the second row of buttons)
        let bin = pos2(strip.rect().left() + 25.0, strip.rect().top() + 8.0 + 30.0 + 6.0 + 15.0);
        strip.click(bin);
        assert_eq!((strip.times().len(), strip.d.track.len()), (3, 3), "nothing is selected");
        strip.d.select_light(1);
        strip.click(bin);
        assert_eq!((strip.times(), strip.d.track.len()), (vec![0.0, 5.0], 3));
        strip.d.select_light(0);
        strip.click(bin);
        assert_eq!(strip.times().len(), 2, "the Start goes last");
        strip.d.select(2);
        strip.click(bin);
        assert_eq!((strip.times().len(), strip.d.track.len()), (2, 2));
    }

    /// The question of "Clear the track" says that the lights go too, and is
    /// asked for a track that has lights alone.
    #[test]
    fn clearing_says_the_lights_go_too() {
        let mut frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let mut alone = lit();
        alone.track.clear_path();
        for (mut d, told) in [
            (three(), None),
            (lit(), Some(tr!("director-clear-lights"))),
            (alone, Some(tr!("director-light-remove-all-tip"))),
        ] {
            ask_clear(&frames.ctx);
            let mut texts = Vec::new();
            for _ in 0..3 {
                texts = frames.run(Vec::new(), |ui| clear_prompt(ui.ctx(), &p, &mut d));
            }
            let says = |text: &str| texts.iter().any(|t| t.source.contains(text));
            assert!(says(tr!("director-clear-confirm")), "{told:?}");
            for line in [tr!("director-clear-lights"), tr!("director-light-remove-all-tip")] {
                assert_eq!(says(line), told == Some(line), "{told:?}: {line}");
            }
            let clear = texts.iter().find(|t| t.source == tr!("director-clear-action")).expect("Clear");
            frames.click(clear.rect.center(), |ui| clear_prompt(ui.ctx(), &p, &mut d));
            assert!(d.track.is_empty() && d.track.lights.is_empty());
        }
    }

    /// After a click in the Studio lights window, Undo is the Director's, and
    /// Delete is not: it would take a change away after a slider was moved.
    #[test]
    fn a_click_in_the_lights_window_gives_undo_and_not_delete() {
        let lights = Id::unique(crate::ui::viewfinder::placed_lights::WINDOW);
        for (window, expected) in [
            (lights, (true, false)),
            (Id::unique("vf_placed_handles"), (true, false)),
            (Id::unique(crate::ui::director::WINDOW), (false, true)),
            (Id::unique("another"), (false, false)),
        ] {
            let mut frames = Frames::new();
            let at = pos2(50.0, 50.0);
            let mut got = (false, false);
            let mut frame = |events: Vec<Event>| {
                frames.run(events, |ui| {
                    egui::Area::new(window)
                        .fixed_pos(Pos2::ZERO)
                        .show(ui.ctx(), |ui| ui.allocate_space(Vec2::splat(200.0)));
                    got = (undo_keys(ui.ctx(), got.0), keys(ui.ctx(), got.1, 3));
                });
            };
            frame(Vec::new());
            frame(vec![Event::PointerMoved(at)]);
            frame(vec![Strip::button(at, true, Modifiers::NONE)]);
            frame(vec![Strip::button(at, false, Modifiers::NONE)]);
            assert_eq!(got, expected, "{window:?}");
        }
    }

    /// A drag on the row is one step to undo.
    #[test]
    fn a_drag_on_the_row_is_undone_at_once() {
        let mut strip = Strip::new(lit(), 0);
        let mut history = History::default();
        history.observe(&strip.d, true);
        let (dot, second) = (strip.at(dot_id(2)), strip.scale());
        strip.drag(dot, Vec2::new(second, 0.0), Modifiers::NONE);
        history.observe(&strip.d, true);
        close(strip.times()[2], 6.0);
        assert!(history.undo(&mut strip.d));
        assert_eq!(strip.times(), [0.0, 3.0, 5.0]);
    }

    /// The language belongs to the whole process: this test runs again, alone,
    /// in one of its own.
    #[test]
    fn the_strip_fits_in_every_language() {
        const ALONE: &str = "AURORA_TEST_DIRECTOR_LIGHTS_LANGUAGES_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let path = concat!(module_path!(), "::the_strip_fits_in_every_language");
            let (_, name) = path.split_once("::").expect("test module path");
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([name, "--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .expect("the test binary starts");
            let stdout = String::from_utf8_lossy(&run.stdout);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "the run in each language failed:\n{stdout}\n{stderr}");
            assert!(stdout.contains("1 passed"), "the run in each language ran this test:\n{stdout}");
            return;
        }
        for language in ["en", "fr", "ja"] {
            aurora_i18n::select(language, None);
            for text in [1.0, 1.5] {
                let mut strip = Strip::new(lit(), 0);
                crate::theme::Theme::default().apply(&strip.frames.ctx, text);
                strip.frames.screen_size.x = 1024.0;
                strip.settle();
                let row = strip.frames.ctx.read_response(row_id()).expect("the row").rect;
                let mut button = 0.0;
                strip.frames.run(Vec::new(), |ui| button = button_w(ui));
                let room = row.left() - strip.rect().left() - 10.0;
                assert!(button <= room, "{language}, text {text}: {button} in {room}");
                assert!(row.right() <= strip.rect().right() && row.width() > 250.0, "{language}: {row:?}");
            }
        }
    }
}
