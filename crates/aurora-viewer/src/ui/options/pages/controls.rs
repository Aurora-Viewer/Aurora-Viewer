// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/lltoolpie.cpp,
//   newview/lltoolpie.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Liny Odell (Phoenix, quickjump) and Kadah Coba
//     (click-to-sit blocking)
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Ansariel Hiller (turn to selected object, fly after
//     teleport, crouch toggle after Chalice Yao), Liny Odell (Phoenix, ignore
//     finish animations, teleport cancel button) and Beq Janus (FIRE-20977,
//     Friends Only kept after teleport)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Preferences › Mouse and keyboard: the Legacy Viewer's "Move & View ›
//! Movement" (panel_preferences_move.xml) and what the keys move.

use super::super::Page;
use super::super::cx::{Custom, Cx, Nothing, field};
use super::super::toggle;
use crate::settings::Settings;

pub fn page(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-mouse"), |cx| {
        cx.slider(
            tr!("ui-options-sensitivity"),
            tr!("ui-options-sensitivity-help"),
            &field!(mouse_sensitivity),
            0.1..=5.0,
            "×",
        );
        cx.toggle(tr!("ui-options-invert-vertical-axis"), "", &field!(invert_mouse));
        cx.toggle(
            tr!("ui-options-world-mouse-walk"),
            tr!("ui-options-world-mouse-walk-help"),
            &field!(world_mouse_walk),
        );
        cx.toggle(
            tr!("ui-options-mmo-mouse-buttons"),
            tr!("ui-options-mmo-mouse-buttons-help"),
            &field!(mmo_mouse_buttons),
        );
        middle_mouse_camera_row(cx);
        // "Double-click on land" (double_click_action_combo)
        let choices: Vec<(crate::autopilot::DoubleClick, &str)> =
            crate::autopilot::DoubleClick::ALL.iter().map(|a| (*a, a.label())).collect();
        cx.combo(
            tr!("ui-options-double-click-ground"),
            tr!("ui-options-double-click-ground-help"),
            &field!(double_click),
            &choices,
        );
        cx.toggle(
            tr!("ui-options-double-click-scripted"),
            tr!("ui-options-double-click-scripted-help"),
            &field!(double_click_scripted),
        );
        // Legacy Viewer › Protection (FSBlockClickSit)
        cx.toggle(
            tr!("ui-options-block-click-sit"),
            tr!("ui-options-block-click-sit-help"),
            &field!(block_click_sit),
        );
    });
    // The rigged meshes a plain left click acts on (scene/drawn.rs). Off, the
    // click passes through them, as LLToolPie::handleMouseDown does for all
    // of them (`pick_rigged = false`); animesh are on at the human's request.
    cx.group(tr!("ui-options-rigged-clicks"), |cx| {
        // (a search for "rigged" lists it with the other two)
        let section = tr!("ui-options-rigged-clicks").to_string();
        cx.keywords(&section).toggle(
            tr!("ui-options-rigged-click-animesh"),
            tr!("ui-options-rigged-click-animesh-help"),
            &field!(rigged_click_animesh),
        );
        cx.toggle(
            tr!("ui-options-rigged-click-own"),
            tr!("ui-options-rigged-click-own-help"),
            &field!(rigged_click_own),
        );
        cx.toggle(
            tr!("ui-options-rigged-click-others"),
            tr!("ui-options-rigged-click-others-help"),
            &field!(rigged_click_others),
        );
    });
    cx.group(tr!("ui-options-keyboard"), |cx| {
        cx.toggle(
            tr!("ui-options-arrows-strafe"),
            tr!("ui-options-left-right-strafe-instead-of-turning-shift-reverses-this"),
            &field!(arrows_strafe),
        );
        cx.toggle(
            tr!("ui-options-arrow-keys-always-move"),
            tr!("ui-options-arrow-keys-always-move-help"),
            &field!(arrow_keys_always_move),
        );
        cx.toggle(
            tr!("ui-options-letter-keys-move"),
            tr!("ui-options-letter-keys-move-help"),
            &field!(letter_keys_move),
        );
        // FSDisableTurningAroundWhenWalkingBackwards
        cx.toggle(
            tr!("ui-options-walk-backwards-without-turning"),
            tr!("ui-options-walk-backwards-without-turning-help"),
            &field!(walk_backwards_without_turning),
        );
        // FSTurnAvatarToSelectedObject
        cx.toggle(
            tr!("ui-options-turn-to-selected"),
            tr!("ui-options-turn-to-selected-help"),
            &field!(turn_to_selected),
        );
        // AutomaticFly (agent_jump / LLAgent::propagate), split into two
        // independent choices at the human's request.
        cx.toggle(
            tr!("ui-options-automatic-fly"),
            tr!("ui-options-automatic-fly-help"),
            &field!(automatic_fly),
        );
        cx.toggle(
            tr!("ui-options-automatic-land"),
            tr!("ui-options-automatic-land-help"),
            &field!(automatic_land),
        );
        // FSCrouchToggle, FSIgnoreFinishAnimation, FSFlyAfterTeleport
        cx.toggle(
            tr!("ui-options-crouch-toggle"),
            tr!("ui-options-crouch-toggle-help"),
            &field!(crouch_toggle),
        );
        cx.toggle(tr!("ui-options-quickjump"), tr!("ui-options-quickjump-help"), &field!(quickjump));
        cx.toggle(
            tr!("ui-options-fly-after-teleport"),
            tr!("ui-options-fly-after-teleport-help"),
            &field!(fly_after_teleport),
        );
        // FSAlwaysShowTPCancel (panel_preferences_move.xml)
        cx.toggle(
            tr!("ui-options-always-show-teleport-cancel"),
            tr!("ui-options-always-show-teleport-cancel-help"),
            &field!(always_show_tp_cancel),
        );
        // FSShowBackSLURL (panel_preferences_move.xml)
        cx.toggle(
            tr!("ui-options-show-back-slurl"),
            tr!("ui-options-show-back-slurl-help"),
            &field!(show_back_slurl),
        );
        friends_only_row(cx);
        friends_only_keep_row(cx);
        cx.link(
            tr!("ui-options-shortcuts"),
            tr!("ui-options-keys-and-mouse-buttons-for-each-action"),
            tr!("ui-options-edit-shortcuts"),
            Page::Shortcuts,
            0,
        );
    });
}

/// "Show Friends Only" itself (FSRenderFriendsOnly), the switch of the
/// toolbar button and the World menu: an Aurora addition, the Legacy Viewer
/// has only the next row in its Preferences. Kept per account, so it waits
/// for a login.
fn friends_only_row(cx: &mut Cx) {
    use aurora_i18n::tr;
    let p = cx.p;
    let state = cx.st.friends_only;
    let mut on = state.unwrap_or(false);
    let hint = if state.is_some() {
        tr!("ui-options-friends-only-show-help")
    } else {
        tr!("ui-options-friends-only-keep-login")
    };
    cx.link_as("controls.friends_only")
        .row_with(tr!("toolbar-command-friends-only"), hint, &Nothing, |ui, _, _, r| {
            if ui.add_enabled_ui(state.is_some(), |ui| toggle(ui, &p, &mut on)).inner {
                r.friends_only = Some(on);
            }
            false
        });
}

/// The middle button moves the camera (Catznip's Settings-MouseCam,
/// app/mouse_cam.rs) instead of push-to-talk. The switch is the Mouse
/// Camera's binding itself: the Shortcuts window shows the same, and can
/// give the camera another button.
fn middle_mouse_camera_row(cx: &mut Cx) {
    use aurora_i18n::tr;
    let p = cx.p;
    let t = Custom {
        path: "keybinds",
        modified: |s: &Settings, d: &Settings| s.keybinds.middle_mouse_camera() != d.keybinds.middle_mouse_camera(),
        reset: |s: &mut Settings, d: &Settings| s.keybinds.set_middle_mouse_camera(d.keybinds.middle_mouse_camera()),
    };
    cx.row_with(
        tr!("ui-options-middle-mouse-camera"),
        tr!("ui-options-middle-mouse-camera-help"),
        &t,
        |ui, s, _, _| {
            let mut on = s.keybinds.middle_mouse_camera();
            let changed = toggle(ui, &p, &mut on);
            if changed {
                s.keybinds.set_middle_mouse_camera(on);
            }
            changed
        },
    );
}

/// "Keep 'Show Friends Only' enabled after teleporting" (FSRenderFriendsOnlyPersistsTP of
/// panel_preferences_move.xml): kept per account, so it waits for a login,
/// as in the Legacy Viewer.
fn friends_only_keep_row(cx: &mut Cx) {
    use aurora_i18n::tr;
    let p = cx.p;
    let state = cx.st.friends_only_keep;
    let mut kept = state.unwrap_or(false);
    let hint = if state.is_some() {
        tr!("ui-options-friends-only-keep-help")
    } else {
        tr!("ui-options-friends-only-keep-login")
    };
    cx.link_as("controls.friends_only_keep")
        .row_with(tr!("ui-options-friends-only-keep"), hint, &Nothing, |ui, _, _, r| {
            if ui.add_enabled_ui(state.is_some(), |ui| toggle(ui, &p, &mut kept)).inner {
                r.friends_only_keep = Some(kept);
            }
            false
        });
}
