//! The VTuber window: the webcam, start and stop, what is tracked, the
//! background and the framing, and the camera's picture with what the
//! trackers see on it.

use super::{Background, Framing, MouthSource, Settings, TrackingSource, Vtuber};
use crate::theme::Palette;
use crate::ui::widgets::{self, ActionKind, Floater};
use aurora_vtuber::{Status, Tracked};
use egui::{Color32, Pos2, Stroke, Vec2};

/// What the window asks the viewer to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    /// A setting the trackers start with changed: start them again.
    Restart,
    Recenter,
    Reframe,
    HideInterface,
}

const WIDTH: f32 = 340.0;

/// `microphone`: the voice settings' input device, for teaching the voice.
/// `restore_keys`: the shortcut that brings the interface back, if one is
/// bound (the user can change or clear it).
pub fn show(
    v: &mut Vtuber,
    settings: &mut Settings,
    microphone: &str,
    restore_keys: Option<&str>,
    ctx: &egui::Context,
    p: &Palette,
    open: &mut bool,
) -> Vec<Action> {
    let mut actions = Vec::new();
    if let Some(profile) = v.teach() {
        settings.voice_profile = Some(profile);
    }
    match v.finish_measuring_arms() {
        Some(Ok(lengths)) => {
            settings.arm_lengths = Some(lengths);
            v.arms_message = Some(aurora_i18n::tr!("vtuber-arms-measured").into());
        }
        Some(Err(())) => v.arms_message = Some(aurora_i18n::tr!("vtuber-arms-unseen").into()),
        None => {}
    }
    if v.measuring_until.is_some() {
        ctx.request_repaint();
    }
    if v.teaching.is_some() {
        ctx.request_repaint();
    }
    v.poll_devices();
    if v.devices.is_none() && v.video.is_none() {
        v.list_devices();
    }
    let tracked = v.tracked();
    if v.running() {
        ctx.request_repaint();
    }
    let mut floater = Floater::new(
        "vtuber",
        aurora_i18n::tr!("vtuber-title"),
        egui::pos2(24.0, 110.0),
        Vec2::new(WIDTH, 640.0),
    )
    .steady_size();
    floater.min_size = Vec2::new(300.0, 300.0);
    floater.show(ctx, p, open, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        ui.set_max_width(ui.available_width());
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-intro")).color(p.muted));
            ui.add_space(4.0);
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-source")).strong());
            for source in TrackingSource::ALL {
                if widgets::radio_value(ui, p, &mut settings.source, source, source.label())
                    .on_hover_text(source.tip())
                    .changed()
                    && v.running()
                {
                    actions.push(Action::Restart);
                }
            }
            if settings.source == TrackingSource::Vmc {
                vmc(settings, ui, p);
            } else {
                camera(v, settings, ui, p, &mut actions);
            }
            ui.horizontal(|ui| {
                if v.running() {
                    if widgets::action_button(
                        ui,
                        p,
                        "player-stop-filled",
                        aurora_i18n::tr!("vtuber-stop"),
                        ActionKind::Flat,
                        Vec2::new(0.0, 28.0),
                    )
                    .clicked()
                    {
                        actions.push(Action::Stop);
                    }
                    if settings.source != TrackingSource::Vmc
                        && widgets::action_button(
                            ui,
                            p,
                            "focus-centered",
                            aurora_i18n::tr!("vtuber-recenter"),
                            ActionKind::Flat,
                            Vec2::new(0.0, 28.0),
                        )
                        .on_hover_text(aurora_i18n::tr!("vtuber-recenter-tip"))
                        .clicked()
                    {
                        actions.push(Action::Recenter);
                    }
                } else if widgets::primary_button_sized(ui, p, aurora_i18n::tr!("vtuber-start"), Vec2::new(0.0, 28.0)).clicked() {
                    actions.push(Action::Start);
                }
            });
            status(v, tracked.as_ref(), ui, p);
            if settings.preview
                && let Some(tracked) = &tracked
            {
                preview(v, tracked, ui, p);
            }
            widgets::divider(ui, p);
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-track")).strong());
            let before = (settings.face, settings.hands, settings.body);
            widgets::switch_labeled(ui, p, &mut settings.face, aurora_i18n::tr!("vtuber-track-face"));
            widgets::switch_labeled(ui, p, &mut settings.hands, aurora_i18n::tr!("vtuber-track-hands"));
            widgets::switch_labeled(ui, p, &mut settings.body, aurora_i18n::tr!("vtuber-track-body"));
            if before != (settings.face, settings.hands, settings.body) && v.running() {
                actions.push(Action::Restart);
            }
            if widgets::switch_labeled(ui, p, &mut settings.mirror, aurora_i18n::tr!("vtuber-mirror"))
                .on_hover_text(aurora_i18n::tr!("vtuber-mirror-tip"))
                .changed()
            {
                v.set_mirror(settings.mirror);
            }
            widgets::switch_labeled(ui, p, &mut settings.still_torso, aurora_i18n::tr!("vtuber-still-torso"))
                .on_hover_text(aurora_i18n::tr!("vtuber-still-torso-tip"));
            ui.horizontal(|ui| {
                ui.label(aurora_i18n::tr!("vtuber-arm-depth"))
                    .on_hover_text(aurora_i18n::tr!("vtuber-arm-depth-tip"));
                ui.add(egui::Slider::new(&mut settings.arm_depth, 0.0..=1.0).show_value(false));
            });
            match v.measuring_until {
                Some(until) => {
                    let left = until.saturating_duration_since(std::time::Instant::now()).as_secs_f32();
                    ui.label(
                        egui::RichText::new(aurora_i18n::tr!("vtuber-arms-hold", seconds = format!("{:.0}", left.ceil())))
                            .strong()
                            .color(p.violet),
                    );
                }
                None => {
                    if v.running()
                        && widgets::action_button(
                            ui,
                            p,
                            "arrows-horizontal",
                            aurora_i18n::tr!("vtuber-measure-arms"),
                            ActionKind::Flat,
                            Vec2::new(0.0, 26.0),
                        )
                        .on_hover_text(aurora_i18n::tr!("vtuber-measure-arms-tip"))
                        .clicked()
                    {
                        v.arms_message = None;
                        v.start_measuring_arms();
                    }
                    if let Some(m) = &v.arms_message {
                        ui.label(egui::RichText::new(m.as_str()).small().color(p.muted));
                    }
                }
            }
            widgets::switch_labeled(ui, p, &mut settings.preview, aurora_i18n::tr!("vtuber-preview"));
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-mouth")).strong());
            ui.horizontal_wrapped(|ui| {
                for m in MouthSource::ALL {
                    if widgets::radio_value(ui, p, &mut settings.mouth, m, m.label()).changed() && v.running() {
                        actions.push(Action::Restart);
                    }
                }
            });
            if let Some(e) = &v.voice_error {
                ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-mic-error", error = e.clone())).color(p.warn));
            } else if (v.running() || v.teaching.is_some()) && settings.mouth != MouthSource::Camera {
                ui.horizontal(|ui| {
                    ui.label(aurora_i18n::tr!("vtuber-voice-level"));
                    widgets::progress(ui, p, "vtuber_voice_level", v.voice_level, 140.0, "", None);
                });
            }
            if settings.mouth != MouthSource::Camera {
                ui.horizontal(|ui| {
                    ui.label(aurora_i18n::tr!("vtuber-mouth-sensitivity"))
                        .on_hover_text(aurora_i18n::tr!("vtuber-mouth-sensitivity-tip"));
                    ui.add(egui::Slider::new(&mut settings.voice_sensitivity, 0.3..=3.0).show_value(false));
                });
                teach(v, settings, microphone, ui, p);
            }
            ui.horizontal(|ui| {
                ui.label(aurora_i18n::tr!("vtuber-smoothing"));
                ui.add(egui::Slider::new(&mut settings.smoothing, 0.0..=1.0).show_value(false));
            });
            widgets::divider(ui, p);
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-background")).strong());
            ui.horizontal_wrapped(|ui| {
                for b in Background::ALL {
                    widgets::radio_value(ui, p, &mut settings.background, b, b.label());
                }
            });
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-framing")).strong());
            ui.horizontal_wrapped(|ui| {
                for f in Framing::ALL {
                    if widgets::radio_value(ui, p, &mut settings.framing, f, f.label()).changed() {
                        actions.push(Action::Reframe);
                    }
                }
            });
            widgets::divider(ui, p);
            // without a shortcut the interface could not come back
            let tip = match restore_keys {
                Some(keys) => aurora_i18n::tr!("vtuber-hide-interface-keys-tip", keys = keys.to_owned()),
                None => aurora_i18n::tr!(
                    "vtuber-hide-interface-no-keys-tip",
                    action = aurora_i18n::tr!("keybinds-ui-feature").to_string()
                ),
            };
            let hide = ui.add_enabled_ui(restore_keys.is_some(), |ui| {
                widgets::action_button(
                    ui,
                    p,
                    "eye-off",
                    aurora_i18n::tr!("vtuber-hide-interface"),
                    ActionKind::Flat,
                    Vec2::new(0.0, 28.0),
                )
            });
            if hide.inner.on_hover_text(tip.clone()).on_disabled_hover_text(tip).clicked() {
                actions.push(Action::HideInterface);
            }
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-preview-note")).small().color(p.muted));
        });
    });
    actions
}

/// "Teach it my voice": the button, or the step under way.
fn teach(v: &mut Vtuber, settings: &mut Settings, microphone: &str, ui: &mut egui::Ui, p: &Palette) {
    let Some(t) = &v.teaching else {
        let taught = settings.voice_profile.is_some();
        if taught {
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-teach-done")).small().color(p.muted));
        }
        let label = if taught {
            aurora_i18n::tr!("vtuber-teach-again")
        } else {
            aurora_i18n::tr!("vtuber-teach")
        };
        if widgets::action_button(ui, p, "microphone", label, ActionKind::Flat, Vec2::new(0.0, 26.0))
            .on_hover_text(aurora_i18n::tr!("vtuber-teach-tip"))
            .clicked()
        {
            v.start_teaching(microphone);
        }
        return;
    };
    let (progress, recording) = t.progress();
    let prompt = match t.step {
        0 => aurora_i18n::tr!("vtuber-teach-quiet"),
        1 => aurora_i18n::tr!("vtuber-teach-a"),
        2 => aurora_i18n::tr!("vtuber-teach-i"),
        3 => aurora_i18n::tr!("vtuber-teach-u"),
        4 => aurora_i18n::tr!("vtuber-teach-e"),
        _ => aurora_i18n::tr!("vtuber-teach-o"),
    };
    ui.label(egui::RichText::new(prompt).strong().color(if recording { p.violet } else { p.ink }));
    if t.step > 0 && !recording {
        ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-teach-ready")).small().color(p.muted));
    }
    widgets::progress(
        ui,
        p,
        "vtuber_teach",
        progress.clamp(0.0, 1.0),
        200.0,
        &format!("{} / 6", t.step + 1),
        None,
    );
    if ui.button(aurora_i18n::tr!("vtuber-teach-cancel")).clicked() {
        v.cancel_teaching();
    }
}

/// The VMC source: the port, and how to point an app at it.
fn vmc(settings: &mut Settings, ui: &mut egui::Ui, p: &Palette) {
    ui.horizontal(|ui| {
        ui.label(aurora_i18n::tr!("vtuber-vmc-port"));
        ui.add(egui::DragValue::new(&mut settings.vmc_port).range(1024..=65535));
    });
    ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-vmc-help", port = settings.vmc_port.to_string())).color(p.muted));
    ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-vmc-bones")).small().color(p.muted));
}

fn camera(v: &mut Vtuber, settings: &mut Settings, ui: &mut egui::Ui, p: &Palette, actions: &mut Vec<Action>) {
    ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-camera")).strong());
    if let Some(video) = &v.video {
        ui.label(video.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        return;
    }
    match &v.devices {
        None => {
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-camera-looking")).color(p.muted));
        }
        Some(Err(e)) => {
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-camera-error", error = e.clone())).color(p.warn));
        }
        Some(Ok(list)) if list.is_empty() => {
            ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-camera-none")).color(p.warn));
        }
        Some(Ok(list)) => {
            let first = list.first().map(|d| d.id.clone()).unwrap_or_default();
            let mut chosen = if list.iter().any(|d| d.id == settings.camera) {
                settings.camera.clone()
            } else {
                first
            };
            for d in list {
                if widgets::radio_value(ui, p, &mut chosen, d.id.clone(), d.name.clone()).changed() && v.running() {
                    actions.push(Action::Restart);
                }
            }
            settings.camera = chosen;
        }
    }
    if v.devices.is_some()
        && ui
            .small_button(aurora_i18n::tr!("vtuber-camera-again"))
            .on_hover_text(aurora_i18n::tr!("vtuber-camera-again-tip"))
            .clicked()
    {
        v.devices = None;
        v.list_devices();
    }
}

fn status(v: &Vtuber, tracked: Option<&Tracked>, ui: &mut egui::Ui, p: &Palette) {
    if let Some(e) = &v.vmc_error {
        ui.label(egui::RichText::new(aurora_i18n::tr!("vtuber-status-failed", error = e.clone())).color(p.warn));
        return;
    }
    if let Some((port, state)) = v.vmc_state() {
        let text = match (state.at, state.from) {
            (Some(at), Some(from)) if at.elapsed() < std::time::Duration::from_secs(1) => aurora_i18n::tr!(
                "vtuber-vmc-receiving",
                from = from.ip().to_string(),
                bones = state.bones.len().to_string(),
                shapes = state.shapes.len().to_string()
            ),
            _ => aurora_i18n::tr!("vtuber-vmc-waiting", port = port.to_string()),
        };
        ui.label(text);
        return;
    }
    let Some(status) = v.status() else { return };
    let (text, color) = match status {
        Status::Starting => (aurora_i18n::tr!("vtuber-status-starting").to_owned(), p.muted),
        Status::Failed(e) => (aurora_i18n::tr!("vtuber-status-failed", error = e), p.warn),
        Status::Running => {
            let t = tracked.cloned().unwrap_or_default();
            let seen = |found: bool| if found { "●" } else { "○" };
            let hands = t.hands.as_ref().map_or(0, |h| h.value.iter().flatten().count());
            (
                aurora_i18n::tr!(
                    "vtuber-status-running",
                    camera = format!("{:.0}", t.rates[0]),
                    face = seen(t.face.is_some() || t.osf.is_some()),
                    body = seen(t.body.is_some()),
                    hands = hands
                ),
                p.ink,
            )
        }
    };
    ui.label(egui::RichText::new(text).color(color));
}

/// The camera's picture, small, with the points the trackers found.
fn preview(v: &mut Vtuber, tracked: &Tracked, ui: &mut egui::Ui, p: &Palette) {
    let Some(frame) = &tracked.frame else { return };
    let width = ui.available_width().min(WIDTH);
    let scale = width / frame.width as f32;
    let height = frame.height as f32 * scale;
    if v.preview.as_ref().is_none_or(|(seq, _)| *seq != frame.sequence) {
        // a quarter of the pixels is plenty for a thumbnail
        let step = (frame.width / 320).max(1) as usize;
        let (w, h) = (frame.width as usize / step, frame.height as usize / step);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let i = (y * step * frame.width as usize + x * step) * 3;
                rgb.extend_from_slice(&frame.rgb[i..i + 3]);
            }
        }
        let image = egui::ColorImage::from_rgb([w, h], &rgb);
        match &mut v.preview {
            Some((seq, texture)) => {
                texture.set(image, egui::TextureOptions::LINEAR);
                *seq = frame.sequence;
            }
            None => {
                v.preview = Some((
                    frame.sequence,
                    ui.ctx().load_texture("vtuber_preview", image, egui::TextureOptions::LINEAR),
                ))
            }
        }
    }
    let Some((_, texture)) = &v.preview else { return };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.image(
        texture.id(),
        rect,
        egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        // theme-guard: content — the camera's picture, drawn untinted
        Color32::WHITE,
    );
    let at = |x: f32, y: f32| rect.min + Vec2::new(x * scale, y * scale);
    if let Some(face) = &tracked.face {
        for (i, l) in face.value.landmarks.iter().enumerate() {
            if i % 3 == 0 || i >= 468 {
                painter.circle_filled(at(l.x, l.y), 1.0, p.teal);
            }
        }
    }
    if let Some(face) = &tracked.osf {
        for l in &face.value.points {
            painter.circle_filled(at(l.x, l.y), 1.5, p.teal);
        }
        for pupil in face.value.pupils.iter().flatten() {
            painter.circle_filled(at(pupil.x, pupil.y), 2.0, p.violet);
        }
    }
    if let Some(body) = &tracked.body {
        use aurora_vtuber::body::point as b;
        let bones = [
            (b::LEFT_SHOULDER, b::RIGHT_SHOULDER),
            (b::LEFT_SHOULDER, b::LEFT_ELBOW),
            (b::LEFT_ELBOW, b::LEFT_WRIST),
            (b::RIGHT_SHOULDER, b::RIGHT_ELBOW),
            (b::RIGHT_ELBOW, b::RIGHT_WRIST),
            (b::LEFT_SHOULDER, b::LEFT_HIP),
            (b::RIGHT_SHOULDER, b::RIGHT_HIP),
            (b::LEFT_HIP, b::RIGHT_HIP),
        ];
        for (a, c) in bones {
            if body.value.seen(a) && body.value.seen(c) {
                let (a, c) = (body.value.points[a].image, body.value.points[c].image);
                painter.line_segment([at(a.x, a.y), at(c.x, c.y)], Stroke::new(2.0, p.violet));
            }
        }
    }
    if let Some(hands) = &tracked.hands {
        const LINKS: [(usize, usize); 20] = [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 4),
            (0, 5),
            (5, 6),
            (6, 7),
            (7, 8),
            (5, 9),
            (9, 10),
            (10, 11),
            (11, 12),
            (9, 13),
            (13, 14),
            (14, 15),
            (15, 16),
            (13, 17),
            (17, 18),
            (18, 19),
            (19, 20),
        ];
        for hand in hands.value.iter().flatten() {
            for (a, c) in LINKS {
                let (a, c) = (hand.image[a], hand.image[c]);
                painter.line_segment([at(a.x, a.y), at(c.x, c.y)], Stroke::new(1.5, p.teal));
            }
        }
    }
}
