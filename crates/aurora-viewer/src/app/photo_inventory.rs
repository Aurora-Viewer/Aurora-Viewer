//! The inventory over the photo mode (issue #2349): changed clothes, a prop
//! added, without losing the shot. Aurora's own, as the viewfinder is: in
//! Firestorm the snapshot window is a window beside the others, and the
//! inventory stays usable next to it.
//!
//! The photo mode opens with a clear view whatever was open. The inventory
//! shown over it has a flag of its own (`PhotoInventory`), never saved:
//! `Panels::inventory` keeps what it was, and comes back as it was once the
//! photo mode ends. A window the user keeps outside the viewer covers nothing
//! of the picture: it stays live.

use super::*;
use crate::ui::inventory::InvAction;
use crate::ui::viewfinder::InventoryButton;
use crate::ui::widgets::PhotoWindows;
use uuid::Uuid;

/// The inventory's main window.
const WINDOW: &str = "inventory";

/// The inventory asked for over the picture.
#[derive(Default)]
pub(super) struct PhotoInventory {
    pub over: bool,
    /// The main window was live outside the viewer's last frame.
    main_outside: bool,
    /// Escape just closed it (`keeps_full_frame`).
    escaped: bool,
}

/// What decides whether the photo mode shows it.
#[derive(Clone, Copy)]
pub(super) struct Facts {
    /// Asked for over the picture (`PhotoInventory`).
    pub over: bool,
    /// The main window was open before the photo mode (`Panels::inventory`).
    pub panel: bool,
    /// The main window is outside the viewer's.
    pub outside: bool,
    /// Another inventory window is outside the viewer's.
    pub extra_outside: bool,
    /// RLVa's @showinv.
    pub blocked: bool,
    /// The outfit's square photo mode: other clothes would make its picture
    /// wrong.
    pub outfit: bool,
}

/// What the photo mode draws of the inventory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Shown {
    Hidden,
    /// Its windows outside the viewer's, and what they open from now on.
    OutsideOnly,
    /// All of them, over the picture.
    Over,
}

impl Facts {
    /// The main window is live outside: the button and the shortcut are its.
    fn main_outside(self) -> bool {
        self.panel && self.outside
    }

    pub fn shown(self) -> Shown {
        if self.blocked || self.outfit {
            Shown::Hidden
        } else if self.over {
            Shown::Over
        } else if self.main_outside() || self.extra_outside {
            Shown::OutsideOnly
        } else {
            Shown::Hidden
        }
    }

    pub fn button(self) -> InventoryButton {
        if self.outfit {
            InventoryButton::Absent
        } else if self.blocked {
            InventoryButton::Blocked
        } else if self.over || self.main_outside() {
            InventoryButton::Open
        } else {
            InventoryButton::Closed
        }
    }
}

impl PhotoInventory {
    /// Every frame: the photo mode over (closed, another look chosen in
    /// Preferences, a logout…) or @showinv ends it. Sent outside the viewer,
    /// the main window is `Panels::inventory`'s, closed there once and for
    /// all; brought back inside meanwhile, it shows over the picture.
    pub fn follow(&mut self, full_frame: bool, facts: Facts) {
        let outside = full_frame && facts.main_outside();
        let brought_back = self.main_outside && facts.panel && !facts.outside;
        self.over = full_frame && !facts.blocked && !outside && (self.over || brought_back);
        self.main_outside = outside;
    }

    /// Escape closes it before it leaves the photo mode: true when it did.
    pub fn escape(&mut self) -> bool {
        let closed = std::mem::take(&mut self.over);
        self.escaped |= closed;
        closed
    }

    /// The panel look's full-frame view reads Escape itself, on the frame
    /// after: not the press that closed the inventory, nor while it is open
    /// (typed in its search). Asked once a frame.
    pub fn keeps_full_frame(&mut self) -> bool {
        std::mem::take(&mut self.escaped) || self.over
    }

    /// The inventory's own windows may ask for the main one ("Show in Main
    /// Panel"…), as everything does, by raising `panel`, lowered before they
    /// are drawn: it opens over the picture, and `panel` goes back to `kept`.
    pub fn take_main(&mut self, kept: bool, panel: &mut bool) {
        self.over |= *panel;
        *panel = kept;
    }
}

/// What `InvAction::Preview` opens, as `apply_inventory_action_from` decides.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum PreviewKind {
    /// A texture or a material of the library's window.
    Library,
    Gesture,
    WornShape,
    WornPhysics,
    Script,
    /// A notecard, a sound, an animation…: a window of the inventory's own.
    Document,
}

/// The action opens a window the photo mode does not draw with the
/// inventory's: it waits behind, and nothing would show for the click.
/// `preview`: what a `Preview` opens, None when it opens nothing (a folder,
/// @viewnote…).
pub(super) fn waits_behind(action: &InvAction, preview: Option<PreviewKind>) -> bool {
    match action {
        InvAction::Panel { action, .. } => waits_behind(action, preview),
        InvAction::Preview(..) => preview.is_some_and(|kind| !matches!(kind, PreviewKind::Document | PreviewKind::Library)),
        InvAction::Profile(_)
        | InvAction::AboutLandmark(..)
        | InvAction::ShowLandmarkOnMap(_)
        | InvAction::EditEnvironment(_)
        | InvAction::Marketplace(..)
        | InvAction::Gesture(ui::gestures::Action::Open(_)) => true,
        _ => false,
    }
}

/// The viewfinder reads a key of the keyboard (Enter is its shutter): not one
/// typed in a field, nor in an inventory window outside the viewer's
/// (`from_inventory`). Another window outside, the poser's say, hands on what
/// it does not read: pose there, then shoot.
pub(super) fn viewfinder_hears(from_inventory: bool, typing: bool) -> bool {
    !from_inventory && !typing
}

/// A photo carries the interface: `wanted` in the photo window, with the
/// window's proportions; never an outfit's picture, nor one taken from a view
/// that hides the interface (`full_frame`), where the windows opened over the
/// picture are tools.
pub(super) fn photo_interface(wanted: bool, same_proportions: bool, outfit: bool, full_frame: bool) -> bool {
    wanted && same_proportions && !outfit && !full_frame
}

impl App {
    pub(super) fn photo_inventory_facts(&self) -> Facts {
        let ctx = &self.egui_ctx;
        Facts {
            over: self.snapshots.inventory_over.over,
            panel: self.panels.inventory,
            outside: crate::outside::native(ctx, egui::Id::unique(WINDOW)),
            extra_outside: ui::inventory::window_outside(ctx, &self.inventory_ui)
                || (self.panels.inventory_dual && ui::inventory::window_outside(ctx, &self.dual_inventory_ui)),
            blocked: self.world.rlva.has("showinv"),
            outfit: self.outfit_photo_mode(),
        }
    }

    /// The dock's button and the Inventory shortcut, the photo mode being
    /// open: the main window outside the viewer's is theirs as usual
    /// (brought to the front, closed), else the one over the picture.
    pub(super) fn photo_inventory_toggle(&mut self) {
        let facts = self.photo_inventory_facts();
        if matches!(facts.button(), InventoryButton::Absent | InventoryButton::Blocked) {
            return;
        }
        let open = if facts.main_outside() {
            &mut self.panels.inventory
        } else {
            &mut self.snapshots.inventory_over.over
        };
        ui::widgets::toggle_floater(&self.egui_ctx, WINDOW, open);
    }

    /// What `InvAction::Preview` of `id` opens (`PreviewKind`).
    fn preview_kind(&self, id: Uuid) -> Option<PreviewKind> {
        let inventory = &self.world.inventory;
        let kind = inventory.items.get(&id)?.asset_type;
        if !inventory.can_preview(kind) {
            None
        } else if ui::texture_library::catalogue::resource(inventory, id).is_some() {
            Some(PreviewKind::Library)
        } else if kind == 21 {
            Some(PreviewKind::Gesture)
        } else if Some(id) == crate::shape_editor::worn_shape(&self.world) {
            Some(PreviewKind::WornShape)
        } else if Some(id) == crate::physics_editor::worn_physics(&self.world) {
            Some(PreviewKind::WornPhysics)
        } else if kind == 10 {
            Some(PreviewKind::Script)
        } else {
            Some(PreviewKind::Document)
        }
    }

    /// An action of the inventory's, before it is applied: what the photo
    /// mode would leave unseen is said on the viewfinder's line, a window
    /// waiting behind it, or what goes to the chat and the notifications.
    pub(super) fn photo_inventory_says(&mut self, action: &InvAction) {
        if !self.photo_full_frame() {
            return;
        }
        let asked = match action {
            InvAction::Panel { action, .. } => action.as_ref(),
            action => action,
        };
        let line = match asked {
            InvAction::Notice(text) => Some(text.clone()),
            InvAction::Preview(id, _) => match self.world.inventory.items.get(id).map(|it| it.asset_type) {
                Some(kind) if !self.world.inventory.can_preview(kind) => Some(rlva::view_blocked_notice(kind)),
                _ => waits_behind(asked, self.preview_kind(*id)).then(|| aurora_i18n::tr!("photo-vf-window-waits").to_owned()),
            },
            _ => waits_behind(asked, None).then(|| aurora_i18n::tr!("photo-vf-window-waits").to_owned()),
        };
        if let Some(line) = line {
            self.photo_inventory_line(line);
        }
    }

    /// The Marketplace listings ask before a change of the inventory
    /// (`asked`: they already did before it), in a window of their own.
    pub(super) fn photo_marketplace_asks(&mut self, asked: bool) {
        if !asked && self.listings_ui.asking() && self.photo_full_frame() {
            self.photo_inventory_line(aurora_i18n::tr!("photo-vf-window-waits").to_owned());
        }
    }

    fn photo_inventory_line(&mut self, text: String) {
        let now = self.egui_ctx.input(|i| i.time);
        self.snapshots.vf.say(text, false, now);
    }

    /// The photo mode's frame: the inventory over the picture, or its windows
    /// outside the viewer's. `landmark`: as for `inventory_windows`.
    pub(super) fn inventory_over_photo(&mut self, ctx: &egui::Context, p: &crate::theme::Palette, landmark: &mut Option<Uuid>) {
        let facts = self.photo_inventory_facts();
        let how = match facts.shown() {
            Shown::Hidden => return,
            Shown::OutsideOnly => PhotoWindows::OutsideOnly,
            Shown::Over => PhotoWindows::Raised,
        };
        self.photo_windows_room(ctx);
        // (as the ordinary frame does before its windows)
        self.poll_inventory_animation_stats();
        self.poll_preview_animations();
        let inventory = self.settings.inventory.clone();
        let imports = self.settings.imports.clone();
        ui::widgets::set_photo_windows(ctx, how);
        if facts.main_outside() {
            let mut open = true;
            self.inventory_windows(ctx, p, &mut open, landmark);
            self.panels.inventory = open;
            self.library_previews_over_photo(ctx, p);
        } else {
            // (lowered while its windows are drawn: `take_main`)
            let kept = std::mem::take(&mut self.panels.inventory);
            let over = how == PhotoWindows::Raised;
            let mut open = over || kept;
            self.inventory_windows(ctx, p, &mut open, landmark);
            self.library_previews_over_photo(ctx, p);
            // (one put away can still be closed: "Close All Windows")
            let kept = if over { kept } else { open };
            if over {
                self.snapshots.inventory_over.over = open;
            }
            self.snapshots.inventory_over.take_main(kept, &mut self.panels.inventory);
        }
        ui::widgets::set_photo_windows(ctx, PhotoWindows::Ordinary);
        self.inventory_settings_follow(ctx, &inventory, &imports);
    }

    /// The previews of the textures and materials the inventory opens, and
    /// their exports, are the texture library's: drawn without its own window,
    /// which stays as it is for the ordinary frame.
    fn library_previews_over_photo(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let library = std::mem::take(&mut self.panels.texture_library);
        self.show_texture_library(ctx, p);
        self.panels.texture_library = library;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Facts = Facts {
        over: false,
        panel: false,
        outside: false,
        extra_outside: false,
        blocked: false,
        outfit: false,
    };

    #[test]
    fn photo_mode_opens_with_a_clear_view_and_keeps_windows_outside() {
        assert_eq!(Facts { panel: true, ..NONE }.shown(), Shown::Hidden);
        assert_eq!(Facts { over: true, ..NONE }.shown(), Shown::Over);
        let outside = Facts {
            panel: true,
            outside: true,
            ..NONE
        };
        assert_eq!(outside.shown(), Shown::OutsideOnly);
        assert_eq!(
            Facts {
                extra_outside: true,
                ..NONE
            }
            .shown(),
            Shown::OutsideOnly
        );
        assert_eq!(
            Facts {
                over: true,
                extra_outside: true,
                ..NONE
            }
            .shown(),
            Shown::Over
        );
        // closed, wherever it last was
        assert_eq!(Facts { outside: true, ..NONE }.shown(), Shown::Hidden);
    }

    #[test]
    fn a_blocked_inventory_never_shows_and_the_outfit_photo_has_no_button() {
        let open = Facts {
            over: true,
            panel: true,
            outside: true,
            extra_outside: true,
            ..NONE
        };
        assert_eq!(Facts { blocked: true, ..open }.shown(), Shown::Hidden);
        assert_eq!(Facts { blocked: true, ..open }.button(), InventoryButton::Blocked);
        assert_eq!(
            Facts {
                outfit: true,
                over: true,
                ..NONE
            }
            .shown(),
            Shown::Hidden
        );
        assert_eq!(Facts { outfit: true, ..open }.button(), InventoryButton::Absent);
        // nor on a second screen: clothes worn from there would be in the
        // outfit's picture
        for (panel, outside, extra_outside) in [(true, true, false), (false, false, true)] {
            let elsewhere = Facts {
                outfit: true,
                panel,
                outside,
                extra_outside,
                ..NONE
            };
            assert_eq!(elsewhere.shown(), Shown::Hidden);
        }
    }

    #[test]
    fn the_button_is_lit_while_the_main_window_is_in_use() {
        assert_eq!(NONE.button(), InventoryButton::Closed);
        assert_eq!(Facts { over: true, ..NONE }.button(), InventoryButton::Open);
        let outside = Facts {
            panel: true,
            outside: true,
            ..NONE
        };
        assert_eq!(outside.button(), InventoryButton::Open);
        // open before the photo mode, put away since; another one outside
        assert_eq!(Facts { panel: true, ..NONE }.button(), InventoryButton::Closed);
        assert_eq!(
            Facts {
                extra_outside: true,
                ..NONE
            }
            .button(),
            InventoryButton::Closed
        );
    }

    #[test]
    fn leaving_photo_mode_or_showinv_ends_it() {
        for (full_frame, blocked, stays) in [(true, false, true), (false, false, false), (true, true, false)] {
            let mut state = asked();
            state.follow(
                full_frame,
                Facts {
                    over: true,
                    blocked,
                    ..NONE
                },
            );
            assert_eq!(state.over, stays, "{full_frame} {blocked}");
        }
        let mut closed = PhotoInventory::default();
        closed.follow(true, NONE);
        closed.follow(true, Facts { panel: true, ..NONE });
        assert!(!closed.over, "never opened by itself");
    }

    /// Asked for over the picture.
    fn asked() -> PhotoInventory {
        PhotoInventory {
            over: true,
            ..Default::default()
        }
    }

    /// Open before the photo mode, opened over the picture, then sent to
    /// another screen: one window, closed once.
    #[test]
    fn sent_outside_and_closed_it_does_not_come_back_over_the_picture() {
        let mut state = asked();
        let facts = |state: &PhotoInventory, panel: bool, outside: bool| Facts {
            over: state.over,
            panel,
            outside,
            ..NONE
        };
        state.follow(true, facts(&state, true, true));
        assert_eq!(facts(&state, true, true).shown(), Shown::OutsideOnly, "live over there");
        // its cross, the button or the shortcut lower `Panels::inventory`
        state.follow(true, facts(&state, false, true));
        assert_eq!(facts(&state, false, true).shown(), Shown::Hidden, "closed");
        assert_eq!(facts(&state, false, true).button(), InventoryButton::Closed);
    }

    #[test]
    fn brought_back_inside_it_shows_over_the_picture() {
        let mut state = PhotoInventory::default();
        let outside = Facts {
            panel: true,
            outside: true,
            ..NONE
        };
        let inside = Facts { panel: true, ..NONE };
        state.follow(true, outside);
        assert!(!state.over);
        state.follow(true, inside);
        assert!(state.over, "the user brought it here");
        // not once the photo mode is over, nor the next time it opens
        let mut state = PhotoInventory::default();
        state.follow(true, outside);
        state.follow(false, inside);
        state.follow(true, inside);
        assert!(!state.over);
    }

    #[test]
    fn escape_closes_the_inventory_before_the_photo_mode() {
        let mut state = asked();
        assert!(state.escape(), "the inventory took it");
        assert!(!state.over);
        assert!(!state.escape(), "the next one is the photo mode's");
    }

    #[test]
    fn the_escape_that_closes_the_inventory_keeps_the_full_frame_view() {
        let mut state = asked();
        assert!(state.keeps_full_frame(), "open: Escape is its");
        assert!(state.escape());
        assert!(state.keeps_full_frame(), "the press that closed it");
        assert!(!state.keeps_full_frame(), "the next one leaves the view");
        assert!(!PhotoInventory::default().keeps_full_frame());
    }

    #[test]
    fn the_main_window_asked_from_another_opens_over_the_picture() {
        // `kept`: what it was before the photo mode, which it goes back to
        for kept in [false, true] {
            let (mut state, mut panel) = (PhotoInventory::default(), true);
            state.take_main(kept, &mut panel);
            assert!(state.over, "asked for: over the picture");
            assert_eq!(panel, kept);

            let (mut state, mut panel) = (PhotoInventory::default(), false);
            state.take_main(kept, &mut panel);
            assert!(!state.over, "nothing asked");
            assert_eq!(panel, kept);
        }
    }

    #[test]
    fn only_windows_that_are_not_the_inventorys_wait() {
        use crate::ui::gestures::Action as Gesture;
        use crate::world::appearance::Action as Appearance;
        let id = Uuid::from_u128(1);
        let preview = || InvAction::Preview(id, None);
        for kind in [
            PreviewKind::Gesture,
            PreviewKind::WornShape,
            PreviewKind::WornPhysics,
            PreviewKind::Script,
        ] {
            assert!(waits_behind(&preview(), Some(kind)), "{kind:?}");
        }
        for kind in [PreviewKind::Document, PreviewKind::Library] {
            assert!(!waits_behind(&preview(), Some(kind)), "{kind:?}: shown over the picture");
        }
        assert!(!waits_behind(&preview(), None), "nothing opens");

        let elsewhere = [
            InvAction::Profile(id),
            InvAction::AboutLandmark(id, id),
            InvAction::ShowLandmarkOnMap(id),
            InvAction::EditEnvironment(id),
            InvAction::Gesture(Gesture::Open(id)),
        ];
        for action in elsewhere {
            assert!(waits_behind(&action, None));
            let from_a_pane = InvAction::Panel {
                editor: id,
                action: Box::new(action),
            };
            assert!(waits_behind(&from_a_pane, None), "from another inventory window");
        }
        let here = [
            InvAction::Appearance(Appearance::WearItem {
                item: id,
                replace: false,
                point: 0,
            }),
            InvAction::Gesture(Gesture::Play(id)),
            InvAction::Sound(id),
            InvAction::ShowMain(id),
        ];
        for action in here {
            assert!(!waits_behind(&action, None));
        }
    }

    #[test]
    fn keys_of_the_inventory_never_reach_the_shutter() {
        assert!(viewfinder_hears(false, false));
        assert!(!viewfinder_hears(true, false), "typed in its window outside");
        assert!(!viewfinder_hears(false, true), "typed in a field");
    }

    #[test]
    fn a_photo_from_the_viewfinder_never_carries_the_interface() {
        assert!(photo_interface(true, true, false, false), "the photo window's option");
        assert!(!photo_interface(true, true, false, true), "from the viewfinder");
        assert!(!photo_interface(true, false, false, false), "other proportions");
        assert!(!photo_interface(true, true, true, false), "an outfit's picture");
        assert!(!photo_interface(false, true, false, false));
    }
}
