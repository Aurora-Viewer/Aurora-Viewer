//! The Build windows of a frame and what they draw over the world: one
//! function, for the ordinary interface and for the photo mode's viewfinder
//! (app/photo_edit.rs).

use super::*;
use crate::theme::Palette;

impl App {
    /// The build tools' shortcuts, their marks over the world, then their
    /// windows. `contents_actions`: what the shortcuts ask of an object's
    /// contents, applied by the frame with the Contents window's own.
    pub(super) fn build_windows(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        contents_actions: &mut Vec<ui::object_actions::ContentsAction>,
    ) {
        let mods = crate::build::Mods {
            shift: self.shift,
            ctrl: self.ctrl,
            alt: self.alt,
        };
        self.build_shortcuts(ctx, contents_actions);
        self.build.draw_overlay(ctx, p, &self.world, &self.settings.build, mods);
        self.build.draw_probe_volumes(ctx, p, &self.world, &self.settings.build);
        // (read before `env` borrows the media)
        let pipette_press = self.left_down && (self.texture_pipette() || self.color_pipette());
        let mut env = crate::build::ui::Env {
            images: &self.ui_images,
            media: &mut self.media,
            scene: &mut self.scene,
            zoom_fraction: self.camera.zoom_fraction(),
            property_lines: &mut self.settings.world_overlays.property_lines,
            demo: self.demo,
        };
        self.settings.build.show_parcel_owners = self.settings.world_overlays.land_owners;
        // the build windows step aside while the world holds the
        // mouse (build/ui/held.rs, LLViewerWindow::updateLayout);
        // a world press only once it drags, so a click does not
        // flash them
        let ppp = ctx.pixels_per_point().max(0.1);
        let at = (self.cursor_pos.0 / ppp, self.cursor_pos.1 / ppp);
        let press_dragged = self.build.ui.press_drag.update(self.left_down, at);
        self.build.ui.world_hold = crate::build::ui::held::WorldHold {
            press: press_dragged,
            camera: self.mouse_mode != MouseMode::None,
            hud: self.hud_drag.is_some(),
            pipette: pipette_press,
        };
        if crate::build::ui::show(ctx, p, &mut self.build, &mut self.world, &mut self.settings.build, mods, &mut env) {
            self.settings.save();
        }
        self.settings.world_overlays.land_owners = self.settings.build.show_parcel_owners;
    }

    /// The build tools' shortcuts, which open them too (Ctrl+B).
    pub(super) fn build_shortcuts(&mut self, ctx: &egui::Context, contents_actions: &mut Vec<ui::object_actions::ContentsAction>) {
        // Focused web/media pages already received the native
        // keys; their history must not also change world objects.
        if self.media.focus.is_none() && !self.web_has_focus() {
            contents_actions.extend(ui::object_actions::contents_shortcuts(
                ctx,
                &self.interactions,
                &self.world,
                &self.build,
            ));
            self.build.confirm_contents_delete = self.settings.inventory.confirm_delete;
            self.build.ui.over_photo = self.photo_full_frame();
            crate::build::ui::shortcuts(ctx, &mut self.build, &mut self.world, &mut self.settings.build);
        }
    }
}
