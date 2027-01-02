// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltoolpipette.cpp, newview/lltoolpipette.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLToolPipette-style transient input for the construction color dialog.

use super::App;
use crate::ui::widgets::color::pipette as shared;

impl App {
    /// An eyedropper is armed: the one of the palette dialog (construction,
    /// script editors) or the one the compact pickers share.
    pub(super) fn color_pipette(&self) -> bool {
        self.build.ui.color_picker.pipette
            || self.script_editors.color_pipette()
            || self.wearable_ui.color_picker.pipette
            || shared::armed(&self.egui_ctx)
    }

    /// The mouse button that sampled is released: the eyedropper is put down.
    pub(super) fn release_color_pipette(&mut self) {
        if shared::armed(&self.egui_ctx) {
            shared::release(&self.egui_ctx);
        } else {
            // LLToolPipette is a single instance: putting it down disarms
            // every armed palette picker, not only the one that took the
            // sample, so none stays armed for the next press.
            self.build.ui.color_picker.set_pipette(false);
            self.wearable_ui.color_picker.set_pipette(false);
            self.script_editors.disarm_color_pipettes();
        }
    }

    pub(super) fn active_color_picker(&mut self) -> &mut crate::ui::color_picker::ColorPicker {
        // Its own eyedropper, not merely an open window, and the most recently
        // armed one when several are armed at once: an older armed picker must
        // not take a newer one's sample (app/color_picker.rs mirrors
        // LLToolPipette's single instance).
        let wearable = self
            .wearable_ui
            .color_picker
            .pipette
            .then(|| self.wearable_ui.color_picker.pipette_stamp());
        let script = if self.script_editors.color_pipette() {
            self.script_editors.color_picker().map(|picker| picker.pipette_stamp())
        } else {
            None
        };
        let build = self
            .build
            .ui
            .color_picker
            .pipette
            .then(|| self.build.ui.color_picker.pipette_stamp());
        let newest = wearable.unwrap_or(0).max(script.unwrap_or(0)).max(build.unwrap_or(0));
        if newest != 0 && wearable == Some(newest) {
            &mut self.wearable_ui.color_picker
        } else if newest != 0 && script == Some(newest) {
            self.script_editors.color_picker().expect("an armed script editor picker")
        } else {
            &mut self.build.ui.color_picker
        }
    }

    pub(super) fn sample_build_color(&mut self) {
        let cursor = self.cursor_pos;
        let compact = shared::armed(&self.egui_ctx);
        let fresh = if compact {
            shared::needs_sample(&self.egui_ctx, cursor)
        } else {
            self.active_color_picker().needs_sample(cursor)
        };
        if !fresh {
            return;
        }
        let hud = self.huds_shown().then_some(self.scene.lists.hud_view).flatten().and_then(|view| {
            self.scene
                .color_at_ray(&self.world, view.ray(self.cursor_pos.0, self.cursor_pos.1), true, f32::INFINITY)
        });
        let color = hud.or_else(|| {
            self.gfx
                .as_ref()
                .and_then(|gfx| gfx.renderer.cursor_ray(self.cursor_pos.0, self.cursor_pos.1))
                .and_then(|ray| self.scene.color_at_ray(&self.world, ray, false, self.settings.draw_distance))
        });
        if compact {
            shared::sample(&self.egui_ctx, color.map(|(_, rgb)| rgb));
        } else {
            self.active_color_picker().sample(color);
        }
    }
}
