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
    /// Edit just took an Escape (`keeps_full_frame`).
    escaped: bool,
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

    /// The panel look's full-frame view reads Escape itself, on the frame
    /// after: not the press that Edit took, nor while Edit is on (typed in
    /// one of its fields). Asked once a frame.
    pub fn keeps_full_frame(&mut self, editing: bool) -> bool {
        std::mem::take(&mut self.escaped) || editing
    }

    /// `@edit` came, or the session ended: the tools put away do not come
    /// back.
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

/// Who an Escape of the photo mode is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum EditEscape {
    /// Edit is off.
    No,
    /// The Build tools' own.
    Tools,
    Deselect,
    Leave,
}

/// `asks`: something of the Build tools' takes it first (`build::ui::asks`).
pub(super) fn edit_escape(editing: bool, asks: bool, selected: bool) -> EditEscape {
    if !editing {
        EditEscape::No
    } else if asks {
        EditEscape::Tools
    } else if selected {
        EditEscape::Deselect
    } else {
        EditEscape::Leave
    }
}

/// The Build tools draw in the world: not behind the photo view, nor in the
/// frame a photo is taken from.
pub(super) fn marks_shown(full_frame: bool, editing: bool, capturing: bool) -> bool {
    !full_frame || editing && !capturing
}

/// `FrameInput::edit_tracking`: None, the camera follows the object it is
/// focused on as usual. `edits_focus`: that object is the one being edited,
/// which "Follow edited object" decides about; in the photo mode, moving it
/// never moves the framing.
pub(super) fn edit_tracking(moves: bool, edits_focus: bool, photo: bool, follow: bool) -> Option<bool> {
    if !moves {
        Some(false)
    } else {
        edits_focus.then_some(follow && !photo)
    }
}

/// The Build tools turn the lens off (`dof::Settings::in_edit`): never the
/// photo's, whose blur is what is framed.
pub(super) fn tools_turn_lens_off(open: bool, in_edit: bool, photo: bool) -> bool {
    open && !in_edit && !photo
}

/// The request opens a window the photo mode does not draw: it waits behind.
pub(super) fn request_waits_behind(r: &crate::build::ui::Request) -> bool {
    use crate::build::ui::Request;
    matches!(
        r,
        Request::AboutLand | Request::BuyLand | Request::Profile(_) | Request::GroupProfile(_) | Request::Script { .. }
    )
}

impl App {
    /// In the photo mode with the Build tools open.
    pub(super) fn photo_editing(&self) -> bool {
        self.build.open && self.snapshots.edit.inside && self.photo_full_frame()
    }

    pub(super) fn photo_edit_button(&self) -> DockTool {
        button(self.outfit_photo_mode(), self.photo_editing(), self.world.rlva_can_build())
    }

    /// The Build tools read their shortcuts over the photo mode (Ctrl+B turns
    /// Edit on): not in the outfit's square one.
    pub(super) fn photo_edit_hears(&self) -> bool {
        self.photo_full_frame() && !self.outfit_photo_mode() && !self.interface.ui_off && !self.director_playing()
    }

    /// Escape answers a question, a picker or a menu shown over the picture
    /// while Edit is on, before anything of the photo mode's own: they read
    /// it from egui, this same frame. (Not with the interface off: none is
    /// drawn.)
    pub(super) fn photo_edit_asks(&self) -> bool {
        self.photo_editing()
            && !self.interface.ui_off
            && (crate::build::ui::asks(&self.egui_ctx, &self.build)
                || self.contents_copies.confirm.is_some()
                || !self.task_transfer.is_empty()
                || egui::Popup::is_any_open(&self.egui_ctx)
                || self.egui_ctx.memory(|m| m.top_modal_layer()).is_some())
    }

    /// Escape, before the inventory and the photo mode: true when taken. A
    /// selection left with Edit off is cleared too.
    pub(super) fn photo_edit_escape(&mut self) -> bool {
        let selected = !self.build.selection.is_empty();
        match edit_escape(self.photo_editing(), self.photo_edit_asks(), selected) {
            EditEscape::No if !selected => return false,
            // they read it from egui this same frame
            EditEscape::Tools => return true,
            EditEscape::No | EditEscape::Deselect => self.build.deselect_all(&self.world),
            EditEscape::Leave => self.build.close(&mut self.world, &mut self.settings.build),
        }
        self.flush_build();
        // (the viewfinder reads no Escape of its own)
        self.snapshots.edit.escaped = !self.viewfinder_on();
        true
    }

    /// A window opened from Build waits behind the photo mode: said on the
    /// viewfinder's line, or nothing would show for the click.
    pub(super) fn photo_window_waits(&mut self) {
        if self.photo_full_frame() {
            self.photo_inventory_line(aurora_i18n::tr!("photo-vf-window-waits").to_owned());
        }
    }

    /// Each frame: the tools put away as the photo mode begins, brought back
    /// as it ends. A drag under way ends there: its button is let go in the
    /// other view. A replacement that waits for the simulator goes on.
    pub(super) fn photo_edit_follow(&mut self) {
        let (full_frame, outfit) = (self.photo_full_frame(), self.outfit_photo_mode());
        match self.snapshots.edit.follow(full_frame, outfit, self.build.open) {
            Tools::Leave => return,
            Tools::PutAway => {
                self.snapshots.edit.windows = Some(Windows::of(&self.build, &self.settings.build));
                self.build.put_away(&mut self.world);
            }
            Tools::BringBack => {
                self.build.let_go(&self.world);
                if let Some(windows) = self.snapshots.edit.windows.take() {
                    windows.give_back(&mut self.build, &mut self.settings.build);
                }
            }
            Tools::Close => self.build.close(&mut self.world, &mut self.settings.build),
        }
        self.flush_build();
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

    /// What the ordinary frame asks for the Contents section: a copy to the
    /// inventory, an item dropped in an object. A notecard opened there waits
    /// behind.
    fn build_questions_over_photo(&mut self, ctx: &egui::Context, p: &Palette) {
        if let Some(confirm) = ui::object_actions::confirm_copy(ctx, p, &mut self.contents_copies.confirm) {
            self.contents_copy_confirmed(confirm);
        }
        for action in ui::inventory::task_drop::confirm(ctx, p, &mut self.task_transfer) {
            self.apply_inventory_action(action);
        }
        if let Some((object, item)) = self.build.ui.open_notecard.take() {
            self.open_task_notecard(object, item);
            if self.world.rlva.has("viewnote") {
                self.photo_inventory_line(rlva::view_blocked_notice(7));
            } else {
                self.photo_window_waits();
            }
        }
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

    /// The guide lines through what is edited, hidden by what is in front of
    /// them: painted for the world, before anything else of the photo mode
    /// (`ui::hud::world_painter`).
    pub(super) fn build_guides_under_photo(&self, ctx: &egui::Context, p: &Palette) {
        if !self.photo_editing() {
            return;
        }
        let mods = crate::build::Mods {
            shift: self.shift,
            ctrl: self.ctrl,
            alt: self.alt,
        };
        self.build.draw_world_guides(ctx, p, &self.world, &self.settings.build, mods);
        aurora_render::end_world_labels(ctx);
    }

    /// The photo mode's frame: the Build windows and their marks over the
    /// picture while Edit is on; their shortcuts always, which turn it on.
    pub(super) fn build_over_photo(&mut self, ctx: &egui::Context, p: &Palette) {
        let mut contents_actions = Vec::new();
        if !self.photo_editing() && !self.snapshots.edit.drawn {
            if self.snapshots.edit.inside && self.photo_edit_hears() {
                self.build_shortcuts(ctx, &mut contents_actions);
            }
            return;
        }
        // (once more after they close: they put away what they had open)
        self.snapshots.edit.drawn = self.photo_editing();
        // (the viewfinder's first line says that a click focuses)
        self.snapshots.vf.hinted = true;
        self.photo_windows_room(ctx);
        ui::widgets::set_photo_windows(ctx, PhotoWindows::Raised);
        self.build_windows(ctx, p, &mut contents_actions);
        self.build_questions_over_photo(ctx, p);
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

    /// The session ends in the photo mode: the next one, another account's
    /// perhaps, does not find Build open.
    #[test]
    fn a_logout_in_photo_mode_does_not_open_build_at_the_next_login() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut build = BuildTool::default();
        build.open_build(Tool::Edit);
        let mut e = PhotoEdit::default();
        assert_eq!(e.follow(true, false, build.open), Tools::PutAway);
        e.windows = Some(Windows::of(&build, &BuildSettings::default()));
        build.put_away(&mut world);
        // `App::close_account_windows`
        build.session_ended();
        e.forget();
        assert_eq!(e.follow(false, false, build.open), Tools::Leave);
        assert!(e.windows.is_none());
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

    #[test]
    fn escape_answers_the_tools_then_clears_then_leaves_edit() {
        assert_eq!(edit_escape(true, true, true), EditEscape::Tools);
        assert_eq!(edit_escape(true, true, false), EditEscape::Tools);
        assert_eq!(edit_escape(true, false, true), EditEscape::Deselect);
        assert_eq!(edit_escape(true, false, false), EditEscape::Leave);
        assert_eq!(edit_escape(false, true, true), EditEscape::No);
    }

    #[test]
    fn the_marks_show_while_editing_but_never_in_the_photo() {
        assert!(marks_shown(true, true, false));
        assert!(!marks_shown(true, true, true));
        assert!(!marks_shown(true, false, false));
        assert!(marks_shown(false, true, true), "the other looks do not change");
    }

    #[test]
    fn the_photo_keeps_its_lens_while_editing() {
        assert!(tools_turn_lens_off(true, false, false));
        assert!(!tools_turn_lens_off(true, false, true));
        assert!(!tools_turn_lens_off(true, true, false));
        assert!(!tools_turn_lens_off(false, false, false));
    }

    #[test]
    fn only_build_requests_that_open_another_window_wait() {
        use crate::build::ui::Request;
        let id = uuid::Uuid::from_u128(1);
        for r in [
            Request::AboutLand,
            Request::BuyLand,
            Request::Profile(id),
            Request::GroupProfile(id),
            Request::Script { object: id, item: id },
        ] {
            assert!(request_waits_behind(&r));
        }
        let here = [
            Request::ZoomFraction(0.5),
            Request::PasteVector(0),
            Request::LoadLayoutNotecard(id),
            Request::CopyContents {
                object: id,
                items: Vec::new(),
            },
        ];
        for r in here {
            assert!(!request_waits_behind(&r));
        }
    }

    /// A dancer or a vehicle the camera is on stays in the frame; only our own
    /// edits leave the framing alone.
    #[test]
    fn the_camera_follows_its_subject_in_photo_mode_but_not_what_we_move() {
        assert_eq!(edit_tracking(true, false, true, true), None, "a subject that moves");
        assert_eq!(edit_tracking(true, true, true, true), Some(false), "the object being moved");
        assert_eq!(
            edit_tracking(true, true, false, true),
            Some(true),
            "outside the photo mode, the option"
        );
        assert_eq!(edit_tracking(true, true, false, false), Some(false));
        assert_eq!(edit_tracking(false, false, false, true), Some(false), "kept still while posing");
    }

    #[test]
    fn the_escape_that_edit_takes_keeps_the_full_frame_view() {
        let mut e = PhotoEdit::default();
        assert!(e.keeps_full_frame(true), "on: Escape is its");
        e.escaped = true;
        assert!(e.keeps_full_frame(false), "the press that turned it off");
        assert!(!e.keeps_full_frame(false), "the next one leaves the view");
    }

    /// Photo mode entered with a drag under way and Build's pickers and
    /// questions open: nothing of them stays, to take Escape unseen.
    #[test]
    fn put_away_mid_drag_with_questions_leaves_nothing_behind() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let settings = BuildSettings::default();
        let mut build = BuildTool::default();
        build.open_build(Tool::Create);
        build.open_build(Tool::Edit);
        let (chair, _) = world
            .objects
            .iter()
            .find(|(_, o)| !o.is_avatar() && o.parent_id == 0)
            .expect("a prop");
        build.click_select(&mut world, &settings, Some(chair), false);
        assert!(!build.selection.is_empty());
        build.rect = Some(((0.0, 0.0), (9.0, 9.0), true));
        build.shape_capture = true;
        build.place.active = true;
        build.ui.color_picker.open([1.0; 3], false);
        build.ui.picker.open = true;
        build.ui.link_error = Some("no".into());
        build.ui.layout.organizing = true;
        build.out.clear();
        build.put_away(&mut world);
        assert!(!build.open && build.selection.is_empty() && build.rect.is_none() && !build.manip.dragging());
        assert!(!crate::build::ui::asks(&egui::Context::default(), &build));
        assert!(!build.shape_capture && !build.ui.picker.open);
        assert!(!build.out.is_empty(), "the simulator hears that nothing is selected");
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
        build.put_away(&mut world);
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
