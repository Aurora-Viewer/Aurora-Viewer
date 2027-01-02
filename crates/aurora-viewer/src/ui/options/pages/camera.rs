// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Megapahit sources (indra/):
//   newview/skins/default/xui/en/panel_preferences_move.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Liny Odell (camera kept after teleport), nya
//     (Exodus Viewer, mouselook combat options) and JogiTE Clip (patch
//     provided, camera kept after teleport)
//   [Megapahit] newview/skins/default/xui/en/panel_preferences_move.xml
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by HadetTheUndying (Megapahit viewer#23, over-the-shoulder camera)
// Megapahit's changes to these sources: by HadetTheUndying (Megapahit viewer#23).
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Preferences › Camera: the Legacy Viewer's "Move & View › View" and
//! "Mouselook" camera settings (panel_preferences_move.xml), the camera
//! presets and the phototools offsets. The page's reset also brings the
//! live view back behind the avatar (`OptionsResult::reset_camera`).

use super::super::COMBO_W;
use super::super::cx::{Custom, Cx, Nothing, field, fields};
use crate::camera::{CameraPreset, DEFAULT_FOV, FOV_RANGE, SMOOTHING_RANGE};

// The offsets' fields are the camera position window's
// (`ui::camera_position`), which keeps a value set past their range.
use crate::ui::camera_position::{mark_custom as custom, offset_fields as offset};
use crate::ui::widgets::ChoiceList as _;

pub fn page(cx: &mut Cx, tab: usize) {
    use aurora_i18n::tr;
    match tab {
        0 => {
            cx.group(tr!("common-viewpoint"), |cx| {
                cx.greyed(cx.st.rlva_camera_preset_locked);
                let names: Vec<&str> = CameraPreset::ALL.iter().map(|v| v.label()).collect();
                cx.keywords(&names.join(" ")).row(
                    tr!("ui-options-camera-preset"),
                    tr!("ui-options-camera-firestorm-views-camera-presets"),
                    &fields!(camera.preset, camera.camera_offset, camera.focus_offset),
                    |ui, s| {
                        let c = &mut s.camera;
                        let mut ch = false;
                        let mut preset = c.preset;
                        egui::ComboBox::from_id_salt(ui.scope_id().with("camera_preset"))
                            .width(COMBO_W)
                            .selected_text(preset.label())
                            .show_choices(ui, |ui| {
                                for v in CameraPreset::ALL {
                                    ch |= crate::ui::widgets::choice_value(ui, &mut preset, v, v.label()).changed();
                                }
                            });
                        if ch {
                            // the view as the user saved it (Controls window)
                            s.camera.apply_view(preset, &s.camera_views);
                        }
                        ch
                    },
                );
                cx.wide().row(
                    tr!("ui-options-camera-camera-position"),
                    tr!("ui-options-camera-offset-from-the-avatar-in-meters-x-forward-y"),
                    &field!(camera.camera_offset),
                    |ui, s| {
                        let ch = offset(ui, &mut s.camera.camera_offset);
                        custom(ch, &mut s.camera)
                    },
                );
                cx.wide().row(
                    tr!("ui-options-camera-focus-point"),
                    tr!("ui-options-camera-focus-point-relative-to-the-avatar-shift-wheel-moves"),
                    &field!(camera.focus_offset),
                    |ui, s| {
                        let ch = offset(ui, &mut s.camera.focus_offset);
                        custom(ch, &mut s.camera)
                    },
                );
                let p = cx.p;
                cx.link_as("camera.preset_angles").asks(tr!("command-search-asks-camera")).press(
                    tr!("ui-options-camera-preset-angles"),
                    tr!("ui-options-camera-restores-the-preset-s-camera-position-and-focus-point"),
                    |ui, _, _| {
                        crate::ui::widgets::action_button(
                            ui,
                            &p,
                            "restore",
                            tr!("ui-options-camera-reset-angles"),
                            crate::ui::widgets::ActionKind::Flat,
                            egui::vec2(0.0, 26.0),
                        )
                        .clicked()
                    },
                    |s, _, _| {
                        crate::ui::camera_position::reset_angles(s);
                        true
                    },
                );
            });
            cx.group(tr!("common-camera-movement"), |cx| {
                let p = cx.p;
                let edited = cx.row(
                    tr!("ui-options-camera-viewing-angle"),
                    tr!("ui-options-camera-vertical-field-of-view-60-by-default-as-with"),
                    &field!(camera.fov),
                    |ui, s| {
                        let c = &mut s.camera;
                        let mut deg = c.fov.to_degrees();
                        // Keyboard zoom can go beyond the preference slider's
                        // narrower range; merely displaying it must not clamp it.
                        ui.spacing_mut().slider_width = super::super::SLIDER_W;
                        let ch = ui
                            .add(
                                egui::Slider::new(&mut deg, FOV_RANGE.start().to_degrees()..=FOV_RANGE.end().to_degrees())
                                    .suffix("°")
                                    .custom_parser(aurora_i18n::parse_number)
                                    .trailing_fill(true)
                                    .clamping(egui::SliderClamping::Edits),
                            )
                            .changed();
                        if ch {
                            c.fov = deg.to_radians();
                        }
                        let default = tr!("ui-options-camera-default-value");
                        if crate::ui::widgets::icon_button(ui, &p, "restore", default, true) {
                            c.fov = DEFAULT_FOV;
                            return true;
                        }
                        ch
                    },
                );
                cx.r.viewing_angle_edited |= edited;
                cx.slider(
                    tr!("common-distance"),
                    tr!("ui-options-camera-camera-distance-behind-avatar-1-by-default"),
                    &field!(camera.offset_scale),
                    0.5..=3.0,
                    "×",
                );
                cx.slider(
                    tr!("ui-options-camera-transition-duration"),
                    tr!("ui-options-camera-transition-time-between-views-mouselook-return-behind-avatar-targeted"),
                    &field!(camera.zoom_time),
                    0.0..=4.0,
                    " s",
                );
                cx.slider(
                    tr!("ui-options-camera-smoothing"),
                    tr!("ui-options-camera-the-camera-follows-your-avatar-with-a-slight-lag"),
                    &field!(camera.smoothing),
                    SMOOTHING_RANGE,
                    "",
                );
                cx.slider(
                    tr!("ui-options-camera-flying-camera-lag"),
                    tr!("ui-options-camera-while-airborne-the-camera-lags-according-to-speed-2"),
                    &field!(camera.dynamic_strength),
                    0.0..=30.0,
                    "",
                );
            });
            cx.group(tr!("ui-options-camera-vr"), |cx| {
                cx.toggle(
                    tr!("ui-options-camera-vr-at-start"),
                    tr!("ui-options-camera-vr-at-start-help"),
                    &field!(camera.vr_at_start),
                );
            });
        }
        1 => {
            cx.group(tr!("common-behavior"), |cx| {
                cx.toggle(
                    tr!("ui-options-camera-return-when-moving"),
                    tr!("ui-options-camera-moving-your-avatar-returns-the-camera-behind-it-after"),
                    &field!(camera.reset_on_movement),
                );
                // FSResetCameraOnTP: only a teleport inside the region reads it
                cx.toggle(
                    tr!("ui-options-camera-return-after-a-teleport-in-the-region"),
                    tr!("ui-options-camera-after-a-teleport-in-the-region-the-camera-returns"),
                    &field!(camera.reset_on_teleport),
                );
                cx.toggle(
                    tr!("ui-options-camera-esc-turns-avatar"),
                    tr!("ui-options-camera-esc-keeps-the-camera-direction-and-turns-the-avatar"),
                    &field!(camera.reset_view_turns_avatar),
                );
                cx.toggle(
                    tr!("ui-options-camera-click-my-avatar-keep-camera"),
                    tr!("ui-options-camera-clicking-your-avatar-does-not-return-the-camera-behind"),
                    &field!(camera.click_avatar_keeps_camera),
                );
                cx.toggle(
                    tr!("ui-options-camera-frame-while-posing"),
                    tr!("ui-options-camera-frame-while-posing-tip"),
                    &field!(camera.frame_while_posing),
                );
                cx.toggle(
                    tr!("ui-options-camera-still-while-posing"),
                    tr!("ui-options-camera-still-while-posing-tip"),
                    &field!(camera.still_while_posing),
                );
                cx.toggle(
                    tr!("ui-options-camera-follow-the-targeted-object"),
                    tr!("ui-options-camera-the-camera-follows-the-object-it-is-focused-on"),
                    &field!(camera.track_focus_object),
                );
                cx.toggle(
                    tr!("ui-options-camera-follow-hover-height"),
                    tr!("ui-options-camera-avatar-hover-height-also-moves-the-camera"),
                    &field!(camera.hover_affects_camera),
                );
                cx.combo(
                    tr!("ui-options-camera-follow-joint"),
                    tr!("ui-options-camera-follow-joint-tip"),
                    &field!(camera.third_person_follow_joint),
                    &crate::camera::CameraFollowJoint::choices(),
                );
                // The intensity sits behind the body part's cog, greyed while
                // following is Disabled, like the other fine-tuning rows.
                let off = cx.s.camera.third_person_follow_joint.is_none();
                cx.subs(off, |cx| {
                    cx.slider(
                        tr!("ui-options-camera-follow-intensity"),
                        tr!("ui-options-camera-follow-intensity-tip"),
                        &field!(camera.third_person_follow_intensity),
                        0..=500,
                        "%",
                    );
                });
                cx.toggle(
                    tr!("ui-options-camera-no-mouse-wheel-zoom"),
                    tr!("ui-options-camera-the-mouse-wheel-does-not-move-the-camera-closer"),
                    &field!(camera.disable_wheel_zoom),
                );
            });
            cx.group(tr!("common-limits"), |cx| {
                cx.toggle(
                    tr!("ui-options-camera-unrestricted-camera"),
                    tr!("ui-options-camera-the-camera-can-go-below-ground-and-closer-to"),
                    &field!(camera.disable_constraints),
                );
                cx.toggle(
                    tr!("ui-options-camera-walk-through-objects"),
                    tr!("ui-options-camera-ignore-the-simulator-pushing-the-camera-in-front-of"),
                    &field!(camera.ignore_sim_constraints),
                );
            });
        }
        _ => {
            mouselook(cx);
            crosshair(cx);
        }
    }
    // the rest of the camera's settings (written by its shortcuts, its
    // windows): the page's reset puts them back too, as "Reset camera" did
    cx.track(&Custom {
        // Reset ownership excludes the independently tracked camera.vr group.
        path: "camera.desktop",
        modified: |s, d| {
            let mut camera = s.camera.clone();
            camera.vr = d.camera.vr.clone();
            camera != d.camera
        },
        reset: |s, d| {
            let vr = s.camera.vr.clone();
            s.camera = d.camera.clone();
            s.camera.vr = vr;
        },
    });
}

/// Preferences › Camera › Mouselook: the Legacy Viewer's mouselook rows.
fn mouselook(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("common-mouselook"), |cx| {
        cx.toggle(
            tr!("ui-options-camera-enable-first-person-view"),
            tr!("ui-options-camera-press-m-or-zoom-into-your-avatar-s-head"),
            &field!(camera.enable_mouselook),
        );
        cx.toggle(
            tr!("ui-options-camera-show-avatar-mouselook"),
            tr!("ui-options-camera-show-avatar-mouselook-tip"),
            &field!(camera.show_avatar_in_mouselook),
        );
        cx.toggle(
            tr!("ui-options-camera-follow-eyes"),
            tr!("ui-options-camera-follow-eyes-tip"),
            &field!(camera.mouselook_follow_eyes),
        );
        // OTSEnabled and its offsets (Megapahit viewer,
        // panel_preferences_move.xml "Over-The-Shoulder")
        cx.toggle(
            tr!("ui-options-camera-over-the-shoulder"),
            tr!("ui-options-camera-over-the-shoulder-tip"),
            &field!(camera.over_the_shoulder),
        );
        let off = !cx.s.camera.over_the_shoulder;
        cx.subs(off, |cx| {
            use crate::camera::{OTS_DISTANCE_RANGE, OTS_FOCUS_RANGE, OTS_HEIGHT_RANGE, OTS_SIDE_RANGE};
            cx.slider(
                tr!("ui-options-camera-ots-distance"),
                tr!("ui-options-camera-ots-distance-tip"),
                &field!(camera.ots_distance),
                OTS_DISTANCE_RANGE,
                " m",
            );
            cx.slider(
                tr!("ui-options-camera-ots-side"),
                tr!("ui-options-camera-ots-side-tip"),
                &field!(camera.ots_side),
                OTS_SIDE_RANGE,
                " m",
            );
            cx.slider(
                tr!("ui-options-camera-ots-height"),
                tr!("ui-options-camera-ots-height-tip"),
                &field!(camera.ots_height),
                OTS_HEIGHT_RANGE,
                " m",
            );
            cx.slider(
                tr!("ui-options-camera-ots-focus"),
                tr!("ui-options-camera-ots-focus-tip"),
                &field!(camera.ots_focus_distance),
                OTS_FOCUS_RANGE,
                " m",
            );
        });
        cx.toggle(
            tr!("ui-options-camera-alt-right-click-menu"),
            tr!("ui-options-camera-alt-right-click-menu-tip"),
            &field!(camera.mouselook_alt_right_menu),
        );
        cx.toggle(
            tr!("ui-options-camera-exit-with-mouse-wheel"),
            tr!("ui-options-camera-scroll-toward-yourself-to-leave-mouselook"),
            &field!(camera.wheel_exits_mouselook),
        );
        cx.toggle(
            tr!("ui-options-camera-show-how-to-leave"),
            tr!("ui-options-camera-show-how-to-leave-tip"),
            &field!(camera.show_mouselook_instructions),
        );
        cx.toggle(
            tr!("ui-options-camera-show-interface"),
            tr!("ui-options-camera-show-interface-tip"),
            &field!(camera.show_interface_in_mouselook),
        );
        cx.toggle(
            tr!("ui-options-camera-free-pointer"),
            tr!("ui-options-camera-free-pointer-tip"),
            &field!(camera.mouselook_free_cursor),
        );
        // FSMouselookCombatFeatures, ExodusMouselookIFF and
        // ExodusMouselookIFFRange (panel_preferences_move.xml)
        cx.toggle(
            tr!("ui-options-camera-combat"),
            tr!("ui-options-camera-combat-tip"),
            &field!(camera.mouselook_combat),
        );
        let off = !cx.s.camera.mouselook_combat;
        cx.subs(off, |cx| {
            cx.toggle(
                tr!("ui-options-camera-combat-markers"),
                tr!("ui-options-camera-combat-markers-tip"),
                &field!(camera.mouselook_iff),
            );
            let off = !cx.s.camera.mouselook_iff;
            cx.subs(off, |cx| {
                cx.slider(
                    tr!("ui-options-camera-combat-range"),
                    "",
                    &field!(camera.mouselook_iff_range),
                    0.0..=500.0,
                    " m",
                );
            });
        });
    });
}

/// The crosshair in mouselook (#1166): ShowCrosshairs, and a game's
/// choices of shape, size and colour (`ui::crosshair`).
fn crosshair(cx: &mut Cx) {
    use crate::ui::crosshair::{self, Shape};
    use aurora_i18n::tr;
    let p = cx.p;
    cx.group(tr!("ui-options-crosshair"), |cx| {
        cx.unfolded().toggle(
            tr!("ui-options-crosshair-show"),
            tr!("ui-options-crosshair-show-tip"),
            &field!(crosshair.show),
        );
        let off = !cx.s.crosshair.show;
        cx.subs(off, |cx| {
            let shape = cx.s.crosshair.shape;
            let lines = matches!(shape, Shape::Cross | Shape::Circle);
            cx.choice(
                tr!("ui-options-crosshair-shape"),
                tr!("ui-options-crosshair-shape-tip"),
                &field!(crosshair.shape),
                &[
                    (Shape::Dot, tr!("ui-options-crosshair-dot"), false),
                    (Shape::Cross, tr!("ui-options-crosshair-cross"), false),
                    (Shape::Circle, tr!("ui-options-crosshair-circle"), false),
                    (Shape::Legacy, tr!("ui-options-crosshair-legacy"), false),
                    (Shape::Image, tr!("common-image"), false),
                ],
            );
            cx.link_as("camera.crosshair_preview")
                .wide()
                .at_once()
                .row(tr!("ui-options-crosshair-preview"), "", &Nothing, |ui, s| {
                    // AURORA_DEMO_CROSSHAIR's shape in the demo's captures too
                    let shown = crosshair::demo(&s.crosshair);
                    crosshair::preview(ui, &p, shown.as_ref().unwrap_or(&s.crosshair));
                    false
                });
            cx.greyed(shape == Shape::Dot);
            cx.slider_whole(
                tr!("ui-options-crosshair-size"),
                tr!("ui-options-crosshair-size-tip"),
                &field!(crosshair.size),
                crosshair::SIZE,
                " px",
            );
            cx.greyed(!(shape == Shape::Dot || lines && cx.s.crosshair.center_dot));
            cx.slider_whole(
                tr!("ui-options-crosshair-dot-size"),
                "",
                &field!(crosshair.dot_size),
                crosshair::DOT_SIZE,
                " px",
            );
            cx.greyed(!lines);
            cx.slider_whole(
                tr!("ui-options-crosshair-thickness"),
                "",
                &field!(crosshair.thickness),
                crosshair::THICKNESS,
                " px",
            );
            cx.greyed(shape != Shape::Cross);
            cx.slider_whole(
                tr!("ui-options-crosshair-gap"),
                tr!("ui-options-crosshair-gap-tip"),
                &field!(crosshair.gap),
                crosshair::GAP,
                " px",
            );
            cx.greyed(!lines);
            cx.toggle(tr!("ui-options-crosshair-center-dot"), "", &field!(crosshair.center_dot));
            cx.greyed(false);
            cx.color(tr!("common-color"), tr!("ui-options-crosshair-color-tip"), &field!(crosshair.color));
            cx.greyed(shape == Shape::Image);
            cx.toggle(
                tr!("ui-options-crosshair-outline"),
                tr!("ui-options-crosshair-outline-tip"),
                &field!(crosshair.outline),
            );
            cx.greyed(shape != Shape::Image);
            cx.wide().row_with(
                tr!("ui-options-crosshair-image"),
                tr!("ui-options-crosshair-image-tip"),
                &field!(crosshair.image),
                |ui, s, st, _| pick_image(ui, &p, &mut s.crosshair.image, &mut st.crosshair_dialog),
            );
            cx.greyed(false);
        });
    });
}

/// The picture of the crosshair: its file's name, and a button that opens
/// the file dialog on its own thread (the frames go on meanwhile).
fn pick_image(
    ui: &mut egui::Ui,
    p: &crate::theme::Palette,
    image: &mut Option<std::path::PathBuf>,
    dialog: &mut Option<std::sync::mpsc::Receiver<std::path::PathBuf>>,
) -> bool {
    use crate::ui::widgets::{self, ActionKind};
    use aurora_i18n::tr;
    use std::sync::mpsc;
    let mut changed = false;
    if let Some(rx) = dialog {
        match rx.try_recv() {
            Ok(path) => {
                *image = Some(path);
                *dialog = None;
                changed = true;
            }
            Err(mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after_secs(0.2),
            Err(mpsc::TryRecvError::Disconnected) => *dialog = None,
        }
    }
    ui.horizontal(|ui| {
        if widgets::action_button_if(
            ui,
            p,
            "photo-filled",
            tr!("ui-inventory-thumbnail-choose-image"),
            ActionKind::Flat,
            egui::Vec2::new(0.0, 26.0),
            dialog.is_none(),
        )
        .clicked()
        {
            let (tx, rx) = mpsc::channel();
            let title = tr!("ui-options-crosshair-image");
            let spawned = std::thread::Builder::new().name("aurora-crosshair-dialog".into()).spawn(move || {
                let picked = rfd::FileDialog::new()
                    .set_title(title)
                    .add_filter(title, &["png", "jpg", "jpeg", "tga", "bmp", "gif", "webp"])
                    .pick_file();
                if let Some(path) = picked {
                    let _ = tx.send(path);
                }
            });
            match spawned {
                Ok(_) => *dialog = Some(rx),
                Err(e) => log::warn!("crosshair picture: cannot open the file dialog: {e}"),
            }
        }
        if let Some(name) = image.as_deref().and_then(|path| path.file_name()) {
            ui.label(egui::RichText::new(name.to_string_lossy()).color(p.muted));
        }
    });
    changed
}
