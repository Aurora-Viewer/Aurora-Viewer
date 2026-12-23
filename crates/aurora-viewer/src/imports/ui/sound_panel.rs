//! A sound in the import window (human design, round 12, 2026-12-02, and
//! the grid test of 2026-12-03): its cards in the settings column, built
//! from the mesh tab's (the Volume bar works like the Levels card's, its
//! number typed like a triangle count; Cut into pieces lists the pieces as
//! the AO window lists its animations), and its preview card at the top of
//! the preview column, laid out like the mesh stage (the wave where the
//! model would stand, the trim handles, one tab per piece like the level
//! strip, and the control row). Every edit is non-destructive.
use super::*;

#[cfg(test)]
mod tests;

/// The Volume row: the typed field after the bar, the gap between its
/// parts, and its height.
const AFTER: f32 = 74.0;
const GAP: f32 = 10.0;
const ROW: f32 = 36.0;
/// The bars' height, and the handle's width.
const TRACK: f32 = 24.0;
const KNOB: f32 = 8.0;
/// A piece row's height, and how many rows show before the list scrolls.
const PIECE_ROW: f32 = 48.0;
const PIECE_ROWS: usize = 6;
/// The shortest part kept, in seconds.
const SHORTEST: f32 = 0.05;
/// The shortest piece, as the backend takes it (`sound::Options::chunk`).
const SHORTEST_PIECE: f32 = 0.1;

// ------------------------------------------------------------------ cards --

/// A sound's cards: its volume, and whether it is cut into pieces the grid
/// can play. The part kept is trimmed on the preview's wave (human request,
/// 2026-12-03: the handles there are enough, no Keep row).
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    name: &str,
    source: &Sound,
    editor: &mut sound::Editor,
    limit: u32,
    actions: &mut Vec<Action>,
) {
    use super::type_cards::card;
    let duration = source.duration();
    if duration <= 0.0 {
        return;
    }
    let before = editor.options;
    let mut commit_gain = false;
    let mut holding_gain = false;
    card(
        ui,
        p,
        aurora_i18n::tr!("import-sound-volume-label"),
        aurora_i18n::tr!("import-sound-volume-note"),
        |ui| {
            let (held, released) = volume_row(ui, p, id, editor);
            holding_gain = held;
            commit_gain = released;
            // the fine print at the card's foot, never between cards
            // (coherence mockup, board 3)
            ui.add_space(4.0);
            ui.label(RichText::new(aurora_i18n::tr!("import-sound-conversion")).size(12.0).color(p.muted));
        },
    );
    pieces_card(ui, p, id, name, source, editor, limit, actions);
    if before.start != editor.options.start || before.end != editor.options.end || before.segment != editor.options.segment {
        // a new part kept: the preview starts again from its top
        editor.start_at = None;
        actions.push(Action::Play(id, false));
    }
    if commit_gain || (before.gain != editor.options.gain && !holding_gain) {
        actions.push(Action::SoundGain(id));
    }
}

/// The loudest peak between `from` and `to` seconds, from the cached
/// envelope.
fn peak_in(editor: &sound::Editor, from: f32, to: f32, duration: f32) -> f32 {
    let count = editor.peaks.len();
    if count == 0 || duration <= 0.0 {
        return 0.0;
    }
    let first = (((from / duration) * count as f32).floor().max(0.0) as usize).min(count - 1);
    let last = (((to / duration) * count as f32).ceil() as usize).clamp(first + 1, count);
    editor.peaks.get(first..last).unwrap_or(&[]).iter().copied().fold(0.0_f32, f32::max)
}

/// Where a gain sits on the Volume bar: 0 % left, 400 % right.
pub(super) fn gain_position(gain: f32) -> f32 {
    (gain / sound::MAX_GAIN).clamp(0.0, 1.0)
}

/// The gain at a point of the Volume bar, in steps of 5 %.
pub(super) fn bar_gain(x: f32) -> f32 {
    (x.clamp(0.0, 1.0) * sound::MAX_GAIN * 20.0).round() / 20.0
}

/// Reads a typed number: digits and one point, a comma counting as the
/// point; anything after the number (" s", " %") is left out. None when
/// nothing usable was typed.
pub(super) fn typed_number(text: &str) -> Option<f32> {
    let cleaned: String = text
        .trim()
        .chars()
        .map(|c| if c == ',' { '.' } else { c })
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    cleaned.parse::<f32>().ok().filter(|value| value.is_finite())
}

/// A duration in seconds as samples at the upload's rate.
fn samples(duration: f32) -> usize {
    (f64::from(duration) * f64::from(sound::RATE)).round() as usize
}

/// The pieces' bounds, in seconds of the source: the whole part kept when
/// it is not cut. The upload's own sample ranges (`Options::piece_ranges`),
/// so the rows, the strip and the preview list the pieces that go up.
pub(super) fn piece_bounds(options: sound::Options, len: usize) -> Vec<(f32, f32)> {
    let duration = len as f32 / sound::RATE as f32;
    let start = options.start.clamp(0.0, duration);
    let end = options.end.unwrap_or(duration).clamp(start, duration);
    let Some(seconds) = options.segment.filter(|seconds| *seconds >= SHORTEST_PIECE) else {
        return vec![(start, end)];
    };
    if let Ok(ranges) = options.piece_ranges(len) {
        let at = |sample: usize| sample as f32 / sound::RATE as f32;
        return ranges.iter().map(|range| (at(range.start), at(range.end))).collect();
    }
    let count = (((end - start) / seconds) - 1e-4).ceil().max(1.0) as usize;
    (0..count)
        .map(|index| {
            let from = start + index as f32 * seconds;
            (from, (from + seconds).min(end))
        })
        .collect()
}

/// A bar's track, a fill from its left to `fill` (0 to 1), and a handle at
/// `knob`: the Levels card's bar.
fn paint_bar(ui: &egui::Ui, p: &Palette, track: egui::Rect, fill: Option<(f32, egui::Color32)>) {
    let small = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(track, small, p.bar);
    if let Some((to, color)) = fill {
        let fill = track.with_max_x(track.left() + track.width() * to.clamp(0.0, 1.0));
        ui.painter().rect_filled(fill, small, color);
    }
}

fn paint_knob(ui: &egui::Ui, p: &Palette, track: egui::Rect, at: f32, held: bool, hovered: bool) {
    let small = ui.visuals().widgets.inactive.corner_radius;
    let x = track.left() + track.width() * at.clamp(0.0, 1.0);
    let wide = if held || hovered { KNOB + 2.0 } else { KNOB };
    let handle = egui::Rect::from_center_size(egui::pos2(x, track.center().y), Vec2::new(wide, track.height() + 6.0));
    ui.painter().rect_filled(handle.expand(2.0), small, p.bar);
    ui.painter().rect_filled(
        handle,
        widgets::TRACK_RADIUS,
        if held {
            p.violet_light
        } else if hovered {
            p.violet_pale
        } else {
            p.ink
        },
    );
}

/// The bar's drag: held from the press on (no wait for the drag to start),
/// with the pointer's place along it (0 to 1).
fn bar_input(ui: &egui::Ui, track: egui::Rect, row: egui::Rect, id: egui::Id) -> (egui::Response, Option<f32>) {
    // the whole height of the line takes the press, not only the bar
    let reach = egui::Rect::from_min_max(
        egui::pos2(track.left() - 4.0, row.top()),
        egui::pos2(track.right() + 4.0, row.bottom()),
    );
    let response = ui.interact(reach, id, egui::Sense::click_and_drag());
    let held = response.is_pointer_button_down_on();
    let at = held
        .then(|| response.interact_pointer_pos())
        .flatten()
        .map(|pointer| ((pointer.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0));
    let cursor = if held { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab };
    (response.on_hover_cursor(cursor), at)
}

/// A number that a click turns into a field to type in: Enter or a click
/// away keeps it, Escape leaves it (the Levels card's count). `boxed` draws
/// the field's face even at rest. The typed text, once kept.
#[allow(clippy::too_many_arguments)]
fn typed_value(
    ui: &mut egui::Ui,
    p: &Palette,
    rect: egui::Rect,
    id: egui::Id,
    shown: &str,
    edit: impl FnOnce() -> String,
    boxed: bool,
    help: &str,
) -> Option<String> {
    let small = ui.visuals().widgets.inactive.corner_radius;
    let key = id.with("typing");
    // (the text, the focus still to take, the text it opened with)
    let mut typing: Option<(String, bool, String)> = ui.data(|data| data.get_temp(key));
    let mut kept = None;
    if let Some((text, take_focus, opened)) = typing.as_mut() {
        let field_id = id.with("field");
        let output = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    egui::TextEdit::singleline(text)
                        .id(field_id)
                        .align(egui::Align2::RIGHT_CENTER)
                        .font(egui::FontId::proportional(13.0))
                        .desired_width(rect.width())
                        .char_limit(12)
                        .show(ui)
                },
            )
            .inner;
        if *take_focus {
            *take_focus = false;
            output.response.request_focus();
            let mut state = output.state;
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(text.chars().count()),
            )));
            state.store(ui.ctx(), field_id);
        } else if output.response.lost_focus() {
            // only an edit is kept: the shown text, rounded, is no value
            if !ui.input(|input| input.key_pressed(egui::Key::Escape)) && *text != *opened {
                kept = Some(text.clone());
            }
            typing = None;
        }
    } else {
        let response = ui.interact(rect, id, egui::Sense::click());
        if boxed || response.hovered() {
            ui.painter().rect_filled(rect, small, p.bar);
        }
        if response.hovered() {
            ui.painter().rect_stroke(
                rect,
                small,
                egui::Stroke::new(1.0, p.muted.gamma_multiply(0.3)),
                egui::StrokeKind::Inside,
            );
        }
        ui.painter().text(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            shown,
            egui::FontId::proportional(13.0),
            p.ink,
        );
        if response.on_hover_cursor(egui::CursorIcon::Text).on_hover_text(help).clicked() {
            let text = edit();
            typing = Some((text.clone(), true, text));
        }
    }
    ui.data_mut(|data| match typing {
        Some(typing) => {
            data.insert_temp(key, typing);
        }
        None => data.remove::<(String, bool, String)>(key),
    });
    kept
}

fn seconds_text(seconds: f32, decimals: usize) -> String {
    format!("{} s", aurora_i18n::number(f64::from(seconds), decimals))
}

/// Volume: a bar from silent to as loud as the file, between a quiet and a
/// loud speaker (a system volume slider's), and the % typed on the right.
/// Never louder than the file (`sound::MAX_GAIN`). Whether the bar is held,
/// and whether it was let go this frame.
fn volume_row(ui: &mut egui::Ui, p: &Palette, id: Uuid, editor: &mut sound::Editor) -> (bool, bool) {
    let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW), egui::Sense::hover());
    let y = line.center().y;
    let quiet = egui::Rect::from_center_size(egui::pos2(line.left() + 9.0, y), Vec2::splat(18.0));
    let field = egui::Rect::from_min_size(egui::pos2(line.right() - AFTER, y - 15.0), Vec2::new(AFTER, 30.0));
    let loud = egui::Rect::from_center_size(egui::pos2(field.left() - GAP - 9.0, y), Vec2::splat(18.0));
    let track = egui::Rect::from_min_max(
        egui::pos2(quiet.right() + GAP, y - TRACK * 0.5),
        egui::pos2(loud.left() - GAP, y + TRACK * 0.5),
    );
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("sound_volume_bar", id)), track));
    let help = aurora_i18n::tr!("import-sound-volume-help");
    let percent = editor.options.gain * 100.0;
    if let Some(text) = typed_value(
        ui,
        p,
        field,
        egui::Id::unique(("sound_volume_field", id)),
        &format!("{} %", aurora_i18n::number(f64::from(percent.round()), 0)),
        || aurora_i18n::number(f64::from(percent.round()), 0),
        false,
        help,
    ) && let Some(value) = typed_number(&text)
    {
        editor.options.gain = (value / 100.0).clamp(0.0, sound::MAX_GAIN);
    }
    let (bar, at) = bar_input(ui, track, line, egui::Id::unique(("sound_volume_drag", id)));
    let held = at.is_some();
    if let Some(x) = at {
        editor.options.gain = bar_gain(x);
    }
    let released = bar.drag_stopped() || bar.clicked();
    let at = gain_position(editor.options.gain);
    let lit = if held {
        p.violet.gamma_multiply(0.55)
    } else {
        p.raised.lerp_to_gamma(p.muted, 0.2)
    };
    paint_bar(ui, p, track, Some((at, lit)));
    paint_knob(ui, p, track, at, held, bar.hovered());
    bar.on_hover_text(help);
    let silent = editor.options.gain <= 0.0;
    super::studio::paint_icon(ui, if silent { "volume-off" } else { "volume-2" }, quiet, p.muted);
    super::studio::paint_icon(ui, "volume", loud, if at >= 1.0 { p.ink } else { p.muted });
    (held, released)
}

/// How the pieces are set: as a number of equal pieces, or as a length.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PieceMode {
    Equal,
    Length,
}

/// The length that cuts the part kept into `count` pieces as the upload
/// cuts it, in whole samples (the last one shorter): the count holds, so
/// the plus and minus buttons always change it by one, within the
/// backend's range. Only the number shown is rounded. `len`: the
/// source's samples, never a length in seconds counted back.
pub(super) fn equal_length(options: sound::Options, len: usize, count: usize, limit: f32) -> f32 {
    let limit = limit.max(SHORTEST_PIECE);
    let count = count.max(1);
    let duration = len as f32 / sound::RATE as f32;
    let Some(kept) = options.kept_samples(len) else {
        let kept = options.end.unwrap_or(duration) - options.start;
        return ((kept / count as f32 * 100.0).ceil() / 100.0).clamp(SHORTEST_PIECE, limit);
    };
    let chunk = kept.div_ceil(count).max(1);
    // half a sample over, so the upload's floor gives `chunk` back
    (((chunk as f64 + 0.5) / f64::from(sound::RATE)) as f32).clamp(SHORTEST_PIECE, limit)
}

/// The fewest pieces the grid takes for `kept` samples, and the most the
/// shortest piece allows, counted in samples as the upload counts them.
pub(super) fn count_range(kept: usize, limit: f32) -> (usize, usize) {
    let longest = ((f64::from(limit.max(SHORTEST_PIECE)) * f64::from(sound::RATE)).floor() as usize).max(1);
    let least = kept.div_ceil(longest).max(1);
    let most = (kept / samples(SHORTEST_PIECE).max(1)).clamp(least, 200);
    (least, most)
}

/// Whether the part kept is longer than the grid plays, counted in samples
/// as the upload counts them (`Options::importable`), not in seconds.
fn must_split(options: sound::Options, len: usize, limit: u32) -> bool {
    options.kept_samples(len).unwrap_or(len) > limit as usize * sound::RATE as usize
}

/// Cut into pieces, as a track list (human design, round 13, B,
/// 2026-12-03): the switch in the title (held on, with the reason, when the
/// part kept is longer than the grid plays), Equal pieces or A set length
/// with − and + around a number that a click lets you type, how long each
/// piece is, then one row per piece like a playlist's (its number, which
/// turns into the pause mark while it plays, its wave, the name it gets in
/// the inventory, its time, its length), and what goes into the inventory.
#[allow(clippy::too_many_arguments)]
fn pieces_card(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    name: &str,
    source: &Sound,
    editor: &mut sound::Editor,
    limit: u32,
    actions: &mut Vec<Action>,
) {
    let duration = source.duration();
    let len = source.mono.len();
    let limit_seconds = limit as f32;
    let kept = editor.options.kept_samples(len).unwrap_or(len);
    // longer than the grid plays: it goes up in pieces, whatever the switch
    let must = must_split(editor.options, source.mono.len(), limit);
    if must && editor.options.segment.is_none() {
        let (least, _) = count_range(kept, limit_seconds);
        editor.options.segment = Some(equal_length(editor.options, len, least, limit_seconds));
    }
    let bounds = piece_bounds(editor.options, len);
    let count = bounds.len();
    let note = if editor.options.segment.is_some() {
        aurora_i18n::tr!(
            "import-pieces-on",
            count = count,
            first = sound::piece_name(name, 0),
            last = sound::piece_name(name, count.saturating_sub(1))
        )
    } else {
        aurora_i18n::tr!("import-pieces-off").to_owned()
    };
    let face = crate::imports::ui::type_cards::card_face(p);
    egui::Frame::new()
        .fill(face)
        .stroke(crate::imports::ui::type_cards::card_stroke(p))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // the shared header's type, its switch at the right end
                // (coherence mockup, board 3)
                let title = egui::FontId::new(14.0, crate::ui::fonts::semibold(ui.ctx()));
                ui.label(
                    RichText::new(aurora_i18n::tr!("import-card-pieces"))
                        .font(title)
                        .color(p.ink.gamma_multiply(0.94)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut split = editor.options.segment.is_some();
                    let switch = ui.add_enabled_ui(!must, |ui| widgets::switch(ui, p, &mut split)).inner;
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(egui::Id::unique(("sound_split", id)), switch.rect));
                    if switch.changed() {
                        // on: two equal pieces, the smallest cut there is
                        editor.options.segment = split.then(|| equal_length(editor.options, len, 2, limit_seconds));
                        editor.preview_piece = None;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(&note).size(12.5).color(p.muted)).truncate());
                    });
                });
            });
            if must {
                ui.add_space(8.0);
                must_strip(ui, p, &aurora_i18n::tr!("import-pieces-must", limit = limit));
            }
            let Some(seconds) = editor.options.segment else { return };
            ui.add_space(10.0);
            let mode_key = egui::Id::unique(("sound_piece_mode", id));
            // first shown: the mode that matches how the sound is cut (the
            // switch may have just turned it on: count it again)
            let count = piece_bounds(editor.options, len).len();
            let mut mode = ui.data(|data| data.get_temp::<PieceMode>(mode_key)).unwrap_or(
                if (equal_length(editor.options, len, count, limit_seconds) - seconds).abs() < 0.005 {
                    PieceMode::Equal
                } else {
                    PieceMode::Length
                },
            );
            let (least, most) = count_range(kept, limit_seconds);
            let mut length = seconds;
            ui.horizontal(|ui| {
                let mut picked = usize::from(mode == PieceMode::Length);
                if widgets::segmented(
                    ui,
                    p,
                    &mut picked,
                    &[
                        (aurora_i18n::tr!("import-pieces-equal"), false),
                        (aurora_i18n::tr!("import-pieces-set-length"), false),
                    ],
                ) {
                    mode = if picked == 1 { PieceMode::Length } else { PieceMode::Equal };
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let (more, less) = match mode {
                        PieceMode::Equal => (count < most, count > least),
                        PieceMode::Length => (seconds < limit_seconds, seconds > SHORTEST_PIECE),
                    };
                    let plus = widgets::icon_button(ui, p, "plus", aurora_i18n::tr!("import-pieces-more"), more);
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(egui::Id::unique(("sound_piece_more", id)), ui.min_rect());
                    });
                    let (field, _) = ui.allocate_exact_size(Vec2::new(84.0, 28.0), egui::Sense::hover());
                    let minus = widgets::icon_button(ui, p, "minus", aurora_i18n::tr!("import-pieces-less"), less);
                    let (shown, edit) = match mode {
                        PieceMode::Equal => (aurora_i18n::tr!("import-pieces-count", count = count), count.to_string()),
                        PieceMode::Length => (seconds_text(seconds, 1), aurora_i18n::number(f64::from(seconds), 2)),
                    };
                    let typed = typed_value(
                        ui,
                        p,
                        field,
                        egui::Id::unique(("sound_piece_field", id)),
                        &shown,
                        || edit,
                        true,
                        aurora_i18n::tr!("import-pieces-type-help"),
                    );
                    match mode {
                        PieceMode::Equal => {
                            let target = if plus {
                                Some(count + 1)
                            } else if minus {
                                Some(count.saturating_sub(1))
                            } else {
                                typed.as_deref().and_then(typed_number).map(|value| value.round() as usize)
                            };
                            if let Some(target) = target {
                                length = equal_length(editor.options, len, target.clamp(least, most), limit_seconds);
                            }
                        }
                        PieceMode::Length => {
                            let target = if plus {
                                Some(seconds + 0.5)
                            } else if minus {
                                Some(seconds - 0.5)
                            } else {
                                typed.as_deref().and_then(typed_number)
                            };
                            if let Some(target) = target {
                                length = ((target * 100.0).round() / 100.0).clamp(SHORTEST_PIECE, limit_seconds);
                            }
                        }
                    }
                });
            });
            ui.data_mut(|data| data.insert_temp(mode_key, mode));
            if length != seconds {
                editor.options.segment = Some(length);
                editor.preview_piece = None;
            }
            let bounds = piece_bounds(editor.options, len);
            let count = bounds.len();
            let last = bounds.last().map_or(0.0, |(a, b)| b - a);
            let each = if count == 1 {
                aurora_i18n::tr!("import-pieces-fits").to_owned()
            } else if (last - length).abs() < 0.05 {
                aurora_i18n::tr!("import-pieces-each", length = seconds_text(length, 1))
            } else {
                aurora_i18n::tr!(
                    "import-pieces-each-last",
                    length = seconds_text(length, 1),
                    last = seconds_text(last, 1)
                )
            };
            ui.add_space(6.0);
            ui.label(RichText::new(each).size(12.0).color(p.muted));
            if !editor.options.importable(source, limit) {
                ui.label(
                    RichText::new(aurora_i18n::tr!("import-sound-too-long", limit = limit))
                        .small()
                        .color(p.warn),
                );
            }
            ui.add_space(8.0);
            let playing = editor.position();
            // the rows' spacing is set before the list measures them
            ui.spacing_mut().item_spacing.y = 4.0;
            let shown = PIECE_ROWS.min(count) as f32 * (PIECE_ROW + 4.0) - 4.0;
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt(("sound_piece_rows", id))
                .max_height(shown)
                .auto_shrink([false, true])
                .show_rows(ui, PIECE_ROW, count, |ui, range| {
                    for index in range {
                        let (from, to) = bounds[index];
                        let row = PieceRow {
                            index,
                            name: &sound::piece_name(name, index),
                            from,
                            to,
                            duration,
                        };
                        let here = editor.preview_piece == Some(index);
                        let progress = playing.filter(|_| here).map(|at| at / (to - from).max(0.001));
                        if piece_row(ui, p, id, &row, editor, here, progress) {
                            if here && (playing.is_some() || editor.preparing) {
                                // a pause keeps the place, as the main Pause
                                if let Some(position) = playing {
                                    editor.start_at = Some(position);
                                }
                                actions.push(Action::Play(id, false));
                            } else {
                                // the same piece again goes on from its pause
                                if !here {
                                    editor.start_at = None;
                                }
                                editor.preview_piece = Some(index);
                                actions.push(Action::Play(id, true));
                            }
                        }
                    }
                });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                ui.painter().rect_filled(dot, widgets::TRACK_RADIUS, p.violet);
                ui.label(
                    RichText::new(aurora_i18n::tr!("import-pieces-footer", count = count))
                        .small()
                        .color(p.muted),
                );
            });
        });
    ui.add_space(8.0);
}

/// The tinted line that says why the sound goes up in pieces.
fn must_strip(ui: &mut egui::Ui, p: &Palette, text: &str) {
    egui::Frame::new()
        .fill(p.violet.gamma_multiply(0.10))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                super::studio::paint_icon(ui, "lock-filled", rect, p.violet_pale);
                ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.violet_pale)).wrap());
            });
        });
}

/// One piece of the list.
struct PieceRow<'a> {
    index: usize,
    name: &'a str,
    from: f32,
    to: f32,
    duration: f32,
}

/// A piece's row, as a playlist lists its tracks: its number (the pause
/// mark while it plays), its wave, its name in the inventory over its time
/// in the sound, and its length; the part played sweeps across it. True
/// when clicked.
fn piece_row(ui: &mut egui::Ui, p: &Palette, id: Uuid, row: &PieceRow, editor: &sound::Editor, here: bool, progress: Option<f32>) -> bool {
    let radius = ui.visuals().window_corner_radius;
    let small = ui.visuals().widgets.inactive.corner_radius;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), PIECE_ROW), egui::Sense::click());
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("sound_piece_row", id, row.index)), rect));
    let painter = ui.painter_at(rect);
    let playing = progress.is_some();
    if here {
        painter.rect_filled(rect, radius, p.violet.gamma_multiply(0.16));
        painter.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0, p.violet.gamma_multiply(0.55)),
            egui::StrokeKind::Inside,
        );
    } else {
        let face = if response.hovered() { 0.55 } else { 0.35 };
        painter.rect_filled(rect, radius, p.raised.gamma_multiply(face));
    }
    if let Some(done) = progress {
        let swept = rect.with_max_x(rect.left() + rect.width() * done.clamp(0.0, 1.0));
        painter.rect_filled(swept, radius, p.violet_pale.gamma_multiply(0.10));
    }
    let y = rect.center().y;
    let font = |size| egui::FontId::proportional(size);
    // the number, or what a click does while hovered or playing
    let badge = egui::Rect::from_center_size(egui::pos2(rect.left() + 8.0 + 14.0, y), Vec2::splat(28.0));
    painter.rect_filled(badge, small, if playing { p.violet.gamma_multiply(0.45) } else { p.raised });
    if playing || response.hovered() {
        let icon = if playing { "player-pause-filled" } else { "player-play-filled" };
        super::studio::paint_icon(
            ui,
            icon,
            egui::Rect::from_center_size(badge.center(), Vec2::splat(13.0)),
            if playing { p.violet_pale } else { p.ink },
        );
    } else {
        painter.text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            (row.index + 1).to_string(),
            font(12.0),
            p.muted,
        );
    }
    // the piece's wave, from the cached envelope
    let wave = egui::Rect::from_min_size(egui::pos2(badge.right() + 12.0, y - 13.0), Vec2::new(96.0, 26.0));
    let bars = 16;
    let step = wave.width() / bars as f32;
    for bar in 0..bars {
        let t0 = row.from + (row.to - row.from) * bar as f32 / bars as f32;
        let t1 = row.from + (row.to - row.from) * (bar + 1) as f32 / bars as f32;
        let peak = (peak_in(editor, t0, t1, row.duration) * editor.options.gain).min(1.0);
        let height = (wave.height() * (0.14 + 0.86 * peak)).max(2.0);
        let x = wave.left() + bar as f32 * step;
        painter.rect_filled(
            egui::Rect::from_min_size(egui::pos2(x, y - height * 0.5), Vec2::new(step - 2.0, height)),
            egui::CornerRadius::ZERO,
            if here { p.violet_pale } else { p.violet_light.gamma_multiply(0.6) },
        );
    }
    let length = seconds_text(row.to - row.from, 1);
    let length_galley = painter.layout_no_wrap(length, font(13.0), p.ink);
    let length_width = length_galley.size().x;
    painter.galley(
        egui::pos2(rect.right() - 12.0 - length_width, y - length_galley.size().y * 0.5),
        length_galley,
        p.ink,
    );
    let text_left = wave.right() + 12.0;
    let text_width = (rect.right() - 12.0 - length_width - 12.0 - text_left).max(20.0);
    widgets::paint_elided(ui, row.name, egui::pos2(text_left, y - 8.0), text_width, font(13.5), p.ink);
    widgets::paint_elided(
        ui,
        &format!("{} – {}", clock(row.from), clock(row.to)),
        egui::pos2(text_left, y + 9.0),
        text_width,
        font(11.0),
        p.muted,
    );
    response.on_hover_text(aurora_i18n::tr!("import-piece-row-help")).clicked()
}

// ---------------------------------------------------------------- preview --

/// The preview card's parts: its padding, the view tabs, the figures, the
/// piece strip, the control row, the gap between them, and the stage's
/// height at most and at least.
const CARD_PAD: f32 = 12.0;
const TABS: f32 = 28.0;
const STRIP: f32 = 40.0;
const CONTROLS: f32 = 34.0;
const SPACE: f32 = 10.0;
const STAGE: f32 = 250.0;
const STAGE_LEAST: f32 = 120.0;
/// The wave's margin on the stage's sides, and the room kept over it (the
/// handles' times) and under it (the piece numbers, the glow).
const PAD_X: f32 = 18.0;
const ROOM_TOP: f32 = 34.0;
const ROOM_BOTTOM: f32 = 44.0;
/// A wave bar's step and width.
const WAVE_STEP: f32 = 3.0;

/// The preview card at the top of the column (human request, 2026-12-02:
/// a card of its own height, the column empty under it): the Wave and
/// Spectrum tabs, the stage with the trim handles, one tab
/// per piece, and the control row.
#[allow(clippy::too_many_arguments)]
pub(super) fn preview(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    source: &Sound,
    editor: &mut sound::Editor,
    column: egui::Rect,
    actions: &mut Vec<Action>,
) {
    let duration = source.duration();
    if duration <= 0.0 {
        return;
    }
    let fixed = CARD_PAD * 2.0 + TABS + STRIP + CONTROLS + SPACE * 3.0;
    let stage_height = (column.height() - fixed).clamp(STAGE_LEAST, STAGE);
    // on the column's edges, as the other types' stages: its top on the
    // queue's top row and the first card's (human request, round 15 test)
    let card = egui::Rect::from_min_size(column.min, Vec2::new(column.width(), fixed + stage_height));
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("import_sound_preview_card"), card));
    ui.painter()
        .rect_filled(card, ui.visuals().window_corner_radius, p.bar.lerp_to_gamma(p.raised, 0.2));
    preview_body(ui, p, id, source, editor, card.shrink(CARD_PAD), stage_height, true, actions);
}

/// With the preview column hidden: the same player as a card at the top of
/// the settings (human request, 2026-12-06), compact: a lower stage and no
/// Wave / Spectrum tabs (the view chosen in the column stays).
pub(super) fn preview_card(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    source: &Sound,
    editor: &mut sound::Editor,
    actions: &mut Vec<Action>,
) {
    if source.duration() <= 0.0 {
        return;
    }
    super::type_cards::card(ui, p, aurora_i18n::tr!("import-preview-card"), "", |ui| {
        let (inner, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), STAGE_LEAST + STRIP + CONTROLS + SPACE * 2.0),
            egui::Sense::hover(),
        );
        preview_body(ui, p, id, source, editor, inner, STAGE_LEAST, false, actions);
    });
}

/// The player inside `inner`: the tabs when `tabs`, the stage, the piece
/// strip and the control row.
#[allow(clippy::too_many_arguments)]
fn preview_body(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    source: &Sound,
    editor: &mut sound::Editor,
    inner: egui::Rect,
    stage_height: f32,
    tabs: bool,
    actions: &mut Vec<Action>,
) {
    let len = source.mono.len();
    let mut y = inner.top();
    let mut take = |height: f32| {
        let rect = egui::Rect::from_min_size(egui::pos2(inner.left(), y), Vec2::new(inner.width(), height));
        y += height + SPACE;
        rect
    };
    let tabs_rect = tabs.then(|| take(TABS));
    let stage_rect = take(stage_height);
    let strip_rect = take(STRIP);
    let controls = take(CONTROLS);
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("sound_waveform", id)), stage_rect));

    let view_key = egui::Id::unique(("sound_preview_view", id));
    let mut view: usize = ui.data(|data| data.get_temp(view_key)).unwrap_or(0);
    if let Some(tabs) = tabs_rect {
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(tabs)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                widgets::segmented(
                    ui,
                    p,
                    &mut view,
                    &[
                        (aurora_i18n::tr!("import-sound-view-wave"), false),
                        (aurora_i18n::tr!("import-sound-view-spectrum"), false),
                    ],
                )
            },
        );
        ui.data_mut(|data| data.insert_temp(view_key, view));
    }

    let before = editor.options;
    let bounds = piece_bounds(editor.options, len);
    let cut = editor.options.segment.is_some();
    if editor.preview_piece.is_some_and(|piece| !cut || piece >= bounds.len()) {
        editor.preview_piece = None;
    }
    stage(ui, p, id, source, editor, &bounds, view == 1, stage_rect, actions);
    piece_strip(ui, p, id, editor, &bounds, strip_rect, actions);
    control_row(ui, p, id, editor, &bounds, controls, actions);
    if before.start != editor.options.start || before.end != editor.options.end {
        editor.start_at = None;
        actions.push(Action::Play(id, false));
    }
    if editor.position().is_some() || editor.preparing {
        ui.ctx().request_repaint();
    }
}

/// What the preview plays, in seconds of the source: the piece shown, or
/// the whole part kept.
fn region(editor: &sound::Editor, bounds: &[(f32, f32)]) -> (f32, f32) {
    let whole = (bounds.first().map_or(0.0, |b| b.0), bounds.last().map_or(0.0, |b| b.1));
    editor.preview_piece.and_then(|piece| bounds.get(piece).copied()).unwrap_or(whole)
}

/// Where the playhead stands, in seconds from the start of what plays:
/// while playing, or where it was paused.
fn playhead(editor: &sound::Editor) -> Option<f32> {
    editor.seek_drag.or_else(|| editor.position()).or(editor.start_at)
}

/// The stage: the wave (or the spectrum) of the whole sound, the part kept
/// bright and the rest dimmed, the cuts between pieces with their numbers,
/// the playhead, a glow line under it, and the two violet trim handles with
/// their times. A click listens from there; the arrows move the playhead.
#[allow(clippy::too_many_arguments)]
fn stage(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    source: &Sound,
    editor: &mut sound::Editor,
    bounds: &[(f32, f32)],
    spectrum: bool,
    rect: egui::Rect,
    actions: &mut Vec<Action>,
) {
    let duration = source.duration();
    let radius = ui.visuals().window_corner_radius;
    ui.painter().rect_filled(rect, radius, crate::ui::object_stage::ground_color(p));
    let response = ui.interact(rect, egui::Id::unique(("sound_stage", id)), egui::Sense::click_and_drag());
    let band = (rect.height() - ROOM_TOP - ROOM_BOTTOM).max(20.0);
    let top = rect.top() + (rect.height() - band) * 0.5;
    let wave = egui::Rect::from_min_size(egui::pos2(rect.left() + PAD_X, top), Vec2::new(rect.width() - PAD_X * 2.0, band));
    let x_of = |time: f32| wave.left() + wave.width() * (time / duration).clamp(0.0, 1.0);
    let time_of = |x: f32| ((x - wave.left()) / wave.width().max(1.0)).clamp(0.0, 1.0) * duration;
    let (kept_from, kept_to) = (bounds.first().map_or(0.0, |b| b.0), bounds.last().map_or(duration, |b| b.1));
    let (from, to) = region(editor, bounds);
    let position = playhead(editor);
    let played_to = position.map(|position| x_of(from + position));

    // a click listens from there: within a piece shown, another piece is
    // taken; the whole stays the whole
    if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let time = time_of(pointer.x);
        let hit = bounds.iter().position(|(a, b)| time >= *a && time < *b);
        let was = editor.preview_piece;
        if editor.preview_piece.is_some()
            && let Some(hit) = hit
        {
            editor.preview_piece = Some(hit);
        }
        let (from, to) = region(editor, bounds);
        if (from..=to).contains(&time) {
            let offset = time - from;
            if editor.position().is_some() && was == editor.preview_piece {
                actions.push(Action::SeekSound(id, offset));
                editor.start_at = None;
            } else {
                editor.start_at = Some(offset);
                actions.push(Action::Play(id, true));
            }
        }
    }
    // the arrows move the playhead by a 50th of what plays
    let length = (to - from).max(0.001);
    if let Some(target) = seek_step(ui, &response, position.unwrap_or(0.0), length / 50.0) {
        let target = target.clamp(0.0, length);
        if editor.position().is_some() {
            actions.push(Action::SeekSound(id, target));
        } else {
            editor.start_at = Some(target);
        }
    }
    let label = aurora_i18n::tr!("import-sound-seek");
    response.widget_info(|| egui::WidgetInfo::slider(true, f64::from(position.unwrap_or(0.0)), label));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        use egui::accesskit::Action;
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(f64::from(length));
        node.set_numeric_value_step(f64::from(length / 50.0));
        node.add_action(Action::SetValue);
        node.add_action(Action::Decrement);
        node.add_action(Action::Increment);
    });
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0, p.violet_light.gamma_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
    }

    let painter = ui.painter().with_clip_rect(rect);
    let middle = wave.center().y;
    let amplitude = band * 0.5 * 0.92;
    if spectrum {
        spectrum_view(ui, p, id, editor, wave, x_of(kept_from), x_of(kept_to));
        for (text, y, align) in [
            (
                aurora_i18n::tr!("import-sound-spectrum-high"),
                wave.top() + 2.0,
                egui::Align2::LEFT_TOP,
            ),
            (
                aurora_i18n::tr!("import-sound-spectrum-low"),
                wave.bottom() - 2.0,
                egui::Align2::LEFT_BOTTOM,
            ),
        ] {
            painter.text(
                egui::pos2(wave.left() + 4.0, y),
                align,
                text,
                egui::FontId::proportional(10.0),
                p.muted,
            );
        }
    } else {
        let columns = ((wave.width() / WAVE_STEP) as usize).max(1);
        for column in 0..columns {
            let t0 = column as f32 / columns as f32 * duration;
            let t1 = (column + 1) as f32 / columns as f32 * duration;
            let peak = peak_in(editor, t0, t1, duration) * editor.options.gain;
            let x = wave.left() + column as f32 * WAVE_STEP;
            let kept = t0 >= kept_from - 1e-4 && t1 <= kept_to + 1e-4;
            let inside = t0 >= from - 1e-4 && t1 <= to + 1e-4;
            let height = (peak.min(1.0) * amplitude).max(1.0);
            let color = if !kept {
                p.raised
            } else if !inside {
                p.violet_light.gamma_multiply(0.35)
            } else if played_to.is_some_and(|played| x <= played) {
                p.violet_pale
            } else {
                p.violet_light.gamma_multiply(0.8)
            };
            painter.rect_filled(
                egui::Rect::from_min_size(egui::pos2(x, middle - height), Vec2::new(WAVE_STEP - 1.0, height * 2.0)),
                egui::CornerRadius::ZERO,
                color,
            );
        }
    }
    // the cuts, and each piece's number under the wave
    if editor.options.segment.is_some() {
        for (index, (a, b)) in bounds.iter().enumerate() {
            let (x0, x1) = (x_of(*a), x_of(*b));
            if index > 0 {
                painter.extend(egui::Shape::dashed_line(
                    &[egui::pos2(x0, wave.top() + 6.0), egui::pos2(x0, wave.bottom())],
                    egui::Stroke::new(1.0, p.violet_pale.gamma_multiply(0.55)),
                    3.0,
                    4.0,
                ));
            }
            if x1 - x0 > 14.0 {
                painter.text(
                    egui::pos2((x0 + x1) * 0.5, wave.bottom() + 16.0),
                    egui::Align2::CENTER_CENTER,
                    (index + 1).to_string(),
                    egui::FontId::proportional(10.0),
                    if editor.preview_piece == Some(index) {
                        p.violet_pale
                    } else {
                        p.muted
                    },
                );
            }
        }
    }
    // the glow line the wave stands on, as the stage's floor
    glow(
        &painter,
        rect.left() + rect.width() * 0.12,
        rect.right() - rect.width() * 0.12,
        wave.bottom() + 22.0,
        p.violet_light.gamma_multiply(0.55),
    );
    if let Some(x) = played_to {
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(x - 0.75..=x + 0.75, wave.top() + 4.0..=wave.bottom()),
            egui::CornerRadius::ZERO,
            p.ink,
        );
    }
    // the trim handles, over everything: the later widget takes the press
    // never under one sample: a one-sample file keeps its only one
    let minimum = SHORTEST.min(duration * 0.5).max(1.0 / sound::RATE as f32);
    for start_side in [true, false] {
        let time = if start_side {
            editor.options.start
        } else {
            editor.options.end.unwrap_or(duration)
        };
        let x = x_of(time);
        let handle = egui::Rect::from_x_y_ranges(x - 8.0..=x + 8.0, wave.top() - 26.0..=wave.bottom() + 8.0);
        // focusable: Tab reaches it, Left and Right move it by a tenth of a
        // second, as the screen readers' Increment and Decrement (the old
        // window's Start and End fields did it by typing)
        let grip = ui
            .interact(
                handle,
                egui::Id::unique(("sound_trim_handle", id, start_side)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
            .on_hover_text(aurora_i18n::tr!("import-sound-handle-help"));
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique(("sound_trim_handle_rect", id, start_side)), handle);
        });
        let label = if start_side {
            aurora_i18n::tr!("import-sound-trim-start")
        } else {
            aurora_i18n::tr!("import-sound-trim-end")
        };
        grip.widget_info(|| egui::WidgetInfo::slider(true, f64::from(time), label));
        ui.ctx().accesskit_node_builder(grip.id, |node| {
            use egui::accesskit::Action;
            node.set_min_numeric_value(0.0);
            node.set_max_numeric_value(f64::from(duration));
            node.set_numeric_value_step(0.1);
            node.add_action(Action::SetValue);
            node.add_action(Action::Decrement);
            node.add_action(Action::Increment);
        });
        let dragged = if grip.is_pointer_button_down_on() {
            grip.interact_pointer_pos().map(|pointer| time_of(pointer.x))
        } else {
            None
        };
        if let Some(time) = dragged.or_else(|| seek_step(ui, &grip, time, 0.1)) {
            if start_side {
                editor.options.start = time.min(editor.options.end.unwrap_or(duration) - minimum).max(0.0);
            } else {
                let value = time.max(editor.options.start + minimum).min(duration);
                editor.options.end = (value < duration - 0.0005).then_some(value);
            }
        }
        let small = ui.visuals().widgets.inactive.corner_radius;
        let line = egui::Rect::from_x_y_ranges(x - 1.0..=x + 1.0, wave.top() - 8.0..=wave.bottom() + 8.0);
        painter.rect_filled(line, egui::CornerRadius::ZERO, p.violet);
        // on the wave's middle line, where its bars are mirrored (human
        // report, 2026-12-06: it sat below it)
        let grip_rect = egui::Rect::from_center_size(egui::pos2(x, middle), Vec2::new(10.0, 28.0));
        painter.rect_filled(grip_rect.expand(2.0), small, crate::ui::object_stage::ground_color(p));
        painter.rect_filled(grip_rect, small, if grip.hovered() { p.violet_light } else { p.violet });
        if grip.has_focus() {
            painter.rect_stroke(
                grip_rect.expand(3.0),
                small,
                egui::Stroke::new(1.0, p.violet_light),
                egui::StrokeKind::Outside,
            );
        }
        let words = aurora_i18n::number(f64::from(time), 2);
        let galley = painter.layout_no_wrap(words, egui::FontId::proportional(10.5), p.on_accent);
        let pill = egui::Rect::from_center_size(egui::pos2(x, wave.top() - 18.0), galley.size() + Vec2::new(12.0, 6.0));
        // kept inside the stage at its ends
        let pill = pill.translate(Vec2::new(
            (rect.left() + 4.0 - pill.left()).max(0.0) - (pill.right() - rect.right() + 4.0).max(0.0),
            0.0,
        ));
        painter.rect_filled(pill, small, p.violet);
        painter.galley(pill.center() - galley.size() * 0.5, galley, p.on_accent);
    }
    let info = match source.source_bits {
        Some(bits) => aurora_i18n::tr!(
            "import-sound-info",
            duration = format!("{duration:.2}"),
            channels = source.source_channels,
            bits = bits
        ),
        None => aurora_i18n::tr!(
            "import-sound-mp3-info",
            duration = format!("{duration:.2}"),
            channels = source.source_channels
        ),
    };
    response.on_hover_text(format!(
        "{info}\n{}\n\n{}",
        aurora_i18n::tr!("import-sound-conversion"),
        aurora_i18n::tr!("import-sound-stage-help")
    ));
}

/// A horizontal line brightest in its middle and gone at its ends.
fn glow(painter: &egui::Painter, left: f32, right: f32, y: f32, color: egui::Color32) {
    let middle = (left + right) * 0.5;
    let clear = color.gamma_multiply(0.0);
    let mut mesh = egui::Mesh::default();
    for (x, c) in [(left, clear), (middle, color), (right, clear)] {
        mesh.colored_vertex(egui::pos2(x, y - 1.0), c);
        mesh.colored_vertex(egui::pos2(x, y + 1.0), c);
    }
    for quad in [0, 2] {
        mesh.add_triangle(quad, quad + 1, quad + 2);
        mesh.add_triangle(quad + 1, quad + 3, quad + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The spectrum as a picture over the wave's room, low bands at the
/// bottom, made once per sound; the parts outside the part kept dimmed.
#[allow(clippy::too_many_arguments)]
fn spectrum_view(ui: &egui::Ui, p: &Palette, id: Uuid, editor: &sound::Editor, wave: egui::Rect, kept_from: f32, kept_to: f32) {
    let levels = &editor.spectrum;
    if levels.len() < sound::SPECTRUM_FRAMES * sound::SPECTRUM_BANDS {
        return;
    }
    // the accent is in its pixels: a new accent draws it again
    let key = egui::Id::unique((
        "sound_spectrum_texture",
        id,
        Arc::as_ptr(levels) as *const f32 as usize,
        p.violet_light.to_array(),
    ));
    let texture = ui.data(|data| data.get_temp::<egui::TextureHandle>(key)).unwrap_or_else(|| {
        let mut image = egui::ColorImage::filled([sound::SPECTRUM_FRAMES, sound::SPECTRUM_BANDS], egui::Color32::TRANSPARENT);
        for frame in 0..sound::SPECTRUM_FRAMES {
            for band in 0..sound::SPECTRUM_BANDS {
                let level = levels[frame * sound::SPECTRUM_BANDS + band];
                // low bands at the bottom of the picture
                image[(frame, sound::SPECTRUM_BANDS - 1 - band)] = p.violet_light.gamma_multiply(level * level * 0.95);
            }
        }
        let texture = ui
            .ctx()
            .load_texture(format!("import-sound-spectrum-{id}"), image, egui::TextureOptions::LINEAR);
        ui.data_mut(|data| data.insert_temp(key, texture.clone()));
        texture
    });
    ui.painter().image(
        texture.id(),
        wave,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        widgets::PICTURE_TINT,
    );
    let veil = crate::ui::object_stage::ground_color(p).gamma_multiply(0.65);
    for (a, b) in [(wave.left(), kept_from), (kept_to, wave.right())] {
        if b > a {
            ui.painter()
                .rect_filled(egui::Rect::from_x_y_ranges(a..=b, wave.y_range()), egui::CornerRadius::ZERO, veil);
        }
    }
}

/// One tab for the whole and one per piece, like the mesh's level strip:
/// the tab picks what the preview plays.
fn piece_strip(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    editor: &mut sound::Editor,
    bounds: &[(f32, f32)],
    rect: egui::Rect,
    actions: &mut Vec<Action>,
) {
    let radius = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(rect, radius, p.field.gamma_multiply(0.92));
    let inner = rect.shrink(3.0);
    let cut = editor.options.segment.is_some();
    let count = if cut { bounds.len() + 1 } else { 1 };
    let cell_width = (inner.width() / count as f32).max(54.0);
    let whole = bounds.last().map_or(0.0, |b| b.1) - bounds.first().map_or(0.0, |b| b.0);
    let mut picked: Option<Option<usize>> = None;
    let mut strip = ui.new_child(egui::UiBuilder::new().id_salt(("sound_strip", id)).max_rect(inner));
    crate::ui::scroll_area::ScrollArea::horizontal()
        .id_salt(("sound_strip_scroll", id))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut strip, |ui| {
            let (row, _) = ui.allocate_exact_size(Vec2::new(cell_width * count as f32, inner.height()), egui::Sense::hover());
            for slot in 0..count {
                let piece = slot.checked_sub(1);
                let cell = egui::Rect::from_min_size(
                    egui::pos2(row.left() + slot as f32 * cell_width, row.top()),
                    Vec2::new(cell_width, row.height()),
                );
                let response = ui.interact(cell, egui::Id::unique(("sound_strip_cell", id, slot)), egui::Sense::click());
                let on = editor.preview_piece == piece;
                if on {
                    ui.painter().rect_filled(cell, radius, p.raised);
                }
                let (name, length) = match piece {
                    None => (aurora_i18n::tr!("import-sound-whole").to_owned(), whole),
                    Some(index) => ((index + 1).to_string(), bounds[index].1 - bounds[index].0),
                };
                ui.painter().text(
                    egui::pos2(cell.center().x, cell.top() + 12.0),
                    egui::Align2::CENTER_CENTER,
                    name,
                    egui::FontId::proportional(12.5),
                    if on || response.hovered() { p.ink } else { p.muted },
                );
                ui.painter().text(
                    egui::pos2(cell.center().x, cell.bottom() - 10.0),
                    egui::Align2::CENTER_CENTER,
                    seconds_text(length, 1),
                    egui::FontId::proportional(10.5),
                    if on { p.violet_light } else { p.muted_dim },
                );
                if response.clicked() {
                    picked = Some(piece);
                }
            }
        });
    if let Some(piece) = picked
        && piece != editor.preview_piece
    {
        editor.preview_piece = piece;
        editor.start_at = None;
        if editor.position().is_some() || editor.preparing {
            actions.push(Action::Play(id, true));
        }
    }
}

/// The control row: the tinted play button (pause while playing), back to
/// the start, the loop, the time, and the hint.
#[allow(clippy::too_many_arguments)]
fn control_row(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    editor: &mut sound::Editor,
    bounds: &[(f32, f32)],
    rect: egui::Rect,
    actions: &mut Vec<Action>,
) {
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("sound_controls", id))
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut row;
    ui.spacing_mut().item_spacing.x = 6.0;
    let playing = editor.position();
    let small = ui.visuals().widgets.inactive.corner_radius;
    let (button, response) = ui.allocate_exact_size(Vec2::splat(CONTROLS), egui::Sense::click());
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("sound_play_button", id)), button));
    let face = if response.hovered() { 0.4 } else { 0.28 };
    ui.painter().rect_filled(button, small, p.violet.gamma_multiply(face));
    if editor.preparing {
        ui.put(
            egui::Rect::from_center_size(button.center(), Vec2::splat(16.0)),
            egui::Spinner::new().size(16.0),
        );
    } else {
        let icon = if playing.is_some() {
            "player-pause-filled"
        } else {
            "player-play-filled"
        };
        super::studio::paint_icon(
            ui,
            icon,
            egui::Rect::from_center_size(button.center(), Vec2::splat(16.0)),
            p.violet_pale,
        );
    }
    let tip = if playing.is_some() {
        aurora_i18n::tr!("import-sound-pause")
    } else {
        aurora_i18n::tr!("common-play")
    };
    if response.on_hover_text(tip).clicked() && !editor.preparing {
        match playing {
            // a pause keeps the place, and the next play starts there
            Some(position) => {
                editor.start_at = Some(position);
                actions.push(Action::Play(id, false));
            }
            None => actions.push(Action::Play(id, true)),
        }
    }
    if widgets::icon_button(ui, p, "player-skip-back-filled", aurora_i18n::tr!("import-sound-back"), true) {
        editor.start_at = None;
        if playing.is_some() {
            actions.push(Action::SeekSound(id, 0.0));
        }
    }
    if widgets::icon_toggle(ui, p, "repeat", aurora_i18n::tr!("import-sound-loop"), editor.looping) {
        editor.looping = !editor.looping;
        // the voice plays again from where it is, with or without the loop
        if let Some(position) = playing {
            editor.start_at = Some(position);
            actions.push(Action::Play(id, true));
        }
    }
    let (from, to) = region(editor, bounds);
    let now = playhead(editor).unwrap_or(0.0);
    ui.add_space(4.0);
    ui.label(RichText::new(clock(now)).size(12.5));
    ui.label(RichText::new(format!("/ {}", clock(to - from))).size(12.5).color(p.muted));
    let hint = aurora_i18n::tr!("import-sound-stage-hint");
    let font = egui::FontId::proportional(11.5);
    let width = ui.painter().layout_no_wrap(hint.to_owned(), font.clone(), p.muted).size().x;
    if width < ui.available_width() - 8.0 {
        widgets::paint_elided(
            ui,
            hint,
            egui::pos2(rect.right() - width, rect.center().y),
            width + 1.0,
            font,
            p.muted,
        );
    }
}

/// A time as minutes, seconds and tenths: 0:03.2.
pub(super) fn clock(seconds: f32) -> String {
    let seconds = seconds.max(0.0);
    let minutes = (seconds / 60.0).floor();
    let rest = seconds - minutes * 60.0;
    let tenths = format!("{rest:04.1}");
    // 59.96 rounds to 60.0: carry it into the minutes
    if tenths.starts_with("60") {
        return format!("{}:00.0", minutes as u32 + 1);
    }
    format!("{}:{tenths}", minutes as u32)
}

pub(super) fn seek_step(ui: &egui::Ui, response: &egui::Response, position: f32, step: f32) -> Option<f32> {
    use egui::accesskit::{Action, ActionData};
    let focused = response.has_focus();
    if focused {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    ui.input(|input| {
        let requested = input
            .accesskit_action_requests(response.id, Action::SetValue)
            .filter_map(|request| match request.data {
                Some(ActionData::NumericValue(value)) if value.is_finite() => Some(value as f32),
                _ => None,
            })
            .last();
        let mut right = input.num_accesskit_action_requests(response.id, Action::Increment);
        let mut left = input.num_accesskit_action_requests(response.id, Action::Decrement);
        if focused {
            right += input.num_presses(egui::Key::ArrowRight);
            left += input.num_presses(egui::Key::ArrowLeft);
        }
        requested.or((right != left).then_some(position + (right as f32 - left as f32) * step))
    })
}
