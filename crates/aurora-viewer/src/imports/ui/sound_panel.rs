//! Cached waveform, synchronized playhead and non-destructive crop / gain.
use super::*;

#[cfg(test)]
mod tests;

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
    let duration = source.duration();
    if duration <= 0.0 {
        return;
    }
    widgets::section_header(ui, p, "file-music-filled", aurora_i18n::tr!("import-preview"));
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
    ui.label(info).on_hover_text(aurora_i18n::tr!("import-sound-conversion"));
    let before = editor.options;
    let selection_duration = editor.options.duration(source);
    let minimum = duration.min(0.001);
    let playhead = widgets::surface(ui, p, |ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 104.0), egui::Sense::click_and_drag());
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique(("sound_waveform", id)), rect));
        let playhead = seek_bar(ui, p, id, editor, duration, selection_duration, actions);
        let start = track_x(rect, editor.options.start, duration);
        let end = track_x(rect, editor.options.end.unwrap_or(duration), duration);
        let cursor = playhead.map(|position| track_x(rect, editor.options.start + position, duration));
        let bars = 160;
        for index in 0..bars {
            let peak_start = index * editor.peaks.len() / bars;
            let peak_end = ((index + 1) * editor.peaks.len() / bars)
                .max(peak_start + 1)
                .min(editor.peaks.len());
            let peak = editor
                .peaks
                .get(peak_start..peak_end)
                .unwrap_or(&[])
                .iter()
                .copied()
                .fold(0.0_f32, f32::max);
            let x = rect.left() + (index as f32 + 0.5) * rect.width() / bars as f32;
            let amplified = peak * editor.options.gain;
            let height = (amplified.min(1.0) * rect.height() * 0.46).max(1.0);
            let color = if x < start || x > end {
                p.muted_dim
            } else if amplified > 1.0 {
                p.warn
            } else if cursor.is_some_and(|cursor| x <= cursor) {
                p.teal
            } else {
                p.violet_light
            };
            ui.painter().line_segment(
                [egui::pos2(x, rect.center().y - height), egui::pos2(x, rect.center().y + height)],
                egui::Stroke::new(2.0, color),
            );
        }
        for x in [start, end] {
            ui.painter().vline(x, rect.y_range(), egui::Stroke::new(2.0, p.violet));
        }
        if let Some(seconds) = editor.options.segment {
            let count = editor.options.pieces(source).unwrap_or(1);
            for index in 1..count {
                let time = editor.options.start + index as f32 * seconds;
                let x = track_x(rect, time, duration);
                ui.painter().vline(x, rect.y_range(), egui::Stroke::new(1.0, p.muted));
            }
        }
        if let Some(cursor) = cursor {
            ui.painter().vline(cursor, rect.y_range(), egui::Stroke::new(1.5, p.ink));
        }
        let handle = egui::Id::unique(("sound_crop_handle", id));
        if (response.clicked() || response.dragged())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            if response.clicked() || response.drag_started() {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(handle, (pointer.x - start).abs() <= (pointer.x - end).abs()));
            }
            let time = ((pointer.x - rect.left()) / rect.width() * duration).clamp(0.0, duration);
            if ui.ctx().data(|data| data.get_temp::<bool>(handle)).unwrap_or(true) {
                editor.options.start = time.min(editor.options.end.unwrap_or(duration) - minimum);
            } else {
                editor.options.end = Some(time.max(editor.options.start + minimum));
            }
        }
        response
            .on_hover_text(aurora_i18n::tr!("import-sound-crop-help"))
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        playhead
    });
    ui.horizontal(|ui| {
        if action_button_if(
            ui,
            p,
            "player-play-filled",
            aurora_i18n::tr!("common-play"),
            ActionKind::Flat,
            Vec2::new(0.0, 26.0),
            !editor.preparing,
        )
        .clicked()
        {
            actions.push(Action::Play(id, true));
        }
        if action_button_if(
            ui,
            p,
            "player-stop-filled",
            aurora_i18n::tr!("common-stop"),
            ActionKind::Flat,
            Vec2::new(0.0, 26.0),
            playhead.is_some() || editor.preparing,
        )
        .clicked()
        {
            actions.push(Action::Play(id, false));
        }
        if editor.preparing {
            ui.spinner();
        }
        let position = playhead.unwrap_or(0.0);
        ui.label(
            RichText::new(format!("{position:.2} / {selection_duration:.2} s"))
                .small()
                .color(p.muted),
        )
        .on_hover_text(aurora_i18n::tr!(
            "import-sound-selection",
            duration = format!("{selection_duration:.3}")
        ));
    });
    let mut commit_gain = false;
    let mut dragging_gain = false;
    ui.horizontal(|ui| {
        ui.label(aurora_i18n::tr!("import-sound-volume"));
        let mut volume = editor.options.gain * 100.0;
        let slider = ui.add(egui::Slider::new(&mut volume, 0.0..=sound::MAX_GAIN * 100.0).suffix(" %"));
        dragging_gain = slider.dragged();
        commit_gain = slider.drag_stopped();
        if slider.changed() {
            editor.options.gain = volume / 100.0;
        }
    });
    ui.horizontal(|ui| {
        ui.label(aurora_i18n::tr!("import-sound-start"));
        ui.add(
            egui::DragValue::new(&mut editor.options.start)
                .range(0.0..=editor.options.end.unwrap_or(duration) - minimum)
                .speed(0.01)
                .fixed_decimals(3)
                .suffix(" s"),
        );
        ui.label(aurora_i18n::tr!("import-sound-end"));
        let mut end = editor.options.end.unwrap_or(duration);
        if ui
            .add(
                egui::DragValue::new(&mut end)
                    .range(editor.options.start + minimum..=duration)
                    .speed(0.01)
                    .fixed_decimals(3)
                    .suffix(" s"),
            )
            .changed()
        {
            editor.options.end = Some(end);
        }
        if widgets::action_button(
            ui,
            p,
            "refresh",
            aurora_i18n::tr!("common-reset"),
            ActionKind::Flat,
            Vec2::new(0.0, 26.0),
        )
        .clicked()
        {
            editor.options = Default::default();
        }
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let mut split = editor.options.segment.is_some();
        if checkbox(ui, p, &mut split, aurora_i18n::tr!("import-sound-split")).changed() {
            editor.options.segment = split.then_some((limit as f32).min(editor.options.duration(source)).max(0.1));
        }
        if let Some(seconds) = &mut editor.options.segment {
            ui.label(aurora_i18n::tr!("import-sound-piece-max"));
            ui.add(
                egui::DragValue::new(seconds)
                    .range(0.1..=limit as f32)
                    .speed(0.1)
                    .max_decimals(3)
                    .suffix(" s"),
            );
        }
    });
    if editor.options.segment.is_some() {
        let count = editor.options.pieces(source).unwrap_or(1);
        ui.label(
            RichText::new(aurora_i18n::tr!(
                "import-sound-pieces",
                count = count,
                first = sound::piece_name(name, 0),
                last = sound::piece_name(name, count - 1)
            ))
            .small()
            .color(p.muted),
        );
    }
    if !editor.options.importable(source, limit) {
        ui.label(
            RichText::new(aurora_i18n::tr!("import-sound-too-long", limit = limit))
                .small()
                .color(p.warn),
        );
    }
    let peaks = &editor.peaks;
    let from = (editor.options.start / duration * peaks.len() as f32).floor() as usize;
    let to = (editor.options.end.unwrap_or(duration) / duration * peaks.len() as f32).ceil() as usize;
    if peaks
        .get(from..to.min(peaks.len()))
        .is_some_and(|peaks| peaks.iter().any(|peak| peak * editor.options.gain > 1.0))
    {
        ui.label(RichText::new(aurora_i18n::tr!("import-sound-clipping")).small().color(p.warn));
    }
    if before.start != editor.options.start || before.end != editor.options.end {
        actions.push(Action::Play(id, false));
    }
    if commit_gain || (before.gain != editor.options.gain && !dragging_gain) {
        actions.push(Action::SoundGain(id));
    }
    if playhead.is_some() || editor.preparing {
        ui.ctx().request_repaint();
    }
}

fn track_x(rect: egui::Rect, time: f32, duration: f32) -> f32 {
    rect.left() + rect.width() * (time / duration).clamp(0.0, 1.0)
}

fn seek_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    id: Uuid,
    editor: &mut sound::Editor,
    duration: f32,
    selection_duration: f32,
    actions: &mut Vec<Action>,
) -> Option<f32> {
    let mut playhead = editor.seek_drag.or_else(|| editor.position());
    let enabled = playhead.is_some() && selection_duration > 0.0;
    let (rect, slider) = ui
        .add_enabled_ui(enabled, |ui| {
            ui.allocate_exact_size(Vec2::new(ui.available_width(), ui.spacing().interact_size.y), egui::Sense::drag())
        })
        .inner;
    let enabled = slider.enabled();
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("sound_seek_slider", id)), rect));

    let start = editor.options.start;
    let step = duration / rect.width().max(1.0);
    let clamp = |position: f32| position.clamp(0.0, selection_duration);
    let position = playhead.unwrap_or(0.0);
    if enabled {
        let pointer = slider.interact_pointer_pos().map(|pos| clamp((pos.x - rect.left()) * step - start));
        if slider.dragged() {
            if let Some(pointer) = pointer {
                editor.seek_drag = Some(pointer);
                playhead = Some(pointer);
            }
        } else {
            let dragged = editor.seek_drag.take();
            let target = pointer
                .filter(|_| slider.drag_stopped())
                .or(dragged)
                .or_else(|| seek_step(ui, &slider, position, step));
            if let Some(target) = target.map(clamp).filter(|target| dragged.is_some() || *target != position) {
                actions.push(Action::SeekSound(id, target));
                playhead = Some(target);
            }
        }
    }

    let position = playhead.unwrap_or(0.0);
    let rail = egui::Rect::from_x_y_ranges(rect.x_range(), rect.center().y - 2.0..=rect.center().y + 2.0);
    let start_x = track_x(rect, start, duration);
    let end_x = track_x(rect, start + selection_duration, duration);
    let thumb_x = track_x(rect, start + position, duration);
    let rounding = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(rail, rounding, p.raised);
    ui.painter().rect_filled(
        egui::Rect::from_x_y_ranges(start_x..=end_x, rail.y_range()),
        rounding,
        p.violet.gamma_multiply(0.65),
    );
    if enabled {
        ui.painter()
            .rect_filled(egui::Rect::from_x_y_ranges(start_x..=thumb_x, rail.y_range()), rounding, p.teal);
    }
    let thumb = egui::pos2(thumb_x, rect.center().y);
    ui.painter().circle_filled(thumb, 5.0, if enabled { p.ink } else { p.muted });
    if slider.has_focus() {
        ui.painter().circle_stroke(thumb, 7.0, egui::Stroke::new(1.0, p.violet_light));
    }

    let label = aurora_i18n::tr!("import-sound-seek");
    slider.widget_info(|| egui::WidgetInfo::slider(enabled, f64::from(position), label));
    if enabled {
        use egui::accesskit::Action;
        ui.ctx().accesskit_node_builder(slider.id, |node| {
            node.set_min_numeric_value(0.0);
            node.set_max_numeric_value(f64::from(selection_duration));
            node.set_numeric_value_step(f64::from(step));
            node.add_action(Action::SetValue);
            node.add_action(Action::Decrement);
            node.add_action(Action::Increment);
        });
    }
    slider.on_hover_text(label);
    playhead
}

fn seek_step(ui: &egui::Ui, slider: &egui::Response, position: f32, step: f32) -> Option<f32> {
    use egui::accesskit::{Action, ActionData};
    let focused = slider.has_focus();
    if focused {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                slider.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    ui.input(|input| {
        let requested = input
            .accesskit_action_requests(slider.id, Action::SetValue)
            .filter_map(|request| match request.data {
                Some(ActionData::NumericValue(value)) if value.is_finite() => Some(value as f32),
                _ => None,
            })
            .last();
        let mut right = input.num_accesskit_action_requests(slider.id, Action::Increment);
        let mut left = input.num_accesskit_action_requests(slider.id, Action::Decrement);
        if focused {
            right += input.num_presses(egui::Key::ArrowRight);
            left += input.num_presses(egui::Key::ArrowLeft);
        }
        requested.or((right != left).then_some(position + (right as f32 - left as f32) * step))
    })
}
