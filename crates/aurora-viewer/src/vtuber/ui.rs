//! The VTuber window: start and stop with the tracking's state above, and a
//! page for each thing to set: the camera that tracks, what it moves and how
//! smoothly, part by part, and the stream (the background, the framing, the
//! camera for OBS).

use super::{
    Background, EyeSource, Framing, MouthSource, Place, Settings, Smoothness, TrackingSource, Vtuber,
    camera_out::{Size, State},
};
use crate::theme::Palette;
use crate::ui::{
    sheet,
    widgets::{self, ActionKind, ChoiceList, Floater},
};
use aurora_vtuber::{Status, Tracked};
use egui::{Color32, Pos2, RichText, Stroke, Vec2};
use std::time::Instant;

/// What the window asks the viewer to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    /// A setting the trackers start with changed: start them again.
    Restart,
    /// The mouth follows the voice, or no longer does.
    Voice,
    Recenter,
    Reframe,
    /// Track in the studio, or in the world.
    Place(Place),
    HideInterface,
    StartCamera,
    StopCamera,
}

/// The window's pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Camera,
    Tracking,
    Stream,
}

const SIZE: Vec2 = Vec2::new(420.0, 560.0);
const BUTTON_H: f32 = 28.0;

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
    v.poll_devices();
    if v.devices.is_none() && v.video.is_none() {
        v.list_devices();
    }
    if v.running() || v.measuring_until.is_some() || v.teaching.is_some() || v.camera_out.wanted() {
        ctx.request_repaint();
    }
    let tracked = v.tracked();
    let mut floater = Floater::new("vtuber", aurora_i18n::tr!("vtuber-title"), egui::pos2(24.0, 110.0), SIZE).steady_size();
    floater.min_size = Vec2::new(400.0, 300.0);
    floater.show(ctx, p, open, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        ui.set_max_width(ui.available_width());
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        header(v, settings, tracked.as_ref(), ui, p, &mut actions);
        let mut page = v.page;
        let tab = |page, icon, label| sheet::PageTab {
            page,
            icon,
            label,
            disabled: None,
        };
        sheet::page_tabs(
            ui,
            p,
            &[
                tab(Page::Camera, "video-filled", aurora_i18n::tr!("vtuber-page-camera")),
                tab(Page::Tracking, "user-scan", aurora_i18n::tr!("vtuber-page-tracking")),
                tab(Page::Stream, "broadcast", aurora_i18n::tr!("vtuber-page-stream")),
            ],
            &mut page,
            None,
            &mut false,
        );
        v.page = page;
        v.vmc_editing = false;
        // (each page scrolls on its own)
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(("vtuber page", page as u8))
            .auto_shrink([false, false])
            .show(ui, |ui| match page {
                Page::Camera => camera_page(v, settings, tracked.as_ref(), ui, p, &mut actions),
                Page::Tracking => tracking_page(v, settings, microphone, ui, p, &mut actions),
                Page::Stream => stream_page(v, settings, restore_keys, ui, p, &mut actions),
            });
    });
    // (whatever page is shown: the port's field may have gone with its own)
    if v.vmc_moved(settings) && !actions.contains(&Action::Stop) {
        actions.push(Action::Restart);
    }
    actions
}

/// Start, or stop and recenter, and how the tracking goes: on every page.
fn header(v: &Vtuber, settings: &Settings, tracked: Option<&Tracked>, ui: &mut egui::Ui, p: &Palette, actions: &mut Vec<Action>) {
    if !v.running() {
        let width = ui.available_width();
        if widgets::primary_button_sized(ui, p, aurora_i18n::tr!("vtuber-start"), Vec2::new(width, 32.0)).clicked() {
            actions.push(Action::Start);
        }
    } else {
        ui.horizontal(|ui| {
            let button = Vec2::new(0.0, BUTTON_H);
            if widgets::action_button(
                ui,
                p,
                "player-stop-filled",
                aurora_i18n::tr!("vtuber-stop"),
                ActionKind::Flat,
                button,
            )
            .clicked()
            {
                actions.push(Action::Stop);
            }
            if v.source(settings) != TrackingSource::Vmc
                && widgets::action_button(
                    ui,
                    p,
                    "focus-centered",
                    aurora_i18n::tr!("vtuber-recenter"),
                    ActionKind::Flat,
                    button,
                )
                .on_hover_text(aurora_i18n::tr!("vtuber-recenter-tip"))
                .clicked()
            {
                actions.push(Action::Recenter);
            }
        });
    }
    status(v, tracked, ui, p);
}

/// A card with its title. Its content through one body, not one per card.
fn card(ui: &mut egui::Ui, p: &Palette, icon: &str, title: &str, body: &mut dyn FnMut(&mut egui::Ui)) {
    let mut card = sheet::card_begin(ui);
    sheet::section_title(&mut card.child, p, icon, title, |_| {});
    card.child.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
    card.child.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    card.child.add_space(2.0);
    body(&mut card.child);
    sheet::card_end(ui, p, card);
}

/// A setting's name at the left, its control at the right end.
fn row(ui: &mut egui::Ui, label: &str, tip: Option<&str>, control: &mut dyn FnMut(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        let name = ui.label(label);
        if let Some(tip) = tip {
            name.on_hover_text(tip);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
}

/// A switch at the right end of its row; its name turns it too.
fn switch(ui: &mut egui::Ui, p: &Palette, on: &mut bool, label: &str, tip: Option<&str>) -> bool {
    let before = *on;
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        let name = ui.add(egui::Label::new(label).sense(egui::Sense::click()));
        if name.clicked() {
            *on = !*on;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            widgets::switch(ui, p, on).widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, *on, label));
        });
        if let Some(tip) = tip {
            name.on_hover_text(tip);
        }
    });
    *on != before
}

fn slider(ui: &mut egui::Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, label: &str, tip: Option<&str>) {
    row(ui, label, tip, &mut |ui| {
        ui.add(egui::Slider::new(value, range.clone()).show_value(false));
    });
}

/// One of a few options: side by side in one track, or as radio buttons
/// where the language's words do not fit.
fn choice<T: Copy + PartialEq>(ui: &mut egui::Ui, p: &Palette, value: &mut T, options: &[(T, &str)]) -> bool {
    let labels: Vec<(&str, bool)> = options.iter().map(|(_, label)| (*label, true)).collect();
    let mut selected = options.iter().position(|(option, _)| option == value).unwrap_or(0);
    let changed = choose(ui, p, &mut selected, &labels);
    if changed && let Some((option, _)) = options.get(selected) {
        *value = *option;
    }
    changed
}

fn choose(ui: &mut egui::Ui, p: &Palette, selected: &mut usize, labels: &[(&str, bool)]) -> bool {
    if widgets::segmented_size(ui, labels).x <= ui.available_width() {
        return widgets::segmented(ui, p, selected, labels);
    }
    let mut changed = false;
    for (i, (label, _)) in labels.iter().enumerate() {
        changed |= widgets::radio_value(ui, p, selected, i, *label).changed();
    }
    changed
}

fn note(ui: &mut egui::Ui, p: &Palette, text: impl Into<String>) {
    ui.label(RichText::new(text).size(12.0).color(p.muted));
}

fn camera_page(
    v: &mut Vtuber,
    settings: &mut Settings,
    tracked: Option<&Tracked>,
    ui: &mut egui::Ui,
    p: &Palette,
    actions: &mut Vec<Action>,
) {
    card(ui, p, "map-pin-filled", aurora_i18n::tr!("vtuber-place"), &mut |ui| {
        let mut place = v.place;
        if choice(ui, p, &mut place, &Place::ALL.map(|place| (place, place.label()))) {
            actions.push(Action::Place(place));
        }
        note(ui, p, place.tip());
    });
    card(ui, p, "user-scan", aurora_i18n::tr!("vtuber-track-with"), &mut |ui| {
        let options = TrackingSource::ALL.map(|s| (s, s.label()));
        let mut source = v.source(settings);
        if choice(ui, p, &mut source, &options) {
            settings.source = source;
            v.demo_source = None;
            if v.running() {
                actions.push(Action::Restart);
            }
        }
        note(ui, p, source.tip());
    });
    if v.source(settings) == TrackingSource::Vmc {
        card(
            ui,
            p,
            "device-mobile-filled",
            aurora_i18n::tr!("vtuber-vmc-connection"),
            &mut |ui| v.vmc_editing = vmc(settings, ui, p),
        );
        return;
    }
    card(ui, p, "video-filled", aurora_i18n::tr!("vtuber-camera"), &mut |ui| {
        camera(v, settings, ui, p, actions);
        if switch(
            ui,
            p,
            &mut settings.camera_full_speed,
            aurora_i18n::tr!("vtuber-full-speed"),
            Some(aurora_i18n::tr!("vtuber-full-speed-tip")),
        ) {
            v.set_full_speed(settings.camera_full_speed);
        }
        if v.full_speed_refused() {
            note(ui, p, aurora_i18n::tr!("vtuber-full-speed-none"));
        }
        switch(ui, p, &mut settings.preview, aurora_i18n::tr!("vtuber-preview"), None);
        if settings.preview
            && let Some(tracked) = tracked
        {
            preview(v, tracked, ui, p);
        }
    });
}

/// What moves, part by part, in sections that fold.
fn tracking_page(v: &mut Vtuber, settings: &mut Settings, microphone: &str, ui: &mut egui::Ui, p: &Palette, actions: &mut Vec<Action>) {
    // (a tracking app reads the person itself)
    let webcam = v.source(settings) != TrackingSource::Vmc;
    let (trackers, voice) = (settings.trackers(), settings.mouth.voice());
    section(
        v.demo_section.map(|s| s == 0),
        "vtuber head",
        aurora_i18n::tr!("vtuber-section-head"),
        ui,
        p,
        &mut |ui| {
            head_section(v, settings, microphone, ui, p);
        },
    );
    section(
        v.demo_section.map(|s| s == 1),
        "vtuber body",
        aurora_i18n::tr!("vtuber-section-body"),
        ui,
        p,
        &mut |ui| {
            body_section(v, settings, webcam, ui, p);
        },
    );
    section(
        v.demo_section.map(|s| s == 2),
        "vtuber misc",
        aurora_i18n::tr!("vtuber-section-misc"),
        ui,
        p,
        &mut |ui| {
            misc_section(v, settings, webcam, ui, p);
        },
    );
    if v.running() {
        if webcam && settings.trackers() != trackers {
            actions.push(Action::Restart);
        } else if settings.mouth.voice() != voice {
            actions.push(Action::Voice);
        }
    }
}

/// A section that folds by its title. `open`: the demo's choice, over the
/// user's.
fn section(open: Option<bool>, id: &str, title: &str, ui: &mut egui::Ui, p: &Palette, body: &mut dyn FnMut(&mut egui::Ui)) {
    let title = RichText::new(title).size(15.0).strong().color(p.ink);
    widgets::collapsing_forced(ui, p, id, title, true, open, body);
}

/// How a part's switch reads: its name, what it does, and what it waits for
/// when it cannot be turned on.
struct PartRow<'a> {
    icon: &'a str,
    name: &'a str,
    about: Option<&'a str>,
    needs: Option<&'a str>,
}

/// A part of the avatar: its name with its switch, and once on, its own
/// settings and its smoothness.
fn part(
    ui: &mut egui::Ui,
    p: &Palette,
    row: &PartRow<'_>,
    on: &mut bool,
    smoothness: &mut f32,
    body: &mut dyn FnMut(&mut egui::Ui) -> bool,
) {
    let mut card = sheet::card_begin(ui);
    sheet::section_title(&mut card.child, p, row.icon, row.name, |ui| {
        ui.add_enabled_ui(row.needs.is_none(), |ui| {
            widgets::switch(ui, p, on).widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, *on, row.name));
        });
    });
    let ui_in = &mut card.child;
    ui_in.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
    ui_in.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    if let Some(text) = row.needs.or(row.about) {
        note(ui_in, p, text);
    }
    if *on && row.needs.is_none() && body(ui_in) {
        smooth(ui_in, smoothness);
    }
    sheet::card_end(ui, p, card);
}

fn smooth(ui: &mut egui::Ui, value: &mut f32) {
    slider(
        ui,
        value,
        0.0..=1.0,
        aurora_i18n::tr!("vtuber-smoothness"),
        Some(aurora_i18n::tr!("vtuber-smoothness-tip")),
    );
}

fn head_section(v: &mut Vtuber, settings: &mut Settings, microphone: &str, ui: &mut egui::Ui, p: &Palette) {
    let row = |icon, name| PartRow {
        icon,
        name,
        about: None,
        needs: None,
    };
    part(
        ui,
        p,
        &row("user-filled", aurora_i18n::tr!("vtuber-part-head")),
        &mut settings.track.head,
        &mut settings.smoothness.head,
        &mut |_| true,
    );
    card(ui, p, "eye-filled", aurora_i18n::tr!("vtuber-part-eyes"), &mut |ui| {
        choice(ui, p, &mut settings.eyes, &EyeSource::ALL.map(|e| (e, e.label())));
        if settings.eyes == EyeSource::Viewer {
            note(ui, p, aurora_i18n::tr!("vtuber-eyes-viewer-tip"));
        }
        if settings.eyes != EyeSource::Off {
            smooth(ui, &mut settings.smoothness.eyes);
        }
    });
    part(
        ui,
        p,
        &row("mood-smile-filled", aurora_i18n::tr!("vtuber-part-expressions")),
        &mut settings.track.expressions,
        &mut settings.smoothness.expressions,
        &mut |_| true,
    );
    card(ui, p, "microphone-filled", aurora_i18n::tr!("vtuber-part-mouth"), &mut |ui| {
        choice(ui, p, &mut settings.mouth, &MouthSource::ALL.map(|m| (m, m.label())));
        voice(v, settings, microphone, ui, p);
        // (the voice moves the mouth at its own pace)
        if settings.mouth.camera() {
            smooth(ui, &mut settings.smoothness.mouth);
        }
    });
}

fn body_section(v: &mut Vtuber, settings: &mut Settings, webcam: bool, ui: &mut egui::Ui, p: &Palette) {
    let row = |icon, name, about| PartRow {
        icon,
        name,
        about,
        needs: None,
    };
    // (each row holds one of the settings while its body reads the others)
    let (mut on, mut smoothness) = (settings.track, settings.smoothness);
    part(
        ui,
        p,
        &row("arrows-horizontal", aurora_i18n::tr!("vtuber-arms"), None),
        &mut on.arms,
        &mut smoothness.arms,
        &mut |ui| {
            if webcam {
                arms(v, settings, ui, p);
            }
            true
        },
    );
    let needs = (!on.arms).then(|| aurora_i18n::tr!("vtuber-hands-need-arms"));
    part(
        ui,
        p,
        &PartRow {
            needs,
            ..row("hand-stop", aurora_i18n::tr!("vtuber-part-hands"), None)
        },
        &mut on.hands,
        &mut smoothness.hands,
        &mut |_| true,
    );
    part(
        ui,
        p,
        &row("hand-finger", aurora_i18n::tr!("vtuber-part-fingers"), None),
        &mut on.fingers,
        &mut smoothness.fingers,
        &mut |_| true,
    );
    part(
        ui,
        p,
        &row(
            "arrows-vertical",
            aurora_i18n::tr!("vtuber-part-shoulders"),
            Some(aurora_i18n::tr!("vtuber-shoulders-about")),
        ),
        &mut on.shoulders,
        &mut smoothness.shoulders,
        &mut |_| true,
    );
    part(
        ui,
        p,
        &row(
            "man-filled",
            aurora_i18n::tr!("vtuber-part-spine"),
            Some(aurora_i18n::tr!("vtuber-spine-about")),
        ),
        &mut on.spine,
        &mut smoothness.spine,
        &mut |ui| {
            switch(
                ui,
                p,
                &mut settings.still_torso,
                aurora_i18n::tr!("vtuber-still-torso"),
                Some(aurora_i18n::tr!("vtuber-still-torso-tip")),
            );
            !settings.still_torso
        },
    );
    (settings.track, settings.smoothness) = (on, smoothness);
}

fn misc_section(v: &mut Vtuber, settings: &mut Settings, webcam: bool, ui: &mut egui::Ui, p: &Palette) {
    let mut card = sheet::card_begin(ui);
    let inside = &mut card.child;
    inside.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
    if webcam
        && switch(
            inside,
            p,
            &mut settings.mirror,
            aurora_i18n::tr!("vtuber-mirror"),
            Some(aurora_i18n::tr!("vtuber-mirror-tip")),
        )
    {
        v.set_mirror(settings.mirror);
    }
    let reset = inside.add_enabled_ui(settings.smoothness != Smoothness::default(), |ui| {
        widgets::action_button(
            ui,
            p,
            "refresh",
            aurora_i18n::tr!("vtuber-smoothness-reset"),
            ActionKind::Flat,
            Vec2::new(0.0, BUTTON_H),
        )
    });
    if reset.inner.clicked() {
        settings.smoothness = Smoothness::default();
    }
    sheet::card_end(ui, p, card);
}

/// The arms' depth, and "Measure my arms".
fn arms(v: &mut Vtuber, settings: &mut Settings, ui: &mut egui::Ui, p: &Palette) {
    slider(
        ui,
        &mut settings.arm_depth,
        0.0..=1.0,
        aurora_i18n::tr!("vtuber-arm-depth"),
        Some(aurora_i18n::tr!("vtuber-arm-depth-tip")),
    );
    if let Some(until) = v.measuring_until {
        let left = until.saturating_duration_since(Instant::now()).as_secs_f32();
        let text = aurora_i18n::tr!("vtuber-arms-hold", seconds = format!("{:.0}", left.ceil()));
        ui.label(RichText::new(text).strong().color(p.violet_light));
        return;
    }
    let measure = ui.add_enabled_ui(v.running(), |ui| {
        widgets::action_button(
            ui,
            p,
            "arrows-horizontal",
            aurora_i18n::tr!("vtuber-measure-arms"),
            ActionKind::Flat,
            Vec2::new(0.0, BUTTON_H),
        )
    });
    if measure
        .inner
        .on_hover_text(aurora_i18n::tr!("vtuber-measure-arms-tip"))
        .on_disabled_hover_text(aurora_i18n::tr!("vtuber-measure-arms-start"))
        .clicked()
    {
        v.arms_message = None;
        v.start_measuring_arms();
    }
    if let Some(m) = &v.arms_message {
        note(ui, p, m.as_str());
    }
}

/// The voice's level, how far it opens the mouth, and its teaching, which
/// stays there whatever moves the mouth: it opens the microphone by itself.
fn voice(v: &mut Vtuber, settings: &mut Settings, microphone: &str, ui: &mut egui::Ui, p: &Palette) {
    if v.microphone_missing() {
        ui.label(RichText::new(aurora_i18n::tr!("vtuber-mic-silent")).color(p.warn));
    } else if let Some(text) = v.teaching_note {
        ui.label(RichText::new(text).color(p.warn));
    } else if (v.running() && settings.mouth.voice()) || v.teaching.is_some() {
        note(ui, p, aurora_i18n::tr!("vtuber-voice-level"));
        let width = ui.available_width();
        widgets::progress(ui, p, "vtuber_voice_level", v.voice_level, width, "", None);
    }
    if settings.mouth.voice() {
        slider(
            ui,
            &mut settings.voice_sensitivity,
            0.3..=3.0,
            aurora_i18n::tr!("vtuber-mouth-sensitivity"),
            Some(aurora_i18n::tr!("vtuber-mouth-sensitivity-tip")),
        );
    }
    teach(v, settings, microphone, ui, p);
}

fn stream_page(
    v: &mut Vtuber,
    settings: &mut Settings,
    restore_keys: Option<&str>,
    ui: &mut egui::Ui,
    p: &Palette,
    actions: &mut Vec<Action>,
) {
    card(ui, p, "photo-filled", aurora_i18n::tr!("vtuber-look"), &mut |ui| {
        ui.label(aurora_i18n::tr!("vtuber-framing"));
        let options = Framing::ALL.map(|f| (f, f.label()));
        if choice(ui, p, &mut settings.framing, &options) {
            actions.push(Action::Reframe);
        }
        if v.place == Place::World {
            note(ui, p, aurora_i18n::tr!("vtuber-background-world"));
            return;
        }
        row(ui, aurora_i18n::tr!("vtuber-background"), None, &mut |ui| {
            swatches(ui, p, &mut settings.background);
        });
        note(ui, p, settings.background.label());
    });
    card(ui, p, "broadcast", aurora_i18n::tr!("vtuber-obs"), &mut |ui| {
        camera_for_obs(v, settings, ui, p, actions);
    });
    card(ui, p, "device-desktop-filled", aurora_i18n::tr!("vtuber-capture"), &mut |ui| {
        // without a shortcut the interface could not come back
        let tip = match restore_keys {
            Some(keys) if v.place == Place::World => aurora_i18n::tr!("vtuber-hide-interface-world-tip", keys = keys.to_owned()),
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
                Vec2::new(0.0, BUTTON_H),
            )
        });
        if hide.inner.clicked() {
            actions.push(Action::HideInterface);
        }
        note(ui, p, tip);
    });
    note(ui, p, aurora_i18n::tr!("vtuber-preview-note"));
}

/// The backgrounds as their colours, the studio's stage as its icon.
fn swatches(ui: &mut egui::Ui, p: &Palette, value: &mut Background) {
    ui.spacing_mut().item_spacing.x = 6.0;
    // (laid out from the right end)
    for background in Background::ALL.into_iter().rev() {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::click());
        let radius = ui.visuals().widgets.inactive.corner_radius;
        let inner = rect.shrink(3.0);
        match background.key() {
            Some([r, g, b]) => {
                // theme-guard: content — the colour laid behind the avatar
                ui.painter().rect_filled(inner, radius, Color32::from_rgb(r, g, b));
            }
            None => sheet::icon_at(ui, "photo-filled", inner.center(), 17.0, p.muted),
        }
        let selected = *value == background;
        if selected || response.hovered() || response.has_focus() {
            // (high contrast gives both the same colour: the width tells them apart)
            let usual = if selected {
                Stroke::new(2.0, p.violet)
            } else {
                Stroke::new(1.0, p.muted)
            };
            ui.painter()
                .rect_stroke(rect, radius, widgets::border_stroke(p, usual), egui::StrokeKind::Inside);
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, background.label()));
        if response.on_hover_text(background.label()).clicked() {
            *value = background;
        }
    }
}

/// The avatar's picture as OBS's virtual camera.
fn camera_for_obs(v: &mut Vtuber, settings: &mut Settings, ui: &mut egui::Ui, p: &Palette, actions: &mut Vec<Action>) {
    let now = Instant::now();
    if !cfg!(windows) {
        note(ui, p, aurora_i18n::tr!("vtuber-obs-windows"));
        return;
    }
    if !v.camera_out.wanted() && !v.camera_out.installed(now) {
        note(ui, p, aurora_i18n::tr!("vtuber-obs-missing"));
        return;
    }
    let button = Vec2::new(0.0, BUTTON_H);
    ui.horizontal(|ui| {
        if v.camera_out.wanted() {
            if widgets::action_button(
                ui,
                p,
                "player-stop-filled",
                aurora_i18n::tr!("vtuber-obs-stop"),
                ActionKind::Flat,
                button,
            )
            .clicked()
            {
                actions.push(Action::StopCamera);
            }
        } else if widgets::action_button(
            ui,
            p,
            "broadcast",
            aurora_i18n::tr!("vtuber-obs-start"),
            ActionKind::SoftAccent,
            button,
        )
        .clicked()
        {
            actions.push(Action::StartCamera);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            choice(ui, p, &mut settings.camera_size, &Size::ALL.map(|s| (s, s.label())));
        });
    });
    match v.camera_out.state(now) {
        State::Off if v.place == Place::World => note(ui, p, aurora_i18n::tr!("vtuber-obs-help-world")),
        State::Off => note(ui, p, aurora_i18n::tr!("vtuber-obs-help")),
        State::Starting => note(ui, p, aurora_i18n::tr!("vtuber-obs-starting")),
        State::On => {
            ui.label(RichText::new(aurora_i18n::tr!("vtuber-obs-on")).color(p.teal));
            if v.place == Place::Studio && settings.background.key().is_some() {
                note(ui, p, aurora_i18n::tr!("vtuber-obs-key"));
            }
        }
        State::InUse => {
            ui.label(RichText::new(aurora_i18n::tr!("vtuber-obs-in-use")).color(p.warn));
        }
        State::Failed(error) => {
            ui.label(RichText::new(aurora_i18n::tr!("vtuber-obs-failed", error = error)).color(p.warn));
        }
    }
}

/// "Teach it my voice": the button, or the step under way.
fn teach(v: &mut Vtuber, settings: &mut Settings, microphone: &str, ui: &mut egui::Ui, p: &Palette) {
    let Some(t) = &v.teaching else {
        let taught = settings.voice_profile.is_some();
        if !settings.mouth.voice() {
            note(
                ui,
                p,
                aurora_i18n::tr!(
                    "vtuber-teach-unused",
                    both = MouthSource::Both.label().to_owned(),
                    voice = MouthSource::Voice.label().to_owned()
                ),
            );
        } else if taught {
            note(ui, p, aurora_i18n::tr!("vtuber-teach-done"));
        }
        let label = if taught {
            aurora_i18n::tr!("vtuber-teach-again")
        } else {
            aurora_i18n::tr!("vtuber-teach")
        };
        if widgets::action_button(ui, p, "microphone-filled", label, ActionKind::Flat, Vec2::new(0.0, BUTTON_H))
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
    ui.label(RichText::new(prompt).strong().color(if recording { p.violet_light } else { p.ink }));
    if t.step > 0 && !recording {
        note(ui, p, aurora_i18n::tr!("vtuber-teach-ready"));
    }
    let width = ui.available_width();
    widgets::progress(
        ui,
        p,
        "vtuber_teach",
        progress.clamp(0.0, 1.0),
        width,
        &format!("{} / 6", t.step + 1),
        None,
    );
    if ui.button(aurora_i18n::tr!("vtuber-teach-cancel")).clicked() {
        v.cancel_teaching();
    }
}

/// The VMC source: the port, who may send, and how to point an app at it.
/// True while the port is being typed or dragged.
fn vmc(settings: &mut Settings, ui: &mut egui::Ui, p: &Palette) -> bool {
    let mut editing = false;
    row(ui, aurora_i18n::tr!("vtuber-vmc-port"), None, &mut |ui| {
        let port = ui.add(egui::DragValue::new(&mut settings.vmc_port).range(1024..=65535));
        editing = port.dragged() || port.has_focus();
    });
    switch(
        ui,
        p,
        &mut settings.vmc_network,
        aurora_i18n::tr!("vtuber-vmc-network"),
        Some(aurora_i18n::tr!("vtuber-vmc-network-tip")),
    );
    let port = settings.vmc_port.to_string();
    if settings.vmc_network {
        note(ui, p, aurora_i18n::tr!("vtuber-vmc-help-network", port = port));
    } else {
        note(ui, p, aurora_i18n::tr!("vtuber-vmc-help-local", port = port));
    }
    note(ui, p, aurora_i18n::tr!("vtuber-vmc-bones"));
    editing
}

/// The webcam: a list, and a button that looks for them again.
fn camera(v: &mut Vtuber, settings: &mut Settings, ui: &mut egui::Ui, p: &Palette, actions: &mut Vec<Action>) {
    if let Some(video) = &v.video {
        ui.label(video.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        return;
    }
    let mut again = false;
    match &v.devices {
        None => note(ui, p, aurora_i18n::tr!("vtuber-camera-looking")),
        Some(found) => {
            ui.horizontal(|ui| {
                let button = Vec2::new(30.0, BUTTON_H);
                // the button at the right end, the list in the room left
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    again = widgets::action_button(ui, p, "refresh", "", ActionKind::Flat, button)
                        .on_hover_text(aurora_i18n::tr!("vtuber-camera-again-tip"))
                        .clicked();
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| match found {
                        Err(e) => {
                            ui.label(RichText::new(aurora_i18n::tr!("vtuber-camera-error", error = e.clone())).color(p.warn));
                        }
                        Ok(list) => {
                            let Some(chosen) = list.iter().find(|d| d.id == settings.camera).or(list.first()) else {
                                ui.label(RichText::new(aurora_i18n::tr!("vtuber-camera-none")).color(p.warn));
                                return;
                            };
                            let before = chosen.id.clone();
                            let mut id = before.clone();
                            egui::ComboBox::from_id_salt("vtuber webcam")
                                .selected_text(chosen.name.as_str())
                                .width(ui.available_width())
                                .truncate()
                                .show_choices(ui, |ui| {
                                    for d in list {
                                        widgets::choice_value(ui, &mut id, d.id.clone(), d.name.as_str());
                                    }
                                });
                            if id != before && v.running() {
                                actions.push(Action::Restart);
                            }
                            settings.camera = id;
                        }
                    });
                });
            });
        }
    }
    if again {
        v.devices = None;
        v.list_devices();
    }
}

fn status(v: &Vtuber, tracked: Option<&Tracked>, ui: &mut egui::Ui, p: &Palette) {
    if let Some(e) = &v.vmc_error {
        ui.label(RichText::new(aurora_i18n::tr!("vtuber-status-failed", error = e.clone())).color(p.warn));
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
    let Some(status) = v.status() else {
        note(ui, p, aurora_i18n::tr!("vtuber-intro"));
        return;
    };
    let (text, color) = match status.clone() {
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
                    face = seen(t.face.is_some()),
                    body = seen(t.body.is_some()),
                    hands = hands
                ),
                p.ink,
            )
        }
    };
    let running = status == Status::Running;
    ui.label(RichText::new(text).color(color));
    if running && let Some(t) = tracked {
        // what the avatar follows, which a busy processor holds below the
        // camera's rate
        let rate = |i: usize| format!("{:.0}", t.rates[i]);
        note(
            ui,
            p,
            aurora_i18n::tr!("vtuber-status-rates", face = rate(1), body = rate(2), hands = rate(3)),
        );
    }
}

/// The camera's picture, small, with the points the trackers found.
fn preview(v: &mut Vtuber, tracked: &Tracked, ui: &mut egui::Ui, p: &Palette) {
    let Some(frame) = &tracked.frame else { return };
    let width = ui.available_width();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_vmc_port_restarts_the_receiver_once_chosen_on_any_page() {
        let palette = crate::theme::Theme::default().palette();
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut settings = Settings {
            source: TrackingSource::Vmc,
            ..Default::default()
        };
        let mut v = Vtuber {
            // (no search for webcams)
            video: Some("none.mp4".into()),
            vmc_asked: (settings.vmc_port, settings.vmc_network),
            vmc_waiting: Some((settings.vmc_port, settings.vmc_network)),
            ..Default::default()
        };
        let frame = |v: &mut Vtuber, settings: &mut Settings, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 1400.0))),
                events,
                ..Default::default()
            };
            let mut restart = false;
            let output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                let actions = show(v, settings, "", None, ui.ctx(), &palette, &mut true);
                restart = actions.contains(&Action::Restart);
            }));
            (restart, output)
        };
        let mut port_field = None;
        for _ in 0..4 {
            let (restart, output) = frame(&mut v, &mut settings, Vec::new());
            assert!(!restart, "nothing changed");
            port_field = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == settings.vmc_port.to_string() => Some(t.visual_bounding_rect().center()),
                _ => None,
            });
        }
        let pos = port_field.expect("the port's field");
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut v, &mut settings, vec![egui::Event::PointerMoved(pos), press(true)]);
        frame(&mut v, &mut settings, vec![press(false)]);
        frame(&mut v, &mut settings, Vec::new());
        assert!(v.vmc_editing);
        // each value typed is in the settings at once: not chosen yet
        settings.vmc_port += 1;
        assert!(!frame(&mut v, &mut settings, Vec::new()).0);
        // another page: its field is gone, and the port is chosen
        v.page = Page::Tracking;
        assert!(frame(&mut v, &mut settings, Vec::new()).0);
        v.vmc_asked = (settings.vmc_port, settings.vmc_network);
        assert!(!frame(&mut v, &mut settings, Vec::new()).0);
        // stopped, nothing starts by itself
        settings.vmc_port += 1;
        v.vmc_waiting = None;
        assert!(!frame(&mut v, &mut settings, Vec::new()).0);
    }

    #[test]
    fn the_voice_can_be_taught_whatever_moves_the_mouth() {
        let palette = crate::theme::Theme::default().palette();
        for mouth in MouthSource::ALL {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let mut v = Vtuber::default();
            let mut settings = Settings {
                mouth,
                ..Default::default()
            };
            let output = crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(400.0);
                head_section(&mut v, &mut settings, "", ui, &palette);
            }));
            let shown = |label: &str| {
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label))
            };
            assert!(shown(aurora_i18n::tr!("vtuber-teach")), "{mouth:?}");
            assert_eq!(shown(aurora_i18n::tr!("vtuber-mouth-sensitivity")), mouth.voice(), "{mouth:?}");
        }
    }
}
