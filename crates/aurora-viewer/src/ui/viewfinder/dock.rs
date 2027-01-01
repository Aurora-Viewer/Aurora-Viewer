//! The viewfinder's dock: the buttons at the right of the picture, above and
//! under the shutter, which of them show (`Prefs::hidden_buttons`), and its
//! right-click menu, where each can be pressed by its name, shown or hidden
//! (AV-5443, the last part of the photo mode's panels). Aurora's own: no
//! reference viewer has a viewfinder.
//!
//! The dock, its menu and the count of its columns read one list,
//! [`DockButton::ALL`]: a button added there is in all three, and shows.
//! Hiding a button never takes its action away: the menu's names press the
//! hidden ones too, and the shortcuts are the keyboard's (app/viewfinder.rs).

use super::{Isolate, Out, Viewfinder, bold, icon, keep_keys, side_panel};
use crate::snapshot::Settings;
use crate::snapshot::viewfinder::Prefs;
use crate::theme::Palette;
use crate::ui::menu;
use crate::ui::snapshot::SnapshotUi;
use aurora_i18n::tr;
use egui::{Align2, Id, LayerId, Order, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use std::borrow::Cow;

/// The dock's Inventory and Edit buttons (app/photo_inventory.rs,
/// app/photo_edit.rs).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum DockTool {
    /// None in the outfit's square photo mode.
    #[default]
    Absent,
    /// Greyed: RLVa's @showinv, or its locks on building.
    Blocked,
    Closed,
    Open,
}

/// A button of the dock that can be hidden. The shutter and Exit are not
/// here: they always stay.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DockButton {
    Menu,
    Drawer,
    Display,
    Pad,
    FreezeWorld,
    Light,
    OpenShutter,
    Isolate,
    Looks,
    Presets,
    Poser,
    Inventory,
    Edit,
    Help,
}

/// Those above the shutter, the first of `DockButton::ALL`: the display and
/// the panels of the shot. Under it, what the photo shows, the tools of the
/// scene and the help.
const ABOVE: usize = 7;

impl DockButton {
    /// In the dock's order.
    pub const ALL: [DockButton; 14] = [
        DockButton::Menu,
        DockButton::Drawer,
        DockButton::Display,
        DockButton::Pad,
        DockButton::FreezeWorld,
        DockButton::Light,
        DockButton::OpenShutter,
        DockButton::Isolate,
        DockButton::Looks,
        DockButton::Presets,
        DockButton::Poser,
        DockButton::Inventory,
        DockButton::Edit,
        DockButton::Help,
    ];

    /// Its name in the settings: never changed once released.
    pub fn key(self) -> &'static str {
        match self {
            DockButton::Menu => "menu",
            DockButton::Drawer => "settings",
            DockButton::Display => "display",
            DockButton::Pad => "pad",
            DockButton::FreezeWorld => "freeze-world",
            DockButton::Light => "light",
            DockButton::OpenShutter => "open-shutter",
            DockButton::Isolate => "isolate",
            DockButton::Looks => "filters",
            DockButton::Presets => "camera-presets",
            DockButton::Poser => "poser",
            DockButton::Inventory => "inventory",
            DockButton::Edit => "edit",
            DockButton::Help => "help",
        }
    }

    /// Its name in the menu: its panel's title where it has one.
    fn name(self) -> &'static str {
        match self {
            DockButton::Menu => tr!("photo-vf-menu"),
            DockButton::Drawer => tr!("photo-vf-drawer"),
            DockButton::Display => tr!("photo-vf-dock-display"),
            DockButton::Pad => tr!("photo-vf-dock-pad"),
            DockButton::FreezeWorld => tr!("photo-freeze-world"),
            DockButton::Light => tr!("photo-section-light"),
            DockButton::OpenShutter => tr!("photo-open-shutter"),
            DockButton::Isolate => tr!("photo-isolate"),
            DockButton::Looks => tr!("photo-looks"),
            DockButton::Presets => tr!("camera-presets"),
            DockButton::Poser => tr!("poser-title"),
            DockButton::Inventory => tr!("photo-vf-dock-inventory"),
            DockButton::Edit => tr!("photo-vf-dock-edit"),
            DockButton::Help => tr!("common-help"),
        }
    }

    /// Its icon: the dock's, or the menu's for the two the dock writes.
    fn icon(self) -> &'static str {
        match self {
            DockButton::Menu => "layout-grid-filled",
            DockButton::Drawer => "adjustments-horizontal-filled",
            DockButton::Display => "eye-filled",
            DockButton::Pad => "device-gamepad-filled",
            DockButton::FreezeWorld => "snowflake",
            DockButton::Light => "sun-filled",
            DockButton::OpenShutter => "aperture",
            DockButton::Isolate => "user-scan",
            DockButton::Looks => "color-filter",
            DockButton::Presets => "bookmark-filled",
            DockButton::Poser => "wand",
            DockButton::Inventory => "briefcase-filled",
            DockButton::Edit => "pointer-filled",
            DockButton::Help => "help-circle-filled",
        }
    }

    fn face(self) -> Face<'static> {
        match self {
            DockButton::Display => Face::Text("DISP"),
            DockButton::Help => Face::Text("?"),
            _ => Face::Icon(self.icon()),
        }
    }
}

/// What the dock shows of the app this frame.
#[derive(Clone, Copy)]
pub(super) struct Tools<'a> {
    /// The poser's window shows over the viewfinder.
    pub posing: bool,
    /// The photo leaves something out (`snapshot::isolate`).
    pub isolating: bool,
    pub inventory: DockTool,
    pub edit: DockTool,
    /// The quick menu's keys.
    pub menu_key: &'a str,
}

impl Tools<'_> {
    fn tool(&self, b: DockButton) -> DockTool {
        tool(b, self.inventory, self.edit)
    }

    fn tip(&self, b: DockButton) -> Cow<'static, str> {
        let blocked = self.tool(b) == DockTool::Blocked;
        Cow::Borrowed(match b {
            DockButton::Menu => return Cow::Owned(tr!("photo-vf-menu-tip", key = self.menu_key)),
            DockButton::Drawer => tr!("photo-vf-drawer-tip"),
            DockButton::Display => tr!("photo-vf-disp-tip"),
            DockButton::Pad => tr!("photo-vf-pad-toggle-tip"),
            DockButton::FreezeWorld => tr!("photo-freeze-world-tip"),
            DockButton::Light => tr!("photo-vf-light-tip"),
            DockButton::OpenShutter => tr!("photo-open-shutter-effects-tip"),
            DockButton::Isolate => tr!("photo-isolate-tip"),
            DockButton::Looks => tr!("photo-looks-tip"),
            DockButton::Presets => tr!("camera-presets-tip"),
            DockButton::Poser => tr!("photo-vf-poser-tip"),
            DockButton::Inventory if blocked => tr!("photo-vf-inventory-blocked-tip"),
            DockButton::Inventory => tr!("photo-vf-inventory-tip"),
            DockButton::Edit if blocked => tr!("photo-vf-edit-blocked-tip"),
            DockButton::Edit => tr!("photo-vf-edit-tip"),
            DockButton::Help => tr!("photo-vf-help-tip"),
        })
    }
}

/// The state of a button's tool: the others are always there.
fn tool(b: DockButton, inventory: DockTool, edit: DockTool) -> DockTool {
    match b {
        DockButton::Inventory => inventory,
        DockButton::Edit => edit,
        // (nor is an outfit's square picture painted in)
        DockButton::OpenShutter if edit == DockTool::Absent => DockTool::Absent,
        _ => DockTool::Closed,
    }
}

/// The button is in the dock: there in this photo mode, and not hidden.
fn shown(b: DockButton, prefs: &Prefs, inventory: DockTool, edit: DockTool) -> bool {
    tool(b, inventory, edit) != DockTool::Absent && !prefs.hidden_buttons.contains(b.key())
}

/// The camera pad's button is in the dock (the first hint names it).
pub(super) fn pad_shown(prefs: &Prefs) -> bool {
    shown(DockButton::Pad, prefs, DockTool::Absent, DockTool::Absent)
}

/// Every button shows again. The names this build does not know (a newer
/// viewer's) are kept.
fn show_all(prefs: &mut Prefs) {
    prefs.hidden_buttons.retain(|key| !DockButton::ALL.iter().any(|b| b.key() == key));
}

impl Viewfinder {
    /// The dock on the right: everything the mouse needs; and its menu.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dock(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        screen: Rect,
        s: &mut Settings,
        panel: &mut SnapshotUi,
        tools: &Tools,
        out: &mut Vec<Out>,
    ) {
        let one = self.columns < 2;
        let first = egui::Area::new(Id::unique("vf_dock"))
            .order(Order::Foreground)
            .fade_in(false)
            .pivot(Align2::RIGHT_CENTER)
            .fixed_pos(Pos2::new(screen.right() - 20.0, screen.center().y))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = DOCK_GAP;
                    self.dock_buttons(ui, p, &DockButton::ALL[..ABOVE], s, panel, tools, out);
                    ui.add_space(SHUTTER_ROOM);
                    self.shutter_button(ui, p, out);
                    if one {
                        ui.add_space(SHUTTER_ROOM);
                        self.dock_scene(ui, p, s, panel, tools, out);
                    }
                });
            })
            .response;
        let mut asked = right_clicked(&first);
        if !one {
            let buttons = 1 + DockButton::ALL[ABOVE..]
                .iter()
                .filter(|&&b| shown(b, &s.viewfinder, tools.inventory, tools.edit))
                .count();
            let top = second_top(screen, first.rect.top(), buttons);
            let second = egui::Area::new(Id::unique("vf_dock_scene"))
                .order(Order::Foreground)
                .fade_in(false)
                .pivot(Align2::RIGHT_TOP)
                .fixed_pos(Pos2::new(screen.right() - 20.0 - SHUTTER_SIDE - DOCK_GAP, top))
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.spacing_mut().item_spacing.y = DOCK_GAP;
                        self.dock_scene(ui, p, s, panel, tools, out);
                    });
                })
                .response;
            asked = asked.or_else(|| right_clicked(&second));
        }
        if let Some(at) = asked {
            // beside the dock, so that its buttons are seen coming and
            // going; drawn from the next frame, or this same click, outside
            // it, would close it
            self.dock_menu = Some(Pos2::new(dock_left(screen, self.columns), at.y));
            ctx.request_repaint();
        } else {
            self.dock_menu(ctx, p, screen, s, panel, tools, out);
        }
    }

    /// The buttons from the shutter down, or the second column, and the way
    /// out.
    fn dock_scene(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings, panel: &mut SnapshotUi, tools: &Tools, out: &mut Vec<Out>) {
        self.dock_buttons(ui, p, &DockButton::ALL[ABOVE..], s, panel, tools, out);
        if dock_button_if(ui, p, Face::Icon("x"), tr!("photo-vf-exit-tip"), false, true) {
            out.push(Out::Exit);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dock_buttons(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        buttons: &[DockButton],
        s: &mut Settings,
        panel: &mut SnapshotUi,
        tools: &Tools,
        out: &mut Vec<Out>,
    ) {
        for &b in buttons {
            if !shown(b, &s.viewfinder, tools.inventory, tools.edit) {
                continue;
            }
            let enabled = tools.tool(b) != DockTool::Blocked;
            let lit = self.lit(b, s, panel, tools);
            if dock_button_if(ui, p, b.face(), &tools.tip(b), lit, enabled) {
                self.press(b, s, panel, out);
            }
        }
    }

    /// The button shows as on.
    fn lit(&self, b: DockButton, s: &Settings, panel: &SnapshotUi, tools: &Tools) -> bool {
        match b {
            DockButton::Menu => self.menu,
            DockButton::Drawer => self.drawer,
            DockButton::Display => false,
            DockButton::Pad => s.viewfinder.pad,
            DockButton::FreezeWorld => panel.freeze_world,
            DockButton::Light => self.light,
            DockButton::OpenShutter => self.open_shutter || panel.exposed().is_some(),
            DockButton::Isolate => self.isolate || tools.isolating,
            DockButton::Looks => self.looks || !s.looks.is_empty(),
            DockButton::Presets => self.presets,
            DockButton::Poser => tools.posing,
            DockButton::Inventory | DockButton::Edit => tools.tool(b) == DockTool::Open,
            DockButton::Help => self.help,
        }
    }

    /// What a button does, pressed in the dock or by its name in the menu.
    fn press(&mut self, b: DockButton, s: &mut Settings, panel: &mut SnapshotUi, out: &mut Vec<Out>) {
        match b {
            DockButton::Menu => {
                self.menu = !self.menu;
                self.help = false;
            }
            DockButton::Drawer => {
                self.drawer = !self.drawer;
                if self.drawer {
                    self.only_panel(b, out);
                }
            }
            DockButton::Display => s.viewfinder.display = s.viewfinder.display.next(),
            DockButton::Pad => s.viewfinder.pad = !s.viewfinder.pad,
            DockButton::FreezeWorld => panel.freeze_world = !panel.freeze_world,
            DockButton::Light => {
                self.light = !self.light;
                if self.light {
                    self.only_panel(b, out);
                }
            }
            DockButton::OpenShutter => {
                self.open_shutter = !self.open_shutter;
                if self.open_shutter {
                    self.only_panel(b, out);
                }
            }
            DockButton::Isolate => {
                self.isolate = !self.isolate;
                if self.isolate {
                    self.only_panel(b, out);
                } else {
                    out.push(Out::Isolate(Isolate::Picking(false)));
                }
            }
            DockButton::Looks => {
                self.looks = !self.looks;
                if self.looks {
                    self.only_panel(b, out);
                    // opens on the tab of the chosen look
                    if let Some(layer) = s.looks.get(panel.looks.selected) {
                        panel.looks.tab = crate::snapshot::looks::tab_of(&layer.id);
                    }
                }
            }
            DockButton::Presets => {
                self.presets = !self.presets;
                if self.presets {
                    self.only_panel(b, out);
                }
            }
            // the toolbar's Poser, the interface being hidden: pose the
            // avatar without leaving the shot
            DockButton::Poser => out.push(Out::Poser),
            // the toolbar's Inventory: change clothes or add an item
            // without leaving the shot
            DockButton::Inventory => out.push(Out::Inventory),
            // the toolbar's "Build - Edit": move a prop, or what is worn
            DockButton::Edit => out.push(Out::Edit),
            DockButton::Help => {
                self.help = !self.help;
                self.menu = false;
            }
        }
    }

    /// One panel at a time beside the dock: the others close as `kept` opens.
    fn only_panel(&mut self, kept: DockButton, out: &mut Vec<Out>) {
        self.drawer &= kept == DockButton::Drawer;
        self.light &= kept == DockButton::Light;
        self.open_shutter &= kept == DockButton::OpenShutter;
        self.looks &= kept == DockButton::Looks;
        self.presets &= kept == DockButton::Presets;
        if self.isolate && kept != DockButton::Isolate {
            self.isolate = false;
            out.push(Out::Isolate(Isolate::Picking(false)));
        }
    }

    /// The dock's right-click menu: each button's name, which presses it,
    /// and a switch that shows or hides it. It stays where it opened while
    /// the dock changes beside it (moved clear when a second column comes
    /// back under it), and open under its switches.
    #[allow(clippy::too_many_arguments)]
    fn dock_menu(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        screen: Rect,
        s: &mut Settings,
        panel: &mut SnapshotUi,
        tools: &Tools,
        out: &mut Vec<Out>,
    ) {
        let Some(at) = self.dock_menu else {
            return;
        };
        let rows: Vec<DockButton> = DockButton::ALL.into_iter().filter(|&b| tools.tool(b) != DockTool::Absent).collect();
        let width = menu::switch_width(ctx, rows.iter().map(|b| b.name()));
        // (the menu's own margins, and a gap before the dock)
        let right = at.x.min(dock_left(screen, self.columns));
        let pos = Pos2::new(right - width - 16.0, at.y);
        let mut open = true;
        let mut pressed = None;
        let prefs = &mut s.viewfinder;
        let id = Id::unique("vf_dock_menu");
        menu::popup_at(ctx, id, pos, &mut open, p, |ui| {
            menu::fixed_width(ui, width, |ui| {
                for &b in &rows {
                    let blocked = tools.tool(b) == DockTool::Blocked;
                    let mut on = !prefs.hidden_buttons.contains(b.key());
                    let was = on;
                    let tip = if blocked { tools.tip(b) } else { Cow::Borrowed("") };
                    if menu::item_switch(ui, p, b.icon(), b.name(), !blocked, &tip, &mut on) {
                        pressed = Some(b);
                    }
                    if on && !was {
                        prefs.hidden_buttons.remove(b.key());
                    } else if !on && was {
                        prefs.hidden_buttons.insert(b.key().to_owned());
                    }
                    if on != was {
                        ui.ctx().request_repaint();
                    }
                }
                menu::separator(ui, p);
                let hidden = DockButton::ALL.iter().any(|b| prefs.hidden_buttons.contains(b.key()));
                if menu::item_stays(ui, p, "eye-filled", tr!("photo-vf-dock-show-all"), hidden) {
                    show_all(prefs);
                    ui.ctx().request_repaint();
                }
            });
        });
        // the arrow keys give the keyboard to a menu's rows: here they move
        // the avatar and the camera, and Enter is the shutter
        if let Some(row) = ctx.memory(|m| m.focused())
            && ctx
                .read_response(row)
                .is_some_and(|r| r.layer_id == LayerId::new(Order::Foreground, id))
        {
            ctx.memory_mut(|m| m.surrender_focus(row));
        }
        if let Some(b) = pressed {
            open = false;
            self.press(b, s, panel, out);
        }
        if !open {
            self.dock_menu = None;
        }
    }

    /// Escape closes the dock's menu, and nothing else: the press is taken
    /// out of the `events` egui is about to give the build tools and their
    /// pickers too. True when it was open.
    pub fn escape_dock_menu(&mut self, events: Option<&mut Vec<egui::Event>>) -> bool {
        let open = self.dock_menu.take().is_some();
        if open && let Some(events) = events {
            events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            });
        }
        open
    }
}

/// Where a right click landed on this part of the dock, whatever is under it
/// there: a button, a greyed one, the shutter, or the gap between two.
fn right_clicked(area: &egui::Response) -> Option<Pos2> {
    // (not while the left button holds the shutter)
    let at = area.ctx.input(|i| {
        (i.pointer.secondary_clicked() && !i.pointer.primary_down())
            .then(|| i.pointer.interact_pos())
            .flatten()
    })?;
    // (not through the menu, or a window over the dock)
    (area.rect.contains(at) && area.ctx.layer_id_at(at) == Some(area.layer_id)).then_some(at)
}

/// The face of a dock button.
enum Face<'a> {
    Icon(&'a str),
    Text(&'a str),
}

/// The side of a dock button.
pub(crate) const DOCK_SIDE: f32 = 44.0;
/// Between two of the dock's buttons.
const DOCK_GAP: f32 = 10.0;
/// The shutter's button, and the room above and under it.
pub(super) const SHUTTER_SIDE: f32 = 66.0;
const SHUTTER_ROOM: f32 = 6.0;
/// Kept clear at the top and at the bottom of the window: the top bar and the
/// sharp zone's text, at the dock's side.
const DOCK_CLEAR: f32 = 58.0;

/// The dock's columns, for `buttons` in `room` points of height: a second
/// one, left of the shutter's, when one is too tall (a 1080p screen at 125 %).
fn dock_columns(room: f32, buttons: usize) -> usize {
    let height = buttons as f32 * (DOCK_SIDE + DOCK_GAP) + SHUTTER_SIDE + 2.0 * SHUTTER_ROOM;
    if height <= room { 1 } else { 2 }
}

/// The top of the second column of `buttons`: in line with the first one's
/// (`first`), higher when that one, short of hidden buttons, starts too low
/// for it.
fn second_top(screen: Rect, first: f32, buttons: usize) -> f32 {
    let height = buttons as f32 * (DOCK_SIDE + DOCK_GAP) - DOCK_GAP;
    first.min(screen.bottom() - DOCK_CLEAR - height)
}

/// Left of the dock: where its panels open and the windows over the picture
/// stop.
pub(super) fn dock_left(screen: Rect, columns: usize) -> f32 {
    // (the second column stands clear of the shutter, wider than the buttons)
    let second = if columns > 1 {
        DOCK_SIDE + DOCK_GAP + (SHUTTER_SIDE - DOCK_SIDE) / 2.0
    } else {
        0.0
    };
    screen.right() - 84.0 - second
}

/// The histogram: beside the dock, above where the panels start.
pub(super) fn histogram_place(screen: Rect, columns: usize) -> Rect {
    let size = Vec2::new(150.0, 62.0);
    Rect::from_min_size(Pos2::new(dock_left(screen, columns) - size.x, screen.top() + 52.0), size)
}

/// The dock's columns on this `screen`: the buttons really shown, and Exit.
pub(super) fn columns_on(screen: Rect, prefs: &Prefs, inventory: DockTool, edit: DockTool) -> usize {
    let buttons = DockButton::ALL.into_iter().filter(|&b| shown(b, prefs, inventory, edit)).count() + 1;
    dock_columns(screen.height() - 2.0 * DOCK_CLEAR, buttons)
}

/// The room of the windows over the picture (the poser's, the inventory's…):
/// the whole `screen` but the dock, whose shutter stays in reach. A window
/// against the right edge moves clear of it, and comes back with the room.
pub(crate) fn windows_room(screen: Rect, prefs: &Prefs, inventory: DockTool, edit: DockTool) -> Rect {
    let right = dock_left(screen, columns_on(screen, prefs, inventory, edit));
    Rect::from_min_max(screen.min, Pos2::new(right, screen.bottom()))
}

/// Between the scripted objects' windows and what they stand beside.
const NOTICES_GAP: f32 = 8.0;
/// Kept for the hints, the lens ring and the bottom bar under them.
const NOTICES_UNDER: f32 = 220.0;

/// The room of the scripted objects' windows over the picture
/// (`notifications::ToastEnv::room`): left of the dock, or of the `panel`
/// open beside it (its left edge), under the histogram, above the hints.
pub(super) fn notices_room(screen: Rect, columns: usize, panel: Option<f32>) -> Rect {
    let top = histogram_place(screen, columns).bottom() + NOTICES_GAP;
    let right = panel.map_or(dock_left(screen, columns), |left| left - NOTICES_GAP);
    let bottom = (screen.bottom() - NOTICES_UNDER).max(top + DOCK_SIDE);
    Rect::from_min_max(Pos2::new(screen.left(), top), Pos2::new(right.max(screen.left()), bottom))
}

impl Viewfinder {
    /// `notices_room` for what the viewfinder shows now.
    pub(crate) fn notices_room(&self, ctx: &egui::Context) -> Rect {
        let screen = ctx.content_rect();
        let filters = ctx.memory(|m| m.area_rect(Id::unique("vf_looks"))).filter(|_| self.looks);
        let beside = self.panel_left(screen, filters);
        let mut room = notices_room(screen, self.columns, beside);
        // (moved to the other side, the filters are where it starts: a center
        // the user widened goes that far)
        if beside.is_none()
            && let Some(filters) = filters.filter(|r| r.right() + NOTICES_GAP < room.right())
        {
            room.min.x = filters.right() + NOTICES_GAP;
        }
        room
    }

    /// Where the filters panel moved to `pos` stands while the scripted
    /// objects' windows are out: as far right as they need to fit at its
    /// left, by the dock at most, where the other panels stand.
    pub(super) fn clear_of_notices(&self, screen: Rect, pos: Pos2) -> Pos2 {
        let by_dock = dock_left(screen, self.columns) - side_panel::OUTER;
        if pos.x + side_panel::OUTER < by_dock {
            // (moved to the other side: the windows unroll by the dock)
            return pos;
        }
        let fits = screen.left() + crate::ui::notification_center::ROOM_NARROWEST + NOTICES_GAP;
        Pos2::new(pos.x.max(fits.min(by_dock)), pos.y)
    }

    /// The left edge of the panel open where the scripted objects' windows
    /// unroll: one of `side_panel`'s, or the filters (`filters`: where they
    /// were moved) while they still stand there.
    pub(super) fn panel_left(&self, screen: Rect, filters: Option<Rect>) -> Option<f32> {
        let right = dock_left(screen, self.columns);
        let left = right - side_panel::OUTER;
        if self.drawer || self.light || self.open_shutter || self.isolate || self.presets {
            return Some(left);
        }
        let place = Rect::from_min_max(Pos2::new(left, screen.top() + side_panel::TOP), Pos2::new(right, screen.bottom()));
        filters.filter(|r| self.looks && r.intersects(place)).map(|r| r.left())
    }
}

/// The face of the dock's buttons, shared by everything of photo mode that
/// sits over the world like them (the reel's tray, its quick view): the
/// night's blue let through, lighter under the pointer or when on, a thin
/// edge, teal when on. `alpha` fades it.
pub(crate) fn dock_face(painter: &egui::Painter, p: &Palette, rect: Rect, lit: bool, on: bool, alpha: f32) {
    let radius = painter.ctx().global_style().visuals.window_corner_radius;
    let fill = if lit || on {
        p.panel.gamma_multiply(0.85)
    } else {
        p.navy.gamma_multiply(0.55)
    };
    painter.rect_filled(rect, radius, fill.gamma_multiply(alpha));
    let edge = if on {
        p.teal.gamma_multiply(0.7)
    } else {
        p.ink.gamma_multiply(0.16)
    };
    painter.rect_stroke(rect, radius, Stroke::new(1.0, edge.gamma_multiply(alpha)), StrokeKind::Inside);
}

/// The dock's face as a frame, for a panel of photo mode that holds
/// widgets (the card, the quick view's bars).
pub(crate) fn dock_frame(p: &Palette, visuals: &egui::Visuals, margin: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(p.navy.gamma_multiply(0.55))
        .stroke(Stroke::new(1.0, p.ink.gamma_multiply(0.16)))
        .corner_radius(visuals.window_corner_radius)
        .inner_margin(egui::Margin::same(margin))
}

/// A 44-point button of the dock; true when clicked. Not `enabled`, it is
/// greyed, takes no click and its tip says why.
fn dock_button_if(ui: &mut egui::Ui, p: &Palette, face: Face, tip: &str, on: bool, enabled: bool) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(DOCK_SIDE), sense);
    let alpha = if enabled { 1.0 } else { 0.5 };
    let ink = p.ink.gamma_multiply(alpha);
    dock_face(ui.painter(), p, rect, enabled && resp.hovered(), on, alpha);
    match face {
        Face::Icon(name) => icon(ui.painter(), name, Rect::from_center_size(rect.center(), Vec2::splat(20.0)), ink),
        Face::Text(text) => {
            let size = if text.chars().count() == 1 { 16.0 } else { 11.0 };
            ui.painter()
                .text(rect.center(), Align2::CENTER_CENTER, text, bold(ui.ctx(), size), ink);
        }
    }
    keep_keys(&resp);
    resp.on_hover_text(tip).clicked()
}

#[cfg(test)]
#[path = "dock_tests.rs"]
mod tests;
