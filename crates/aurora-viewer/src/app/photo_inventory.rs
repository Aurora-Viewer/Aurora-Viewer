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
use crate::ui::viewfinder::InventoryButton;
use crate::ui::widgets::PhotoWindows;
use uuid::Uuid;

/// The inventory's main window.
const WINDOW: &str = "inventory";

/// The inventory asked for over the picture.
#[derive(Default)]
pub(super) struct PhotoInventory {
    pub over: bool,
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
    /// Its windows outside the viewer's.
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
        if self.blocked {
            Shown::Hidden
        } else if self.over && !self.outfit {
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
    /// Every frame: the photo mode over (closed, a teleport, another look
    /// chosen in Preferences…) or @showinv ends it.
    pub fn follow(&mut self, full_frame: bool, blocked: bool) {
        self.over &= full_frame && !blocked;
    }

    /// The inventory's own windows may ask for the main one ("Show in Main
    /// Panel"…), as everything does, by raising `panel`, lowered before they
    /// are drawn: it opens over the picture, and `panel` goes back to `kept`.
    pub fn take_main(&mut self, kept: bool, panel: &mut bool) {
        self.over |= *panel;
        *panel = kept;
    }
}

/// The viewfinder reads a key of the keyboard (Enter is its shutter): not one
/// typed in a field, nor in a window outside the viewer's.
pub(super) fn viewfinder_hears(from_outside: bool, typing: bool) -> bool {
    !from_outside && !typing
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

    /// The photo mode's frame: the inventory over the picture, or its windows
    /// outside the viewer's. `landmark`: as for `inventory_windows`.
    pub(super) fn inventory_over_photo(&mut self, ctx: &egui::Context, p: &crate::theme::Palette, landmark: &mut Option<Uuid>) {
        let facts = self.photo_inventory_facts();
        let how = match facts.shown() {
            Shown::Hidden => return,
            Shown::OutsideOnly => PhotoWindows::OutsideOnly,
            Shown::Over => PhotoWindows::Raised,
        };
        // no bars here: its room is the whole window (as the poser's)
        let screen = ctx.content_rect();
        ui::layout::set_work_area(ctx, screen);
        ui::layout::set_move_area(ctx, screen);
        let inventory = self.settings.inventory.clone();
        let imports = self.settings.imports.clone();
        ui::widgets::set_photo_windows(ctx, how);
        if facts.main_outside() {
            let mut open = true;
            self.inventory_windows(ctx, p, &mut open, landmark);
            self.panels.inventory = open;
        } else {
            // (lowered while its windows are drawn: `take_main`)
            let kept = std::mem::take(&mut self.panels.inventory);
            let over = how == PhotoWindows::Raised;
            let mut open = over || kept;
            self.inventory_windows(ctx, p, &mut open, landmark);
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
            let mut state = PhotoInventory { over: true };
            state.follow(full_frame, blocked);
            assert_eq!(state.over, stays, "{full_frame} {blocked}");
        }
        let mut closed = PhotoInventory::default();
        closed.follow(true, false);
        assert!(!closed.over, "never opened by itself");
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
    fn keys_of_the_inventory_never_reach_the_shutter() {
        assert!(viewfinder_hears(false, false));
        assert!(!viewfinder_hears(true, false), "typed in a window outside");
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
