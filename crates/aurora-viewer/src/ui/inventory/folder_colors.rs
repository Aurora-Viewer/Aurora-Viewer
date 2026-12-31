//! Folder icon colors: a color the user gives the icon of an inventory
//! folder, to find it at a glance, from the sub-menu of its right-click menu
//! or the palette window its "Custom color…" opens. Kept in this viewer's inventory
//! preferences by folder id, never sent to the grid: nobody else sees it.
//! An Aurora addition (the Legacy Viewer has no equivalent), on by default:
//! nothing changes until a folder is given a color. The inventory
//! preferences can turn it off (menu entry and tints hidden, colors kept).

use super::context_catalog::Command;
use super::*;
use crate::ui::{
    menu,
    widgets::{Floater, color::Rgba, color_button},
};
use egui::{Color32, Sense, Stroke};

/// The palette's colors, readable on the dark and the light theme alike.
pub const PRESETS: [[u8; 3]; 12] = [
    [0xE5, 0x48, 0x4D], // red
    [0xF7, 0x6B, 0x15], // orange
    [0xFF, 0xB2, 0x24], // amber
    [0x8D, 0xB6, 0x00], // lime
    [0x30, 0xA4, 0x6C], // green
    [0x12, 0xA5, 0x94], // teal
    [0x05, 0xA2, 0xC2], // cyan
    [0x3E, 0x63, 0xDD], // blue
    [0x8E, 0x4E, 0xC6], // purple
    [0xD6, 0x40, 0x9F], // pink
    [0xAD, 0x7F, 0x58], // brown
    [0x8B, 0x8D, 0x98], // gray
];
const SWATCH: f32 = 22.0;
const PER_ROW: usize = 6;
const GAP: f32 = 6.0;

/// The colors given, by folder (`InventoryPreferences::folder_colors`).
type Colors = std::collections::BTreeMap<Uuid, [u8; 3]>;

/// The tint of a folder's icon, when the user colored it (and the colors are
/// turned on).
pub fn tint(prefs: &InventoryPreferences, id: Uuid) -> Option<Color32> {
    if !prefs.folder_colors_enabled {
        return None;
    }
    prefs.folder_colors.get(&id).map(|&[r, g, b]| Color32::from_rgb(r, g, b))
}

/// Gives every folder of `ids` this color, or its default one with `None`.
pub fn set(prefs: &mut InventoryPreferences, ids: &[Uuid], color: Option<[u8; 3]>) {
    for id in ids {
        give(&mut prefs.folder_colors, *id, color);
    }
}

fn give(colors: &mut Colors, id: Uuid, color: Option<[u8; 3]>) {
    match color {
        Some(color) => {
            colors.insert(id, color);
        }
        None => {
            colors.remove(&id);
        }
    }
}

/// New folders take their parent's color (the switch on): `created` are the
/// folders a change just made, under the ids the server gave them and parents
/// first, so a tree made at once takes the color down. A folder already
/// colored keeps its own; folders merely loaded never pass here. Whether a
/// color was given (the preferences then need saving).
pub fn inherit(prefs: &mut InventoryPreferences, created: &[aurora_net::inventory::InvFolder]) -> bool {
    if !prefs.folder_colors_enabled || !prefs.folder_colors_inherit {
        return false;
    }
    let mut given = false;
    for folder in created {
        if prefs.folder_colors.contains_key(&folder.id) {
            continue;
        }
        if let Some(&color) = prefs.folder_colors.get(&folder.parent) {
            prefs.folder_colors.insert(folder.id, color);
            given = true;
        }
    }
    given
}

/// The color all of `ids` share, if they share one.
fn shared(prefs: &InventoryPreferences, ids: &[Uuid]) -> Option<[u8; 3]> {
    shared_in(&prefs.folder_colors, ids)
}

fn shared_in(colors: &Colors, ids: &[Uuid]) -> Option<[u8; 3]> {
    let first = *colors.get(ids.first()?)?;
    ids.iter().all(|id| colors.get(id) == Some(&first)).then_some(first)
}

/// The palette window. It colors the folders selected in its inventory
/// window, whichever they are now: click a folder, click a color, click the
/// next one. Its line under the title names them.
pub(super) struct Picker {
    ids: Vec<Uuid>,
    /// The custom swatch, seeded with the folders' color.
    custom: Rgba,
    /// Opened from a menu: comes to the front once shown. The window keeps
    /// its id, so egui reopens it at its old depth, under an inventory
    /// clicked since (the expanded window covers it).
    raise: bool,
    /// "Also color subfolders": the folders below have their folder's color,
    /// or get it with the next one picked. At an opening it shows whether they
    /// have it already (`gather`).
    subfolders: bool,
    /// The user used the switch, or picked a color, since the opening: folders
    /// that arrive no longer change what it shows.
    chosen: bool,
    /// The colors the switch turned off gives back to the folders below: those
    /// they had at the opening. Opened with the switch on, none: what they had
    /// before it is not known any more.
    before: Colors,
    /// The folders below met since the opening: one that leaves and comes back
    /// may have the color the switch gave it, not one of its own.
    met: HashSet<Uuid>,
    /// The colors as this picker last saw or left them: another change to its
    /// folders (a sub-menu's, another window's) is a new opening.
    seen: Colors,
    /// The folders selected when the sub-menu opened it: until they change it
    /// stays on the menu's own, which a right click in the Aurora inventory's
    /// folder column leaves unselected.
    beside: Option<Vec<Uuid>>,
    /// The folders below `ids`, kept for the inventory generation they were
    /// gathered at (a tree under "My Inventory" can hold thousands).
    below: Option<Below>,
    /// How often they were gathered.
    #[cfg(test)]
    gathered: usize,
}

/// The folders below a picker's own.
struct Below {
    of: Vec<Uuid>,
    generation: u64,
    /// Each with the folder whose color it takes, sorted.
    folders: Vec<(Uuid, Uuid)>,
}

impl Picker {
    pub(super) fn new(prefs: &InventoryPreferences, ids: Vec<Uuid>) -> Self {
        Self::of(&prefs.folder_colors, ids)
    }

    /// The window behind "Custom color…". The sub-menu's switch was on
    /// (`subfolders`): it stays on, also without a color to give yet, so the
    /// one picked there goes to what a preset would have colored. `selected`:
    /// the folders selected now.
    pub(super) fn from_submenu(prefs: &InventoryPreferences, ids: Vec<Uuid>, subfolders: bool, selected: Vec<Uuid>) -> Self {
        Self {
            subfolders,
            chosen: subfolders,
            beside: Some(selected),
            ..Self::new(prefs, ids)
        }
    }

    fn of(colors: &Colors, ids: Vec<Uuid>) -> Self {
        let [r, g, b] = shared_in(colors, &ids).unwrap_or(PRESETS[7]);
        Self {
            ids,
            custom: [r, g, b, 255],
            raise: true,
            subfolders: false,
            chosen: false,
            before: Colors::new(),
            met: HashSet::new(),
            seen: colors.clone(),
            beside: None,
            below: None,
            #[cfg(test)]
            gathered: 0,
        }
    }

    /// Gathers the folders below the targets, when these or the inventory
    /// changed, and works out from them what the switch shows and gives back:
    /// once per opening, not in every frame.
    fn gather(&mut self, inv: &Inventory, colors: &Colors) {
        let first = self.below.as_ref().is_none_or(|below| below.of != self.ids);
        if !first && self.below.as_ref().is_some_and(|below| below.generation == inv.generation) {
            return;
        }
        let folders = descendants(inv, &self.ids);
        if !self.chosen {
            self.subfolders = !folders.is_empty() && folders.iter().all(|folder| takes_its_color(colors, folder));
            self.before.clear();
        }
        // one that arrives once the switch was used has a color of its own,
        // also when it is the one the switch gives
        let arriving = self.chosen && !first;
        if !arriving {
            self.met.clear();
        }
        for folder in &folders {
            if self.met.insert(folder.0)
                && (arriving || !(self.subfolders && takes_its_color(colors, folder)))
                && let Some(&color) = colors.get(&folder.0)
            {
                self.before.insert(folder.0, color);
            }
        }
        self.below = Some(Below {
            of: self.ids.clone(),
            generation: inv.generation,
            folders,
        });
        #[cfg(test)]
        {
            self.gathered += 1;
        }
    }

    /// The folders below the targets, as last gathered.
    fn below(&self) -> &[(Uuid, Uuid)] {
        self.below.as_ref().map_or(&[], |below| below.folders.as_slice())
    }

    /// The switch turned on gives the folders below their folder's color at
    /// once (one without a color has none to give: theirs stay until one is
    /// picked); turned off it gives back what they had (`before`).
    fn switch(&mut self, inv: &Inventory, colors: &mut Colors, on: bool) {
        self.gather(inv, colors);
        self.subfolders = on;
        self.chosen = true;
        for (id, from) in self.below() {
            if !on {
                give(colors, *id, self.before.get(id).copied());
            } else if let Some(&color) = colors.get(from) {
                colors.insert(*id, color);
            }
        }
        self.seen.clone_from(colors);
    }

    /// What a click colors: the targets, and the folders below them when the
    /// switch is on.
    fn colored_by_a_click(&mut self, inv: &Inventory, colors: &Colors) -> Vec<Uuid> {
        self.gather(inv, colors);
        let mut ids = self.ids.clone();
        if self.subfolders {
            ids.extend(self.below().iter().map(|(id, _)| id));
        }
        ids
    }

    /// Gives what a click colors this color, or its default one with `None`.
    fn color(&mut self, inv: &Inventory, colors: &mut Colors, color: Option<[u8; 3]>) {
        for id in self.colored_by_a_click(inv, colors) {
            give(colors, id, color);
        }
        self.chosen = true;
        self.seen.clone_from(colors);
    }

    /// Whether "Restore default" has a color to take away.
    fn restorable(&self, colors: &Colors) -> bool {
        self.ids.iter().any(|id| colors.contains_key(id))
            || (self.subfolders && !colors.is_empty() && self.below().iter().any(|(id, _)| colors.contains_key(id)))
    }

    /// Follows the selection: new folders also bring their color to the
    /// custom swatch.
    fn retarget(&mut self, prefs: &InventoryPreferences, ids: Vec<Uuid>) {
        if ids != self.ids {
            if let Some([r, g, b]) = shared(prefs, &ids) {
                self.custom = [r, g, b, 255];
            }
            self.ids = ids;
            self.open_again();
        }
    }

    /// A color given to its folders elsewhere since (a sub-menu's choice while
    /// the window is open): what the switch shows is worked out again.
    fn notice(&mut self, colors: &Colors) {
        if self.seen == *colors {
            return;
        }
        let changed = |id: &Uuid| self.seen.get(id) != colors.get(id);
        if self.ids.iter().any(changed) || self.below().iter().any(|(id, _)| changed(id)) {
            self.open_again();
        }
        self.seen.clone_from(colors);
    }

    fn open_again(&mut self) {
        self.subfolders = false;
        self.chosen = false;
        self.below = None;
    }
}

/// Whether a folder below has the color of the one it takes it from.
fn takes_its_color(colors: &Colors, (id, from): &(Uuid, Uuid)) -> bool {
    colors.get(from).is_some_and(|color| colors.get(id) == Some(color))
}

/// The folders of a selection, the ones a color applies to, in a steady order.
pub(super) fn folders<'a>(inv: &Inventory, ids: impl IntoIterator<Item = &'a Uuid>) -> Vec<Uuid> {
    let mut folders: Vec<Uuid> = ids.into_iter().copied().filter(|id| inv.folders.contains_key(id)).collect();
    folders.sort_unstable();
    folders
}

/// Every folder below `roots` (not the roots themselves), each once, even if
/// a corrupt tree loops, with the root it takes its color from: the nearest
/// one above it, where a root lies under another one.
fn descendants(inv: &Inventory, roots: &[Uuid]) -> Vec<(Uuid, Uuid)> {
    let mut seen: HashSet<Uuid> = roots.iter().copied().collect();
    let mut below = Vec::new();
    // a root is never entered from the one above it: what is below it is its own
    let mut next: Vec<(Uuid, Uuid)> = roots.iter().map(|&root| (root, root)).collect();
    while let Some((id, root)) = next.pop() {
        let Some(folder) = inv.folders.get(&id) else { continue };
        for &child in &folder.children {
            if inv.folders.contains_key(&child) && seen.insert(child) {
                below.push((child, root));
                next.push((child, root));
            }
        }
    }
    below.sort_unstable();
    below
}

/// The palette window: a click on a swatch colors the selected folders at
/// once; the custom swatch opens the color picker; "Restore default" removes
/// the color.
pub(super) fn show(ctx: &egui::Context, p: &Palette, inv: &Inventory, st: &mut InventoryUi, prefs: &mut InventoryPreferences) {
    st.folder_color_menu
        .drop_closed(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT));
    let ui_id = st.ui_id;
    let Some(picker) = &mut st.folder_color else {
        return;
    };
    let selected = folders(inv, &st.selection);
    let gone = picker.ids.iter().any(|id| !inv.folders.contains_key(id));
    if gone || picker.beside.as_ref() != Some(&selected) {
        picker.beside = None;
        picker.retarget(prefs, selected);
    }
    picker.notice(&prefs.folder_colors);
    picker.gather(inv, &prefs.folder_colors);
    let target = match picker.ids.as_slice() {
        [] => None,
        [one] => Some(super::folder_name(inv, *one)),
        many => Some(aurora_i18n::tr!("inventory-folder-color-many", count = many.len()).to_owned()),
    };
    let window_id = format!("inventory_folder_color_{ui_id}");
    let size = Vec2::new(220.0, 150.0);
    let mut open = true;
    Floater::new(
        &window_id,
        aurora_i18n::tr!("inventory-folder-color-title"),
        ctx.content_rect().center() - size / 2.0,
        size,
    )
    .auto_height()
    .show(ctx, p, &mut open, |ui| {
        let current = shared(prefs, &picker.ids);
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        // what a click colors, so a selection changed since is never a surprise
        match &target {
            Some(name) => ui.label(RichText::new(name).strong().color(p.ink)),
            None => ui.label(RichText::new(aurora_i18n::tr!("inventory-folder-color-none")).color(p.muted)),
        };
        ui.add_enabled_ui(target.is_some(), |ui| {
            subfolders_switch(ui, p, inv, picker, &mut prefs.folder_colors);
            palette(ui, p, ui_id, inv, picker, &mut prefs.folder_colors, current);
        });
        ui.label(
            RichText::new(aurora_i18n::tr!("inventory-folder-color-private"))
                .size(11.0)
                .color(p.muted),
        );
    });
    if std::mem::take(&mut picker.raise) {
        crate::ui::widgets::bring_floater_front(ctx, &window_id);
    }
    if !open || !prefs.folder_colors_enabled {
        st.folder_color = None;
    }
}

/// The swatches, the custom color and "Restore default" of the picker's
/// folders (and of the folders below them, the switch on).
fn palette(
    ui: &mut egui::Ui,
    p: &Palette,
    ui_id: Uuid,
    inv: &Inventory,
    picker: &mut Picker,
    colors: &mut Colors,
    current: Option<[u8; 3]>,
) {
    if let Some(color) = swatches(ui, p, current) {
        picker.color(inv, colors, Some(color));
        let [r, g, b] = color;
        picker.custom = [r, g, b, 255];
    }
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        if color_button(ui, p, ("inventory_folder_color_custom", ui_id), &mut picker.custom, false).changed() {
            let [r, g, b, _] = picker.custom;
            picker.color(inv, colors, Some([r, g, b]));
        }
        ui.label(RichText::new(aurora_i18n::tr!("inventory-folder-color-custom")).color(p.ink));
    });
    if ui
        .add_enabled(
            picker.restorable(colors),
            egui::Button::new(aurora_i18n::tr!("inventory-folder-color-restore")),
        )
        .clicked()
    {
        picker.color(inv, colors, None);
    }
}

/// "Also color subfolders", which acts at once (`Picker::switch`); greyed when
/// the folders have no subfolder.
fn subfolders_switch(ui: &mut egui::Ui, p: &Palette, inv: &Inventory, picker: &mut Picker, colors: &mut Colors) -> egui::Response {
    let count = picker.below().len();
    let mut on = picker.subfolders;
    let response = ui
        .add_enabled_ui(count > 0, |ui| {
            let label = aurora_i18n::tr!("inventory-folder-color-subfolders", count = count);
            crate::ui::widgets::switch_labeled_wrapped(ui, p, &mut on, RichText::new(label).color(p.ink))
        })
        .inner;
    if on != picker.subfolders {
        picker.switch(inv, colors, on);
    }
    response
}

/// The rows of preset colors, the `current` one outlined; the one clicked.
fn swatches(ui: &mut egui::Ui, p: &Palette, current: Option<[u8; 3]>) -> Option<[u8; 3]> {
    let mut clicked = None;
    for row in PRESETS.chunks(PER_ROW) {
        ui.horizontal(|ui| {
            // the height the row has once shown, for the pass that measures the
            // sub-menu too: egui gives it there its content's height alone, and
            // in a window outside the viewer, whose menus scroll past the
            // height measured, "Custom color…" was under the edge
            ui.set_min_height(ui.spacing().interact_size.y);
            for &color in row {
                if swatch(ui, p, color, current == Some(color)).clicked() {
                    clicked = Some(color);
                }
            }
        });
    }
    clicked
}

/// The state of the folder color sub-menu while its menu is open.
#[derive(Default)]
pub(super) struct Submenu {
    picker: Option<Picker>,
    /// The frame its menu was last drawn in: a gap is a new opening.
    frame: u64,
    /// Where the colors (their inset included) and the switch were drawn.
    #[cfg(test)]
    swatches: Option<egui::Rect>,
    #[cfg(test)]
    switch: Option<egui::Rect>,
}

impl Submenu {
    /// A command closed the menu: opened again in the next frame already, it
    /// starts afresh as it does after a pause (`drop_closed` sees only that).
    pub(super) fn menu_closed(&mut self) {
        self.picker = None;
    }

    /// Drops the picker, and the folders gathered for it, once the menu was
    /// closed a frame ago.
    fn drop_closed(&mut self, frame: u64) {
        if frame > self.frame + 1 {
            self.picker = None;
        }
    }

    /// The menu is drawn in this frame, the sub-menu open or not: passing over
    /// another entry forgets nothing the switch gives back.
    pub(super) fn menu_open(&mut self, frame: u64) {
        self.drop_closed(frame);
        self.frame = frame;
    }

    /// The picker of this opening, made afresh when the menu was closed or is
    /// on other folders. It lives as long as the menu is open, so the folders
    /// below are gathered once.
    fn opened(&mut self, colors: &Colors, ids: &[Uuid]) -> &mut Picker {
        if self.picker.as_ref().is_some_and(|picker| picker.ids != ids) {
            self.picker = None;
        }
        self.picker.get_or_insert_with(|| Picker::of(colors, ids.to_vec()))
    }
}

/// The content of the menu's "Folder color" for the folders `ids`: the preset
/// colors, "Also color subfolders", "Restore default", and "Custom color…"
/// for the palette window. The command chosen, which closes the menu as every
/// other of its commands does; the switch acts at once and leaves it open.
pub(super) fn submenu(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &Inventory,
    ids: &[Uuid],
    colors: &mut Colors,
    state: &mut Submenu,
) -> Option<Command> {
    let p = &p.window();
    let picker = state.opened(colors, ids);
    picker.gather(inv, colors);
    let mut command = None;
    let inset = egui::Margin::symmetric(menu::PAD as i8, GAP as i8);
    let color = egui::Frame::NONE.inner_margin(inset).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        swatches(ui, p, shared_in(colors, ids))
    });
    if let Some(color) = color.inner {
        command = Some(Command::ColorFolders(picker.colored_by_a_click(inv, colors), Some(color)));
    }
    let _switch = egui::Frame::NONE.inner_margin(inset).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        subfolders_switch(ui, p, inv, picker, colors)
    });
    menu::separator(ui, p);
    let restorable = picker.restorable(colors);
    if menu::item_if(ui, p, "restore", aurora_i18n::tr!("inventory-folder-color-restore"), restorable) {
        command = Some(Command::ColorFolders(picker.colored_by_a_click(inv, colors), None));
    }
    if menu::item(ui, p, "palette-filled", aurora_i18n::tr!("ui-minimap-custom-marker")) {
        command = Some(Command::FolderColor(ids.to_vec(), picker.subfolders));
    }
    #[cfg(test)]
    {
        state.swatches = Some(color.response.rect);
        state.switch = Some(_switch.inner.rect);
    }
    command
}

/// One color of the palette, outlined when the folders have it.
fn swatch(ui: &mut egui::Ui, p: &Palette, [r, g, b]: [u8; 3], chosen: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(SWATCH), Sense::click());
    let radius = ui.visuals().window_corner_radius;
    // dimmed while no folder is selected (painted colors don't fade with the ui)
    let fill = Color32::from_rgb(r, g, b);
    let fill = if ui.is_enabled() { fill } else { fill.gamma_multiply(0.3) };
    ui.painter().rect_filled(rect, radius, fill);
    let edge = if chosen {
        Some(Stroke::new(2.0, p.ink))
    } else if resp.hovered() {
        Some(Stroke::new(1.0, p.violet_light))
    } else {
        None
    };
    if let Some(edge) = edge {
        ui.painter().rect_stroke(rect, radius, edge, egui::StrokeKind::Outside);
    }
    resp.on_hover_text(crate::ui::widgets::color::format_hex([r, g, b, 255], false))
}

/// `AURORA_DEMO_INVENTORY=folder-colors|aurora-folder-colors`: colors on the
/// demo's folders, and the palette open on one of them.
pub fn demo(st: &mut InventoryUi, prefs: &mut InventoryPreferences) {
    prefs.folder_colors_enabled = true;
    for (folder, color) in [(8000, 0), (8200, 4), (8202, 7), (8203, 9), (8204, 2)] {
        set(prefs, &[Uuid::from_u128(folder)], Some(PRESETS[color]));
    }
    st.folder_color = Some(Picker::new(prefs, vec![Uuid::from_u128(8200)]));
}

/// The frames of the folder color demos (the palette follows the selection,
/// so each step selects its folder after the demo's own start-up selection):
/// - every mode: "A — Personal folder" selected at frame 600, before the
///   first capture (620);
/// - `aurora-folder-colors-behind`: the inventory widened (640) and brought
///   over the palette (700, a click on it), then "Custom color…" again on
///   "Right-click tests" (760). Capture 750 (palette covered), 820 (in front);
/// - `aurora-folder-colors-follow`: "Clothing" selected (700), then an item
///   (780). Capture 750 (the palette names Clothing, its pink outlined) and 830
///   (no folder: "Select a folder", the palette greyed);
/// - `folder-colors-menu`, `aurora-folder-colors-menu`: the folder's
///   right-click menu in place of the window, its "Folder color" sub-menu open
///   (600), then "Also color subfolders" on (700). Capture 660 and 760 (its
///   subfolders green as it is);
/// - `aurora-folder-colors-subfolders`: the tree open, "Also color
///   subfolders" on (700), purple picked (740). Capture 690 (off, its
///   count 3), 730 (the 3 subfolders green as their folder) and 780 (A — Personal folder and its 3 subfolders purple);
/// - `aurora-folder-colors-inherit`: "New folders take their parent's color"
///   on, a New Folder made in the green A — Personal folder (700) through the
///   menu's own change. Capture 820 (the new folder green).
///
/// The change a step makes, for the app to run as the menu's would be.
pub fn demo_frame(
    ctx: &egui::Context,
    inv: &Inventory,
    st: &mut InventoryUi,
    settings: &mut crate::settings::Settings,
    frame: u64,
) -> Option<InvAction> {
    let mode = std::env::var("AURORA_DEMO_INVENTORY").ok()?;
    if !mode.contains("folder-colors") {
        return None;
    }
    // as a click: the selection and its focused entry (the details card's)
    let select = |st: &mut InventoryUi, id: u128| {
        st.selection.clear();
        st.selection.insert(Uuid::from_u128(id));
        st.selected = Some(Uuid::from_u128(id));
    };
    match (mode.as_str(), frame) {
        ("folder-colors-menu" | "aurora-folder-colors-menu", 600) => {
            select(st, 8200);
            st.folder_color = None;
            st.menu_editor.demo_open = Some("folder-color");
            st.demo_menu = Some(Uuid::from_u128(8200));
        }
        ("folder-colors-menu" | "aurora-folder-colors-menu", 700) => {
            if let Some(picker) = &mut st.folder_color_menu.picker {
                settings.for_this_launch(|settings| picker.switch(inv, &mut settings.inventory.folder_colors, true));
            }
        }
        (_, 600) => select(st, 8200),
        ("aurora-folder-colors-behind", 640) => super::aurora::widen(ctx, "inventory"),
        ("aurora-folder-colors-behind", 700) => crate::ui::widgets::bring_floater_front(ctx, "inventory"),
        ("aurora-folder-colors-behind", 760) => {
            select(st, 8000);
            st.folder_color = Some(Picker::new(&settings.inventory, vec![Uuid::from_u128(8000)]));
        }
        ("aurora-folder-colors-follow", 700) => select(st, 8203),
        ("aurora-folder-colors-follow", 780) => select(st, 8100),
        ("aurora-folder-colors-subfolders", 610) => st.expand_all = Some(true),
        ("aurora-folder-colors-subfolders", 700) => {
            if let Some(picker) = &mut st.folder_color {
                settings.for_this_launch(|settings| picker.switch(inv, &mut settings.inventory.folder_colors, true));
            }
        }
        ("aurora-folder-colors-subfolders", 740) => {
            if let Some(picker) = &mut st.folder_color {
                settings.for_this_launch(|settings| {
                    picker.color(inv, &mut settings.inventory.folder_colors, Some(PRESETS[8]));
                });
            }
        }
        // the open tree is long: scroll to the colored ones (Body, the last)
        ("aurora-folder-colors-subfolders", 705) => st.reveal = Some(Uuid::from_u128(8204)),
        ("aurora-folder-colors-inherit", 610) => st.expand_all = Some(true),
        ("aurora-folder-colors-inherit", 700) => {
            let change = rules::create_folder(Uuid::from_u128(8200), crate::text_validation::default_name("common-new-folder")).ok()?;
            return Some(InvAction::Edit(change));
        }
        // New Folder sorts after Clothing, the folder before it
        ("aurora-folder-colors-inherit", 760) => st.reveal = Some(Uuid::from_u128(8203)),
        _ => {}
    }
    None
}

#[cfg(test)]
impl Submenu {
    /// The middle of preset `n` in the open sub-menu.
    pub(super) fn swatch(&self, n: usize) -> Option<egui::Pos2> {
        let (row, column) = ((n / PER_ROW) as f32, (n % PER_ROW) as f32);
        let first = self.swatches?.min + Vec2::new(menu::PAD, GAP) + Vec2::splat(SWATCH / 2.0);
        Some(first + Vec2::new(column, row) * (SWATCH + GAP))
    }
}

#[cfg(test)]
mod menu_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_apply_to_every_folder_and_restore_removes_them() {
        let mut prefs = InventoryPreferences::default();
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        set(&mut prefs, &[a, b], Some(PRESETS[0]));
        assert_eq!(shared(&prefs, &[a, b]), Some(PRESETS[0]));
        set(&mut prefs, &[b], Some([1, 2, 3]));
        assert_eq!(shared(&prefs, &[a, b]), None);
        set(&mut prefs, &[a, b], None);
        assert!(prefs.folder_colors.is_empty());
    }

    #[test]
    fn the_palette_follows_the_selection_and_takes_the_new_folders_color() {
        let mut prefs = InventoryPreferences::default();
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        set(&mut prefs, &[b], Some(PRESETS[9]));
        let mut picker = Picker::new(&prefs, vec![a]);
        picker.custom = [1, 2, 3, 255];
        picker.subfolders = true;
        picker.chosen = true;
        // same folders: the custom color being picked stays
        picker.retarget(&prefs, vec![a]);
        assert_eq!(picker.custom, [1, 2, 3, 255]);
        assert!(picker.subfolders);
        // another folder: it is the target, with its color
        picker.retarget(&prefs, vec![b]);
        assert_eq!(picker.ids, vec![b]);
        assert!(!picker.subfolders && !picker.chosen);
        assert_eq!(picker.custom, [0xD6, 0x40, 0x9F, 255]);
        // an uncolored one keeps the last swatch; no folder empties the target
        picker.retarget(&prefs, vec![c]);
        assert_eq!(picker.custom, [0xD6, 0x40, 0x9F, 255]);
        picker.retarget(&prefs, Vec::new());
        assert!(picker.ids.is_empty());
    }

    /// The demo's "A — Personal folder" (8200) holds Attachments, Clothing
    /// and Body (8202–8204).
    fn personal_tree() -> Inventory {
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        crate::world::inventory::demo::seed_view(&mut inv, Uuid::from_u128(2), false);
        inv
    }

    const PERSONAL: Uuid = Uuid::from_u128(8200);
    const ATTACHMENTS: Uuid = Uuid::from_u128(8202);
    const CLOTHING: Uuid = Uuid::from_u128(8203);
    const BODY: Uuid = Uuid::from_u128(8204);
    const RED: [u8; 3] = PRESETS[0];
    const BLUE: [u8; 3] = PRESETS[7];
    const PINK: [u8; 3] = PRESETS[9];

    fn colors<const N: usize>(given: [(Uuid, [u8; 3]); N]) -> Colors {
        given.into_iter().collect()
    }

    /// The picker of a new opening on these folders, as it is first drawn.
    fn opened(inv: &Inventory, given: &Colors, ids: &[Uuid]) -> Picker {
        let mut picker = Picker::of(given, ids.to_vec());
        picker.gather(inv, given);
        picker
    }

    #[test]
    fn subfolders_are_colored_only_with_the_switch_on() {
        let inv = personal_tree();
        let mut given = Colors::new();
        let mut picker = opened(&inv, &given, &[PERSONAL]);
        assert!(!picker.subfolders);
        assert_eq!(picker.below(), [ATTACHMENTS, CLOTHING, BODY].map(|id| (id, PERSONAL)));
        // off: the folder alone
        picker.color(&inv, &mut given, Some(RED));
        assert_eq!(given, colors([(PERSONAL, RED)]));
        // on: the folder and every folder below it; Restore default the same
        picker.switch(&inv, &mut given, true);
        picker.color(&inv, &mut given, Some(BLUE));
        assert_eq!(given.len(), 4);
        assert!(given.values().all(|color| *color == BLUE));
        picker.color(&inv, &mut given, None);
        assert!(given.is_empty());
        assert!(picker.subfolders, "the switch stays as it was put");
    }

    #[test]
    fn the_switch_acts_at_once_and_gives_back_what_was_there() {
        let inv = personal_tree();
        let before = colors([(PERSONAL, RED), (CLOTHING, PINK), (BODY, RED)]);
        let mut given = before.clone();
        let mut picker = opened(&inv, &given, &[PERSONAL]);
        assert!(!picker.subfolders, "one below has another color");
        for _ in 0..2 {
            picker.switch(&inv, &mut given, true);
            assert_eq!(given.len(), 4);
            assert!(given.values().all(|color| *color == RED));
            picker.switch(&inv, &mut given, false);
            assert_eq!(given, before);
        }
        // another color picked meanwhile: the folder keeps it, those below get
        // back what they had at the opening
        picker.switch(&inv, &mut given, true);
        picker.color(&inv, &mut given, Some(BLUE));
        assert!(given.values().all(|color| *color == BLUE));
        picker.switch(&inv, &mut given, false);
        assert_eq!(given, colors([(PERSONAL, BLUE), (CLOTHING, PINK), (BODY, RED)]));
    }

    #[test]
    fn without_a_color_the_switch_waits_for_one() {
        let inv = personal_tree();
        let before = colors([(CLOTHING, PINK)]);
        let mut given = before.clone();
        let mut picker = opened(&inv, &given, &[PERSONAL]);
        picker.switch(&inv, &mut given, true);
        assert!(picker.subfolders);
        assert_eq!(given, before, "nothing to give yet");
        picker.color(&inv, &mut given, Some(BLUE));
        assert_eq!(given.len(), 4);
        picker.switch(&inv, &mut given, false);
        assert_eq!(given, colors([(PERSONAL, BLUE), (CLOTHING, PINK)]));
    }

    #[test]
    fn an_opening_shows_whether_the_folders_below_have_their_folders_color() {
        let inv = personal_tree();
        let all = colors([(PERSONAL, RED), (ATTACHMENTS, RED), (CLOTHING, RED), (BODY, RED)]);
        let on = |given: &Colors, ids: &[Uuid]| opened(&inv, given, ids).subfolders;
        assert!(on(&all, &[PERSONAL]));
        for other in [None, Some(PINK)] {
            let mut given = all.clone();
            give(&mut given, BODY, other);
            assert!(!on(&given, &[PERSONAL]), "one below: {other:?}");
            give(&mut given, PERSONAL, other);
            assert!(!on(&given, &[PERSONAL]), "the folder too: {other:?}");
        }
        assert!(!on(&Colors::new(), &[PERSONAL]), "no color at all");
        assert!(!on(&all, &[CLOTHING]), "nothing below");
        assert!(on(&all, &[PERSONAL, CLOTHING]));
        assert!(!on(&all, &[]), "no folder");
        // opened on and turned off: the usual icon below, whatever happened
        // in between
        for picked in [None, Some(BLUE)] {
            let mut given = all.clone();
            let mut picker = opened(&inv, &given, &[PERSONAL]);
            if let Some(color) = picked {
                picker.color(&inv, &mut given, Some(color));
                assert!(given.values().all(|given| *given == color));
            }
            picker.switch(&inv, &mut given, false);
            assert_eq!(given, colors([(PERSONAL, picked.unwrap_or(RED))]));
        }
    }

    /// Clothing holds Shirts here: selected with the folder above it, it keeps
    /// its color and gives it to Shirts.
    #[test]
    fn the_nearest_selected_folder_above_gives_its_color() {
        let mut inv = personal_tree();
        let shirts = Uuid::from_u128(8298);
        let mut folder = inv.folders[&BODY].clone();
        folder.info.id = shirts;
        folder.info.parent = CLOTHING;
        folder.children.clear();
        inv.folders.insert(shirts, folder);
        inv.folders.get_mut(&CLOTHING).expect("Clothing").children.push(shirts);
        let before = colors([(PERSONAL, RED), (CLOTHING, PINK)]);
        for ids in [[PERSONAL, CLOTHING], [CLOTHING, PERSONAL]] {
            let mut given = before.clone();
            let mut picker = opened(&inv, &given, &ids);
            picker.switch(&inv, &mut given, true);
            let mut all = before.clone();
            all.extend([(shirts, PINK), (ATTACHMENTS, RED), (BODY, RED)]);
            assert_eq!(given, all, "{ids:?}");
            assert!(opened(&inv, &given, &ids).subfolders);
            picker.switch(&inv, &mut given, false);
            assert_eq!(given, before, "{ids:?}");
            // one of them has no color: only the other's folders get one, and
            // the next opening does not show the switch on
            give(&mut given, PERSONAL, None);
            let mut picker = opened(&inv, &given, &ids);
            picker.switch(&inv, &mut given, true);
            assert_eq!(given, colors([(CLOTHING, PINK), (shirts, PINK)]));
            assert!(!opened(&inv, &given, &ids).subfolders);
        }
    }

    /// Folders arriving while the picker is open (an inventory still loading)
    /// count in what an unused switch shows; one the user used stays as it is
    /// and gives them back their own color too.
    #[test]
    fn folders_that_arrive_meanwhile_are_taken_into_account() {
        let mut inv = personal_tree();
        let new = Uuid::from_u128(8299);
        let mut given = colors([(PERSONAL, RED), (ATTACHMENTS, RED), (CLOTHING, RED), (BODY, RED), (new, PINK)]);
        let mut unused = opened(&inv, &given, &[PERSONAL]);
        assert!(unused.subfolders);
        let before = colors([(PERSONAL, RED), (CLOTHING, BLUE), (new, PINK)]);
        let mut used_colors = before.clone();
        let mut used = opened(&inv, &used_colors, &[PERSONAL]);
        used.switch(&inv, &mut used_colors, true);
        let mut folder = inv.folders[&BODY].clone();
        folder.info.id = new;
        folder.info.parent = PERSONAL;
        folder.children.clear();
        inv.folders.insert(new, folder);
        inv.folders.get_mut(&PERSONAL).expect("the folder").children.push(new);
        inv.generation += 1;
        unused.gather(&inv, &given);
        assert!(!unused.subfolders, "the new one has its own color");
        unused.switch(&inv, &mut given, true);
        assert_eq!(given[&new], RED);
        unused.switch(&inv, &mut given, false);
        assert_eq!(given[&new], PINK);
        used.gather(&inv, &used_colors);
        assert!(used.subfolders);
        used.switch(&inv, &mut used_colors, false);
        assert_eq!(used_colors, before);
    }

    /// Puts a folder under PERSONAL, or takes it away.
    fn arrive(inv: &mut Inventory, id: Uuid) {
        let mut folder = inv.folders[&BODY].clone();
        folder.info.id = id;
        folder.info.parent = PERSONAL;
        folder.children.clear();
        inv.folders.insert(id, folder);
        inv.folders.get_mut(&PERSONAL).expect("the folder").children.push(id);
        inv.generation += 1;
    }

    fn leave(inv: &mut Inventory, id: Uuid) {
        inv.folders.remove(&id);
        inv.folders
            .get_mut(&PERSONAL)
            .expect("the folder")
            .children
            .retain(|child| *child != id);
        inv.generation += 1;
    }

    /// A folder that arrives with the switch on, in the very color it gives:
    /// that color is its own, saved before, and stays when the switch goes off.
    #[test]
    fn a_folder_that_arrives_in_the_switchs_color_keeps_it() {
        let new = Uuid::from_u128(8299);
        for picked in [None, Some(BLUE)] {
            let mut inv = personal_tree();
            let before = colors([(PERSONAL, RED), (CLOTHING, PINK), (new, RED)]);
            let mut given = before.clone();
            let mut picker = opened(&inv, &given, &[PERSONAL]);
            picker.switch(&inv, &mut given, true);
            arrive(&mut inv, new);
            picker.gather(&inv, &given);
            if let Some(color) = picked {
                picker.color(&inv, &mut given, Some(color));
                assert_eq!(given[&new], color);
            }
            picker.switch(&inv, &mut given, false);
            let mut expected = before.clone();
            give(&mut expected, PERSONAL, Some(picked.unwrap_or(RED)));
            assert_eq!(given, expected, "{picked:?}");
        }
    }

    /// One that was there, leaves and comes back has the color the switch gave
    /// it: what it goes back to is what it had at the opening.
    #[test]
    fn a_folder_that_comes_back_does_not_keep_the_switchs_color() {
        for own in [None, Some(PINK)] {
            let mut inv = personal_tree();
            let mut before = colors([(PERSONAL, RED)]);
            give(&mut before, BODY, own);
            let mut given = before.clone();
            let mut picker = opened(&inv, &given, &[PERSONAL]);
            picker.switch(&inv, &mut given, true);
            leave(&mut inv, BODY);
            picker.gather(&inv, &given);
            assert_eq!(picker.below().len(), 2);
            let mut full = personal_tree();
            full.generation = inv.generation + 1;
            picker.gather(&full, &given);
            assert_eq!(picker.below().len(), 3);
            picker.switch(&full, &mut given, false);
            assert_eq!(given, before, "{own:?}");
        }
    }

    #[test]
    fn a_looping_tree_gives_each_folder_once() {
        let mut inv = personal_tree();
        // a corrupt tree: Body lists its own ancestor as a child
        inv.folders.get_mut(&BODY).expect("Body").children.push(PERSONAL);
        let below = descendants(&inv, &[PERSONAL]);
        assert_eq!(below, [ATTACHMENTS, CLOTHING, BODY].map(|id| (id, PERSONAL)));
        // a selected folder under another selected one is a target, not below:
        // the two selected and the two others, each colored once
        assert_eq!(
            descendants(&inv, &[PERSONAL, CLOTHING]),
            [(ATTACHMENTS, PERSONAL), (BODY, PERSONAL)]
        );
        let mut given = Colors::new();
        let mut picker = opened(&inv, &given, &[PERSONAL, CLOTHING]);
        picker.switch(&inv, &mut given, true);
        let mut reach = picker.colored_by_a_click(&inv, &given);
        reach.sort_unstable();
        reach.dedup();
        assert_eq!(reach.len(), picker.colored_by_a_click(&inv, &given).len(), "no folder twice");
        assert_eq!(reach.len(), 4);
    }

    fn made(id: u128, parent: u128) -> aurora_net::inventory::InvFolder {
        aurora_net::inventory::InvFolder {
            id: Uuid::from_u128(id),
            parent: Uuid::from_u128(parent),
            ..Default::default()
        }
    }

    #[test]
    fn new_folders_take_their_parents_color_only_with_the_switch_on() {
        let mut prefs = InventoryPreferences::default();
        assert!(!prefs.folder_colors_inherit, "off by default");
        set(&mut prefs, &[Uuid::from_u128(1)], Some(PRESETS[4]));
        let created = [made(10, 1), made(11, 10), made(12, 99)];
        // off: nothing given
        assert!(!inherit(&mut prefs, &created));
        assert_eq!(prefs.folder_colors.len(), 1);
        // on: the new folder, and the one made inside it in the same change
        // (parents first); a folder under an uncolored parent stays plain
        prefs.folder_colors_inherit = true;
        assert!(inherit(&mut prefs, &created));
        assert_eq!(prefs.folder_colors.get(&Uuid::from_u128(10)), Some(&PRESETS[4]));
        assert_eq!(prefs.folder_colors.get(&Uuid::from_u128(11)), Some(&PRESETS[4]));
        assert!(!prefs.folder_colors.contains_key(&Uuid::from_u128(12)));
        // a folder that already has a color keeps it
        set(&mut prefs, &[Uuid::from_u128(13)], Some(PRESETS[0]));
        assert!(!inherit(&mut prefs, &[made(13, 1)]));
        assert_eq!(prefs.folder_colors.get(&Uuid::from_u128(13)), Some(&PRESETS[0]));
        // the colors off: nothing given either
        prefs.folder_colors_enabled = false;
        assert!(!inherit(&mut prefs, &[made(14, 1)]));
    }

    #[test]
    fn only_colored_folders_change_and_turning_colors_off_restores_every_icon() {
        let mut prefs = InventoryPreferences::default();
        let id = Uuid::from_u128(1);
        set(&mut prefs, &[id], Some([10, 20, 30]));
        assert_eq!(tint(&prefs, id), Some(Color32::from_rgb(10, 20, 30)));
        assert_eq!(tint(&prefs, Uuid::from_u128(2)), None);
        prefs.folder_colors_enabled = false;
        assert_eq!(tint(&prefs, id), None);
    }

    /// The palette keeps its size, its privacy note inside, with a folder
    /// selected and with none (the greyed palette and its hint).
    #[test]
    fn the_palette_keeps_its_size() {
        let ui_id = Uuid::from_u128(77);
        for selected in [Some(8200u128), None] {
            crate::ui::widgets::steady_tests::assert_window_steady(
                &format!("inventory_folder_color_{ui_id}"),
                &[Vec2::new(220.0, 150.0)],
                aurora_i18n::tr!("inventory-folder-color-private"),
                || {
                    let mut inv = Inventory::default();
                    crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
                    let mut prefs = InventoryPreferences::default();
                    let mut st = InventoryUi {
                        ui_id,
                        ..Default::default()
                    };
                    demo(&mut st, &mut prefs);
                    st.selection.clear();
                    st.selection.extend(selected.map(Uuid::from_u128));
                    (inv, st, prefs)
                },
                |(inv, st, prefs), ctx, p| show(ctx, p, inv, st, prefs),
            );
        }
    }

    #[test]
    fn colors_survive_a_save_and_old_settings_load_with_colors_on_and_none_set() {
        let old: InventoryPreferences = serde_json::from_str("{}").expect("empty settings");
        assert!(old.folder_colors_enabled && old.folder_colors.is_empty());
        let mut prefs = InventoryPreferences {
            folder_colors_enabled: false,
            ..Default::default()
        };
        set(&mut prefs, &[Uuid::from_u128(7)], Some(PRESETS[3]));
        let loaded: InventoryPreferences = serde_json::from_str(&serde_json::to_string(&prefs).expect("serialize")).expect("deserialize");
        assert_eq!(loaded, prefs);
    }
}
