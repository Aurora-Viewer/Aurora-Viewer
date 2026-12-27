//! The Build tools over the photo mode: a prop nudged, an earring turned,
//! with the framing in view. Aurora's own, as the viewfinder is: in Firestorm
//! the snapshot window is a window beside the others, and Build stays usable
//! next to it.
//!
//! In the photo mode, Edit is on exactly when `BuildTool::open` is true: what
//! reads it elsewhere stays right. The photo mode opens with a clear view, so
//! it puts the tools away first, and brings them back as they were once it
//! ends (`PhotoEdit`).

use super::*;
use crate::build::{BuildSettings, BuildTool, Tool};
use crate::theme::Palette;
use crate::ui::viewfinder::DockTool;
use crate::ui::widgets::PhotoWindows;

/// The Build tools and the photo mode. Never saved.
#[derive(Default)]
pub(super) struct PhotoEdit {
    /// The photo mode was over the interface last frame.
    inside: bool,
    /// The tools were open when it began.
    put_away: bool,
    /// Their windows then: Edit, turned off, closes them all.
    windows: Option<Windows>,
    /// The Build windows were drawn over the picture last frame.
    drawn: bool,
}

/// What the app does with the Build tools this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tools {
    Leave,
    PutAway,
    BringBack,
    Close,
}

impl PhotoEdit {
    /// Each frame. `open`: `BuildTool::open`. `outfit`: the square photo mode.
    pub fn follow(&mut self, full_frame: bool, outfit: bool, open: bool) -> Tools {
        let began = full_frame && !self.inside;
        let ended = !full_frame && self.inside;
        self.inside = full_frame;
        if began && open {
            self.put_away = true;
            Tools::PutAway
        } else if ended && std::mem::take(&mut self.put_away) {
            Tools::BringBack
        } else if open && (ended || full_frame && outfit) {
            Tools::Close
        } else {
            Tools::Leave
        }
    }

    /// `@edit` came: the tools put away do not come back.
    pub fn forget(&mut self) {
        self.put_away = false;
        self.windows = None;
    }
}

/// Which Build windows were open, and the tool in use.
struct Windows {
    main: bool,
    tools: Vec<Tool>,
    tool: Tool,
    edit_linked: bool,
}

impl Windows {
    fn of(build: &BuildTool, settings: &BuildSettings) -> Self {
        Self {
            main: build.main_open,
            tools: build.tool_windows().to_vec(),
            tool: build.tool,
            edit_linked: settings.edit_linked,
        }
    }

    fn give_back(self, build: &mut BuildTool, settings: &mut BuildSettings) {
        settings.edit_linked = self.edit_linked;
        build.reopen(self.tool, self.main, self.tools);
    }
}

pub(super) fn button(outfit: bool, open: bool, can_build: bool) -> DockTool {
    if outfit {
        DockTool::Absent
    } else if open {
        DockTool::Open
    } else if can_build {
        DockTool::Closed
    } else {
        DockTool::Blocked
    }
}

impl App {
    /// In the photo mode with the Build tools open.
    pub(super) fn photo_editing(&self) -> bool {
        self.build.open && self.snapshots.edit.inside && self.photo_full_frame()
    }

    pub(super) fn photo_edit_button(&self) -> DockTool {
        button(self.outfit_photo_mode(), self.photo_editing(), self.world.rlva_can_build())
    }

    /// Each frame: the tools put away as the photo mode begins, brought back
    /// as it ends. A drag under way ends there: its button is let go in the
    /// other view. A replacement that waits for the simulator goes on.
    pub(super) fn photo_edit_follow(&mut self) {
        let (full_frame, outfit) = (self.photo_full_frame(), self.outfit_photo_mode());
        match self.snapshots.edit.follow(full_frame, outfit, self.build.open) {
            Tools::Leave => return,
            Tools::PutAway => {
                self.photo_edit_let_go();
                self.snapshots.edit.windows = Some(Windows::of(&self.build, &self.settings.build));
                self.build.put_away();
            }
            Tools::BringBack => {
                self.photo_edit_let_go();
                if let Some(windows) = self.snapshots.edit.windows.take() {
                    windows.give_back(&mut self.build, &mut self.settings.build);
                }
            }
            Tools::Close => self.build.close(&mut self.world, &mut self.settings.build),
        }
        self.flush_build();
    }

    /// Nothing selected nor held any more.
    fn photo_edit_let_go(&mut self) {
        self.build.drop_press();
        self.build.grab_up();
        self.build.land.cancel();
        self.build.manip.cancel();
        self.build.deselect_all(&self.world);
        self.build.faces.clear();
    }

    /// The dock's button: Edit on, or the tools closed.
    pub(super) fn photo_edit_toggle(&mut self) {
        match self.photo_edit_button() {
            DockTool::Absent | DockTool::Blocked => return,
            DockTool::Open => self.build.close(&mut self.world, &mut self.settings.build),
            DockTool::Closed => self.build.open_build(Tool::Edit),
        }
        self.flush_build();
    }

    /// `AURORA_DEMO_SNAPSHOT=viewfinder-edit`: Edit pressed, one of the
    /// plaza's objects selected.
    pub(super) fn photo_edit_demo(&mut self) {
        self.photo_edit_toggle();
        let object = self.world.main_region.and_then(|region| {
            let key = crate::world::objects::ObjKey { region, local_id: 118 };
            self.world.objects.index_of(&key)
        });
        self.build.click_select(&mut self.world, &self.settings.build, object, false);
        self.flush_build();
        log::info!("demo photo: Edit on, {} selected", self.build.selection.len());
    }

    /// The photo mode's frame: the Build windows and their marks over the
    /// picture while Edit is on; their shortcuts always, which turn it on.
    pub(super) fn build_over_photo(&mut self, ctx: &egui::Context, p: &Palette) {
        let mut contents_actions = Vec::new();
        if !self.photo_editing() && !self.snapshots.edit.drawn {
            if !self.outfit_photo_mode() && self.snapshots.edit.inside {
                self.build_shortcuts(ctx, &mut contents_actions);
            }
            return;
        }
        // (once more after they close: they put away what they had open)
        self.snapshots.edit.drawn = self.photo_editing();
        self.photo_windows_room(ctx);
        ui::widgets::set_photo_windows(ctx, PhotoWindows::Raised);
        self.build.draw_world_guides(
            ctx,
            p,
            &self.world,
            &self.settings.build,
            crate::build::Mods {
                shift: self.shift,
                ctrl: self.ctrl,
                alt: self.alt,
            },
        );
        self.build_windows(ctx, p, &mut contents_actions);
        ui::widgets::set_photo_windows(ctx, PhotoWindows::Ordinary);
        for action in contents_actions {
            self.apply_contents_action(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_mode_puts_the_tools_away_and_brings_them_back() {
        let mut e = PhotoEdit::default();
        assert_eq!(e.follow(true, false, true), Tools::PutAway);
        assert_eq!(e.follow(true, false, false), Tools::Leave);
        assert_eq!(e.follow(false, false, false), Tools::BringBack);
        assert_eq!(e.follow(false, false, true), Tools::Leave);
    }

    #[test]
    fn tools_opened_in_photo_mode_close_with_it() {
        let mut e = PhotoEdit::default();
        assert_eq!(e.follow(true, false, false), Tools::Leave);
        assert_eq!(e.follow(true, false, true), Tools::Leave, "Edit pressed");
        assert_eq!(e.follow(false, false, true), Tools::Close);
        assert_eq!(e.follow(false, false, false), Tools::Leave);
    }

    #[test]
    fn tools_put_away_then_used_stay_open_after() {
        let mut e = PhotoEdit::default();
        e.follow(true, false, true);
        e.follow(true, false, true); // Edit pressed
        assert_eq!(e.follow(false, false, true), Tools::BringBack);
    }

    #[test]
    fn a_restriction_on_editing_forgets_the_tools_put_away() {
        let mut e = PhotoEdit::default();
        e.follow(true, false, true);
        e.forget();
        assert_eq!(e.follow(false, false, false), Tools::Leave);
    }

    #[test]
    fn the_outfit_photo_never_edits() {
        let mut e = PhotoEdit::default();
        e.follow(true, true, false);
        assert_eq!(e.follow(true, true, true), Tools::Close);
        assert_eq!(button(true, false, true), DockTool::Absent);
    }

    #[test]
    fn the_button_is_greyed_only_when_the_tools_may_not_open() {
        assert_eq!(button(false, false, false), DockTool::Blocked);
        assert_eq!(button(false, true, false), DockTool::Open);
        assert_eq!(button(false, false, true), DockTool::Closed);
    }

    /// Edit, turned off in the photo mode, closes every Build window: those
    /// open before it are all back, with the tool in use.
    #[test]
    fn the_windows_come_back_as_they_were() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (mut build, mut settings) = (BuildTool::default(), BuildSettings::default());
        build.open_build(Tool::Edit);
        build.open_build(Tool::Create);
        settings.edit_linked = true;
        let before = Windows::of(&build, &settings);
        build.put_away();
        assert!(!build.open);
        build.open_build(Tool::Edit);
        assert_eq!(build.tool_windows(), [], "Edit alone over the picture");
        build.close(&mut world, &mut settings);
        before.give_back(&mut build, &mut settings);
        assert!(build.open && build.main_open && settings.edit_linked);
        assert_eq!(build.tool_windows(), [Tool::Create]);
        assert_eq!(build.tool, Tool::Create);
    }
}
