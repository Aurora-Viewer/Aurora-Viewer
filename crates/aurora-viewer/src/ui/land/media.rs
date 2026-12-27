// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llfloaterurlentry.cpp, newview/llfloaterurlentry.h,
//   newview/llmimetypes.cpp, newview/llmimetypes.h,
//   newview/llpanellandmedia.cpp, newview/llpanellandmedia.h,
//   llui/llspinctrl.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Media" (LLPanelLandMedia: refresh, populateMIMECombo, onCommitType,
//! onCommitAny; LLFloaterURLEntry for the home page) and the MIME widget
//! sets of mime_types.xml (LLMIMETypes).

use super::{Dialog, LandUi, View, check, dim, text};
use crate::theme::Palette;
use crate::world::World;
use crate::world::land::powers;
use egui::{RichText, Vec2};
use std::collections::HashMap;
use uuid::Uuid;

/// Widget sets in the combo's order (sorted by name, "none" last), with
/// their label, default type, allow_resize and allow_looping.
pub(super) fn widgets() -> [(&'static str, &'static str, &'static str, bool, bool); 5] {
    [
        ("audio", aurora_i18n::tr!("common-sound"), "audio/*", false, true),
        ("image", aurora_i18n::tr!("common-image"), "image/*", false, false),
        ("movie", aurora_i18n::tr!("ui-land-media-movie"), "video/*", false, true),
        ("web", aurora_i18n::tr!("ui-land-media-web-browser"), "text/html", true, false),
        ("none", aurora_i18n::tr!("ui-land-media-no-contents"), "none/none", false, false),
    ]
}

/// LLMIMETypes::widgetType: exact match in mime_types.xml, else "none".
pub(super) fn widget_type(mime: &str) -> &'static str {
    match mime {
        "audio/*" | "application/ogg" | "audio/mid" | "audio/mpeg" | "audio/x-aiff" | "audio/x-wav" => "audio",
        "video/*"
        | "video/vnd.secondlife.qt.legacy"
        | "application/smil"
        | "application/octet-stream"
        | "video/mpeg"
        | "video/mp4"
        | "video/x-flv"
        | "video/quicktime"
        | "video/x-ms-asf"
        | "video/x-ms-wmv"
        | "video/x-msvideo" => "movie",
        "image/*"
        | "application/pdf"
        | "application/postscript"
        | "application/rtf"
        | "application/x-director"
        | "image/bmp"
        | "image/gif"
        | "image/jpeg"
        | "image/png"
        | "image/svg+xml"
        | "image/tiff" => "image",
        "text/html" | "application/javascript" | "application/xhtml+xml" => "web",
        "text/plain" | "text/xml" => "text",
        _ => "none",
    }
}

/// The widget set of a MIME type: (key, label, default type, allow_resize,
/// allow_looping).
pub(super) fn widget(mime: &str) -> Option<(&'static str, &'static str, &'static str, bool, bool)> {
    let w = widget_type(mime);
    widgets().into_iter().find(|x| x.0 == w)
}

pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    world: &mut World,
    images: &HashMap<Uuid, egui::TextureHandle>,
) {
    let Some(parcel) = v.parcel.clone() else {
        super::no_selection(ui, p);
        return;
    };
    let can = v.can(powers::LAND_CHANGE_MEDIA);
    let mime = if parcel.media.mime.is_empty() || parcel.media.mime == "none/none" {
        "none/none".to_owned()
    } else {
        parcel.media.mime.clone()
    };
    let w = widget(&parcel.media.mime);
    let allow_resize = w.is_some_and(|w| w.3);
    let allow_loop = w.is_some_and(|w| w.4);
    super::row(ui, p, aurora_i18n::tr!("common-type-2"), |ui| {
        let current = w.map_or("", |w| w.1);
        ui.add_enabled_ui(can, |ui| {
            egui::ComboBox::from_id_salt("land_media_type")
                .selected_text(current)
                .width(150.0)
                .show_ui(ui, |ui| {
                    for (key, label, default_type, _, _) in widgets() {
                        if ui.selectable_label(w.is_some_and(|w| w.0 == key), label).clicked() && w.is_none_or(|w| w.0 != key) {
                            // onCommitType: the widget's default type
                            world.land.update(|u| u.media_type = default_type.to_owned());
                        }
                    }
                })
                .response
                .on_hover_text(aurora_i18n::tr!("ui-land-media-specify-whether-the-url-points-to-a-movie-web"));
        });
        text(ui, p, mime);
    });
    super::row(ui, p, aurora_i18n::tr!("common-home-page"), |ui| {
        let mut url = parcel.media_url.clone();
        crate::ui::widgets::text_field(ui, false, &mut url, |b, ui| {
            egui::TextEdit::singleline(b).desired_width(ui.available_width() - 80.0)
        });
        if super::button(ui, p, aurora_i18n::tr!("common-choose"), can).clicked() {
            world.land.media_type = None;
            s.dialog = Some(Dialog::MediaUrl(parcel.media_url.clone()));
        }
    });
    super::row(ui, p, aurora_i18n::tr!("common-description"), |ui| {
        s.media_desc.sync(&parcel.media.desc);
        let r = crate::ui::widgets::text_field(ui, can, &mut s.media_desc.text, |b, _| {
            egui::TextEdit::singleline(b).desired_width(f32::INFINITY)
        });
        let r = r.on_hover_text(aurora_i18n::tr!("ui-land-media-text-displayed-beside-the-play-load-button"));
        if let Some(d) = s.media_desc.after(&r) {
            world.land.update(|u| u.media_desc = d);
        }
    });
    ui.horizontal_top(|ui| {
        super::key(ui, p, aurora_i18n::tr!("ui-land-media-replace-texture"));
        let size = Vec2::new(64.0, 80.0);
        let (rect, r) = ui.allocate_exact_size(size, if can { egui::Sense::click() } else { egui::Sense::hover() });
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
        let id = parcel.media.media_id;
        if !id.is_nil() {
            s.wanted_images.insert(id);
            if let Some(t) = images.get(&id) {
                ui.painter().image(
                    t.id(),
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    super::super::widgets::PICTURE_TINT,
                );
            }
        }
        if r.on_hover_text(aurora_i18n::tr!("common-click-to-select-an-image")).clicked() {
            s.texture_snapshot = false;
            s.texture.open_copy_transfer(aurora_i18n::tr!("ui-land-media-media-texture"), id);
        }
        s.texture.drop_target_slot_copy_transfer(ui, rect, can, 0);
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                RichText::new(aurora_i18n::tr!("ui-land-media-objects-using-this-texture-show-the-movie-or-web"))
                    .size(12.0)
                    .color(p.muted),
            )
            .wrap(),
        );
    });
    ui.horizontal(|ui| {
        ui.add_space(super::KEY_W);
        let (r, on) = check(
            ui,
            p,
            can,
            parcel.media.auto_scale,
            aurora_i18n::tr!("ui-land-media-automatic-scaling"),
        );
        r.clone().on_hover_text(aurora_i18n::tr!(
            "ui-land-media-selecting-this-option-automatically-scales-the-content-of-this"
        ));
        if r.changed() {
            world.land.update(|u| u.media_auto_scale = on);
        }
    });
    super::row(ui, p, aurora_i18n::tr!("common-size"), |ui| {
        // disallowed sizes show 0 (findAllowResize)
        let shown = if allow_resize {
            (parcel.media.width, parcel.media.height)
        } else {
            (0, 0)
        };
        let target = media_target(world);
        let (mut width, mut height) = media_size_start(ui, target, shown);
        let tip = aurora_i18n::tr!("ui-land-media-web-media-size-leave-0-for-the-default");
        let (rw, rh) = media_size_fields(ui, target, |ui| {
            let rw = ui.add_enabled(can && allow_resize, media_size_field(&mut width)).on_hover_text(tip);
            let rh = ui
                .add_enabled(can && allow_resize, media_size_field(&mut height))
                .on_hover_text(tip);
            (rw, rh)
        });
        dim(ui, p, "pixels");
        if let Some((w, h)) = media_size_end(ui, target, &rw, &rh, shown, (width, height)) {
            world.land.update(|u| {
                u.media_width = w;
                u.media_height = h;
            });
        }
    });
    super::row(ui, p, aurora_i18n::tr!("ui-land-media-options"), |ui| {
        // DEV-10042: no looping for static types
        let (r, on) = check(
            ui,
            p,
            can && allow_loop,
            allow_loop && parcel.media.looping,
            aurora_i18n::tr!("ui-land-media-looping"),
        );
        r.clone()
            .on_hover_text(aurora_i18n::tr!("ui-land-media-loop-media-when-playback-ends-it-starts-again"));
        if r.changed() {
            world.land.update(|u| u.media_loop = on);
        }
    });
}

/// The fields' range: LLPanelLandMedia's media_size_width / _height spinners.
pub(super) const MEDIA_SIZE_MAX: i32 = 1024;

/// The media size the fields of a frame start from: the parcel's, or the size
/// a drag has reached while the mouse button is held. The fields start again
/// from the parcel at each frame and egui no longer reports the drag on the
/// release frame, so without it the release would send the parcel's size
/// back (#5700). Only the dragged field is held: the other one follows the
/// parcel, so a parcel refresh during the drag is not sent back as an edit.
/// The held value belongs to the parcel `target` (region, local id): a
/// selection that turns into another parcel during the drag (cut, joined, or
/// another one picked) cancels the drag, and its release sends nothing.
pub(super) fn media_size_start(ui: &egui::Ui, target: MediaTarget, shown: (i32, i32)) -> (i32, i32) {
    let id = media_size_id(ui);
    let held = ui.data(|d| d.get_temp::<(MediaTarget, HeldMediaSize)>(id));
    if held.is_some() && !ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
        // a drag that ended out of sight (window closed during it)
        ui.data_mut(|d| d.remove::<(MediaTarget, HeldMediaSize)>(id));
        return shown;
    }
    let held = held_for(held, target);
    if held == Some(HeldMediaSize::Cancelled) {
        ui.data_mut(|d| d.insert_temp(id, (target, HeldMediaSize::Cancelled)));
    }
    with_held(shown, held)
}

/// Ends the media size fields' frame: keeps a dragged field's value until the
/// release, and returns the size to send once a field is committed (typed,
/// stepped with the arrow keys or released after a drag), each edited value
/// clamped to the range (`media_size_value`). A cancelled drag (above) sends
/// nothing on its release.
pub(super) fn media_size_end(
    ui: &egui::Ui,
    target: MediaTarget,
    width: &egui::Response,
    height: &egui::Response,
    shown: (i32, i32),
    edited: (i32, i32),
) -> Option<(i32, i32)> {
    let id = media_size_id(ui);
    let cancelled = ui
        .data(|d| d.get_temp::<(MediaTarget, HeldMediaSize)>(id))
        .is_some_and(|(_, h)| h == HeldMediaSize::Cancelled);
    if !cancelled {
        if width.dragged() {
            ui.data_mut(|d| d.insert_temp(id, (target, HeldMediaSize::Width(edited.0))));
        } else if height.dragged() {
            ui.data_mut(|d| d.insert_temp(id, (target, HeldMediaSize::Height(edited.1))));
        }
    }
    let commit = |r: &egui::Response| (r.changed() && !r.dragged()) || r.drag_stopped();
    if !commit(width) && !commit(height) {
        return None;
    }
    ui.data_mut(|d| d.remove::<(MediaTarget, HeldMediaSize)>(id));
    if cancelled {
        return None;
    }
    Some((media_size_value(shown.0, edited.0), media_size_value(shown.1, edited.1)))
}

/// The parcel the media size fields edit: (region, local id) of the land
/// selection.
pub(super) type MediaTarget = Option<(aurora_net::RegionHandle, i32)>;

/// The parcel the land window shows, for `media_size_start` / `_end`.
pub(super) fn media_target(world: &World) -> MediaTarget {
    let sel = world.land.sel.as_ref()?;
    Some((sel.handle, sel.local_id()?))
}

/// The one media size field a drag holds, with the value it has reached, or
/// a drag cancelled because the parcel changed under it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum HeldMediaSize {
    Width(i32),
    Height(i32),
    Cancelled,
}

/// What a drag holds for the parcel `target`: a value held for another
/// parcel is not carried over, it cancels the drag.
fn held_for(held: Option<(MediaTarget, HeldMediaSize)>, target: MediaTarget) -> Option<HeldMediaSize> {
    held.map(|(of, h)| if of == target { h } else { HeldMediaSize::Cancelled })
}

/// The size the fields start from: the parcel's, with the dragged field's
/// value in place of its own.
fn with_held(shown: (i32, i32), held: Option<HeldMediaSize>) -> (i32, i32) {
    match held {
        Some(HeldMediaSize::Width(w)) => (w, shown.1),
        Some(HeldMediaSize::Height(h)) => (shown.0, h),
        Some(HeldMediaSize::Cancelled) | None => shown,
    }
}

/// One media size field, the same in both interface styles.
/// - A scripted 2048 stays until it is edited, as the reference viewers keep
///   it (#5700): drawing it must not change it.
/// - A typed value is committed on Enter or when the field loses focus, not
///   at each keystroke, like Firestorm's spinner (`LLSpinCtrl::onEditorCommit`,
///   indra/llui/llspinctrl.cpp): typing 600 sends 600, not 6 then 60.
/// - A field left with the number it shows changes nothing
///   (`LLSpinCtrl::onEditorLostFocus`): egui would read a scripted 2048 back
///   clamped to 1024, so its own number is not read as an edit.
pub(super) fn media_size_field(value: &mut i32) -> egui::DragValue<'_> {
    let shown = f64::from(*value);
    egui::DragValue::new(value)
        .custom_parser(move |text| aurora_i18n::parse_number(text).filter(|v| *v != shown))
        .range(0..=MEDIA_SIZE_MAX)
        .clamp_existing_to_range(false)
        .update_while_editing(false)
}

/// Draws the media size fields under an id of the parcel they edit. A size
/// typed but not yet committed belongs to that parcel: when the selection
/// changes under it (the parcel subdivided or joined, another one selected),
/// the fields get new ids, so the draft is dropped instead of being committed
/// to the new parcel on Enter, like a drag (`HeldMediaSize::Cancelled`).
pub(super) fn media_size_fields<R>(ui: &mut egui::Ui, target: MediaTarget, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.push_id(("land-media-size-fields", target), add).inner
}

fn media_size_id(ui: &egui::Ui) -> egui::Id {
    ui.scope_id().with("land-media-size")
}

/// The value one media size field sends. A scripted size above the range
/// (2048) is kept as long as that field is not edited
/// (`clamp_existing_to_range(false)`); an edited value is clamped, because
/// egui does not clamp the arrow keys' steps from a value out of range
/// (2048 then Down gives 2047).
fn media_size_value(shown: i32, edited: i32) -> i32 {
    if edited == shown { edited } else { edited.clamp(0, MEDIA_SIZE_MAX) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_size_keeps_an_untouched_scripted_size_and_clamps_an_edited_one() {
        // the scripted 2048 stays while that field is not edited
        assert_eq!(media_size_value(2048, 2048), 2048);
        // the arrow keys step from 2048 without egui's clamp
        assert_eq!(media_size_value(2048, 2047), MEDIA_SIZE_MAX);
        assert_eq!(media_size_value(2048, 2049), MEDIA_SIZE_MAX);
        // an edit inside the range goes as it is
        assert_eq!(media_size_value(2048, 512), 512);
        assert_eq!(media_size_value(300, 301), 301);
        assert_eq!(media_size_value(0, -1), 0);
    }

    #[test]
    fn a_drag_holds_only_its_own_field() {
        // width dragged from 512 to 600 while a refresh moves the height to 4096
        let start = with_held((512, 4096), Some(HeldMediaSize::Width(600)));
        assert_eq!(start, (600, 4096));
        // the release keeps the refreshed height, untouched, and sends the width
        assert_eq!((media_size_value(512, start.0), media_size_value(4096, start.1)), (600, 4096));
        assert_eq!(with_held((512, 300), Some(HeldMediaSize::Height(700))), (512, 700));
        assert_eq!(with_held((512, 300), None), (512, 300));
    }

    #[test]
    fn a_drag_held_for_another_parcel_is_cancelled() {
        let here = Some((7, 3));
        let width = Some((here, HeldMediaSize::Width(600)));
        assert_eq!(held_for(width, here), Some(HeldMediaSize::Width(600)));
        // the parcel cut, joined or another one selected during the drag
        assert_eq!(held_for(width, Some((7, 4))), Some(HeldMediaSize::Cancelled));
        assert_eq!(held_for(width, Some((8, 3))), Some(HeldMediaSize::Cancelled));
        assert_eq!(held_for(width, None), Some(HeldMediaSize::Cancelled));
        assert_eq!(held_for(None, here), None);
        // the new parcel's own size shows, untouched
        assert_eq!(with_held((256, 128), Some(HeldMediaSize::Cancelled)), (256, 128));
    }

    /// Types `digits` in one media size field showing 2048 for the parcel
    /// `before`, switches the selection to `after` and the parcel's size to
    /// `refreshed`, then presses Enter. Returns the commits seen while
    /// typing, then the field's value and every commit at the end.
    fn type_a_size(digits: &str, before: MediaTarget, after: MediaTarget, refreshed: i32) -> (Vec<i32>, i32, Vec<i32>) {
        type_and_leave(digits, egui::Key::Enter, before, after, refreshed)
    }

    /// The same, leaving the field with the key `leave`.
    fn type_and_leave(
        digits: &str,
        leave: egui::Key,
        before: MediaTarget,
        after: MediaTarget,
        refreshed: i32,
    ) -> (Vec<i32>, i32, Vec<i32>) {
        use crate::ui::widgets::elide_tests::Frames;
        let mut frames = Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let mut value = 2048;
        let mut commits = vec![];
        let at = std::cell::Cell::new(egui::Pos2::ZERO);
        let target = std::cell::Cell::new(before);
        let run = |frames: &mut Frames, value: &mut i32, commits: &mut Vec<i32>, events: Vec<egui::Event>| {
            frames.run(events, |ui| {
                let r = media_size_fields(ui, target.get(), |ui| ui.add(media_size_field(value)));
                at.set(r.rect.center());
                if r.changed() {
                    commits.push(*value);
                }
                // (what Tab goes to)
                let _ = ui.button("next");
            });
        };
        let key = |key: egui::Key, modifiers: egui::Modifiers| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]
        };
        run(&mut frames, &mut value, &mut commits, vec![]);
        for pressed in [true, false] {
            let pos = at.get();
            let events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            run(&mut frames, &mut value, &mut commits, events);
        }
        run(&mut frames, &mut value, &mut commits, vec![]);
        run(&mut frames, &mut value, &mut commits, key(egui::Key::A, egui::Modifiers::COMMAND));
        for digit in digits.chars() {
            run(&mut frames, &mut value, &mut commits, vec![egui::Event::Text(digit.to_string())]);
        }
        let typing = commits.clone();
        target.set(after);
        value = refreshed;
        run(&mut frames, &mut value, &mut commits, vec![]);
        run(&mut frames, &mut value, &mut commits, key(leave, egui::Modifiers::NONE));
        run(&mut frames, &mut value, &mut commits, vec![]);
        (typing, value, commits)
    }

    /// Typing a size commits it once, on Enter: one parcel update, not one
    /// per keystroke.
    #[test]
    fn a_typed_size_is_committed_once_on_enter() {
        let here = Some((7, 3));
        let (typing, value, commits) = type_a_size("600", here, here, 2048);
        assert_eq!(typing, Vec::<i32>::new(), "nothing is sent while typing");
        assert_eq!((value, commits), (600, vec![600]), "Enter sends the typed size once");
    }

    /// A field entered and left without typing sends nothing, with Enter or
    /// Tab: a scripted 2048 is not read back as 1024. One typed in is sent,
    /// clamped to the range.
    #[test]
    fn a_size_left_as_it_was_found_is_not_sent() {
        let here = Some((7, 3));
        for leave in [egui::Key::Enter, egui::Key::Tab] {
            let (_, value, commits) = type_and_leave("", leave, here, here, 2048);
            assert_eq!((value, commits), (2048, vec![]), "{leave:?}");
            let (_, value, commits) = type_and_leave("3000", leave, here, here, 2048);
            assert_eq!((value, commits), (1024, vec![1024]), "{leave:?}");
        }
    }

    /// A size typed for one parcel is dropped when the selection changes
    /// before Enter: it never goes to the new parcel.
    #[test]
    fn a_typed_size_is_dropped_when_the_parcel_changes() {
        for after in [Some((7, 4)), Some((8, 3)), None] {
            let (_, value, commits) = type_a_size("600", Some((7, 3)), after, 2048);
            assert_eq!((value, commits), (2048, vec![]), "nothing sent to {after:?}");
        }
    }

    /// A parcel update that changes the size being typed drops the draft:
    /// egui's DragValue discards its text once the value changes under it
    /// (`EditState`), so Enter sends nothing and the new size shows. The other
    /// field's draft is kept, and its commit carries this field's new size
    /// (`media_size_value` sends an untouched field as shown).
    #[test]
    fn a_typed_size_is_dropped_when_a_refresh_changes_it() {
        let here = Some((7, 3));
        let (_, value, commits) = type_a_size("600", here, here, 512);
        assert_eq!((value, commits), (512, vec![]), "the refreshed size stays, nothing sent");
    }

    #[test]
    fn widget_types_like_mime_types_xml() {
        assert_eq!(widget_type("text/html"), "web");
        assert_eq!(widget_type("video/mp4"), "movie");
        assert_eq!(widget_type("video/vnd.secondlife.qt.legacy"), "movie");
        assert_eq!(widget_type("image/png"), "image");
        assert_eq!(widget_type("text/plain"), "text");
        // no wildcard matching: unknown types are "none"
        assert_eq!(widget_type("video/webm"), "none");
        assert!(widget("text/html").is_some_and(|w| w.3 && !w.4));
    }
}
