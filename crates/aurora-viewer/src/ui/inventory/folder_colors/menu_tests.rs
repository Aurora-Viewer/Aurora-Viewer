//! The "Folder color" sub-menu, used with the pointer in the real menu.

use super::super::menu_layout::{Direction, Group, HIDDEN, Kind, TEXT, children, icon_zone};
use super::super::{context, context_catalog};
use super::*;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect};

const PERSONAL: Uuid = Uuid::from_u128(8200);
const ATTACHMENTS: Uuid = Uuid::from_u128(8202);
const CLOTHING: Uuid = Uuid::from_u128(8203);
const BODY: Uuid = Uuid::from_u128(8204);
const ITEM: Uuid = Uuid::from_u128(8100);
const GREEN: usize = 4;

/// The menu of `on` for the selection, drawn frame by frame.
struct Bench {
    ctx: egui::Context,
    inv: Inventory,
    st: InventoryUi,
    prefs: InventoryPreferences,
    on: Uuid,
    open: bool,
    /// The menu is in an inventory window outside the viewer's.
    outside: bool,
    /// The size of the window the menu is in.
    screen: Vec2,
    /// The texts shown, where they are.
    texts: Vec<(String, Pos2)>,
}

impl Bench {
    fn new(selection: &[Uuid]) -> Self {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        crate::world::inventory::demo::seed_view(&mut inv, Uuid::from_u128(2), false);
        let mut st = InventoryUi::default();
        st.selection.extend(selection);
        st.selected = selection.first().copied();
        Self {
            ctx,
            inv,
            st,
            prefs: InventoryPreferences::default(),
            on: selection[0],
            open: true,
            outside: false,
            // tall: the menu lists every command while it is arranged
            screen: Vec2::new(1200.0, 4000.0),
            texts: Vec::new(),
        }
    }

    fn body(&mut self, ctx: &egui::Context) {
        let p = crate::theme::Theme::default().palette();
        let mut open = self.open;
        menu::popup_at(
            ctx,
            egui::Id::unique("folder_color_menu_test"),
            Pos2::new(60.0, 20.0),
            &mut open,
            &p,
            |ui| {
                context::show(
                    ui,
                    &p,
                    &self.inv,
                    self.on,
                    &mut self.st,
                    &mut self.prefs,
                    &Facts::default(),
                    &mut Vec::new(),
                )
            },
        );
        self.open = open;
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.st.folder_color_menu.swatches = None;
        self.st.folder_color_menu.switch = None;
        let screen = Rect::from_min_size(Pos2::ZERO, self.screen);
        let input = egui::RawInput {
            screen_rect: Some(screen),
            focused: true,
            events,
            ..Default::default()
        };
        let ctx = self.ctx.clone();
        let output = if self.outside {
            // the pass of the window outside, as `outside.rs` runs it: inside
            // the viewer's, with the window's own events
            type Pass = (Option<egui::RawInput>, Option<egui::FullOutput>);
            let pass = std::rc::Rc::new(std::cell::RefCell::new((Some(input), None) as Pass));
            let for_pass = pass.clone();
            egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
                let egui::ImmediateViewport {
                    ids, mut viewport_ui_cb, ..
                } = viewport;
                let raw = for_pass.borrow_mut().0.take().unwrap_or_default();
                let info = egui::ViewportInfo {
                    parent: Some(ids.parent),
                    inner_rect: raw.screen_rect,
                    focused: Some(raw.focused),
                    ..Default::default()
                };
                let raw = egui::RawInput {
                    viewport_id: ids.this,
                    viewports: std::iter::once((ids.this, info)).collect(),
                    ..raw
                };
                let out = ctx.run_ui(raw, |ui| viewport_ui_cb(ui));
                for_pass.borrow_mut().1 = Some(out);
            });
            let viewer = egui::RawInput {
                screen_rect: Some(screen),
                focused: false,
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(viewer, |ui| {
                ui.ctx().show_viewport_immediate(
                    egui::ViewportId::from_hash_of("folder color menu outside"),
                    egui::ViewportBuilder::default(),
                    |ui, _| self.body(ui.ctx()),
                );
                self.finish(ui.ctx());
            }));
            pass.borrow_mut().1.take().expect("the pass outside ran")
        } else {
            ctx.run_ui(input, |ui| {
                self.body(ui.ctx());
                self.finish(ui.ctx());
            })
        };
        self.texts.clear();
        for clipped in crate::ui::login::test_output(output).shapes {
            let mut texts = Vec::new();
            collect(&clipped.shape, &mut texts);
            self.texts
                .extend(texts.into_iter().filter(|(_, pos)| clipped.clip_rect.contains(*pos)));
        }
    }

    /// A few frames of the palette window alone.
    fn window(&mut self) {
        let p = crate::theme::Theme::default().palette();
        for _ in 0..3 {
            let output = self.ctx.run_ui(egui::RawInput::default(), |ui| {
                super::show(ui.ctx(), &p, &self.inv, &mut self.st, &mut self.prefs);
            });
            crate::ui::login::test_output(output);
        }
    }

    fn finish(&mut self, ctx: &egui::Context) {
        self.st.menu_editor.finish_inventory_frame(ctx, &mut self.prefs.context_menus);
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.frame(Vec::new());
        }
    }

    fn hover(&mut self, pos: Pos2) {
        for _ in 0..30 {
            self.frame(vec![Event::PointerMoved(pos)]);
        }
    }

    /// A click, without the frames that follow it.
    fn press_and_release(&mut self, pos: Pos2) {
        for pressed in [true, false] {
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
    }

    fn click(&mut self, pos: Pos2) {
        self.press_and_release(pos);
        self.settle();
    }

    fn entry(&self) -> Option<Rect> {
        self.st.menu_editor.rect("folder-color")
    }

    /// The menu open again, the pointer on "Folder color".
    fn opened(&mut self) -> &mut Self {
        self.open = true;
        self.settle();
        let entry = self.entry().expect("the menu has Folder color").center();
        self.hover(entry);
        assert!(self.shown(), "hovering the entry opens the sub-menu");
        self
    }

    fn shown(&self) -> bool {
        self.st.folder_color_menu.swatches.is_some()
    }

    fn click_swatch(&mut self, n: usize) {
        let pos = self.st.folder_color_menu.swatch(n).expect("the sub-menu is open");
        self.click(pos);
    }

    fn click_switch(&mut self) {
        let rect = self.st.folder_color_menu.switch.expect("the sub-menu is open");
        self.click(rect.left_center() + Vec2::new(12.0, 0.0));
    }

    fn click_text(&mut self, text: &str) {
        let pos = self
            .texts
            .iter()
            .find(|(shown, _)| shown == text)
            .unwrap_or_else(|| panic!("{text:?} is not shown"))
            .1;
        self.click(pos);
    }

    fn on(&self) -> bool {
        self.st.folder_color_menu.picker.as_ref().expect("the sub-menu is open").subfolders
    }

    fn colored(&self) -> Vec<Uuid> {
        self.prefs.folder_colors.keys().copied().collect()
    }

    fn profile(&mut self) -> &mut super::super::menu_layout::Profile {
        let scope = context_catalog::scope(&self.inv, self.on);
        self.prefs.context_menus.profiles.entry(scope).or_default()
    }
}

fn collect(shape: &egui::Shape, into: &mut Vec<(String, Pos2)>) {
    match shape {
        egui::Shape::Text(text) => into.push((text.galley.text().to_owned(), text.pos + text.galley.size() / 2.0)),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, into)),
        _ => {}
    }
}

fn restore() -> &'static str {
    aurora_i18n::tr!("inventory-folder-color-restore")
}

#[test]
fn a_color_goes_to_the_folder_alone_and_closes_the_menu() {
    let mut b = Bench::new(&[PERSONAL]);
    b.opened().click_swatch(GREEN);
    assert_eq!(b.colored(), [PERSONAL]);
    assert_eq!(b.prefs.folder_colors[&PERSONAL], PRESETS[GREEN]);
    assert!(!b.open, "a color closes the menu, as every command does");
    assert!(b.st.folder_color.is_none(), "without the palette window");
    // the last swatch of the second row
    b.opened().click_swatch(PRESETS.len() - 1);
    assert_eq!(b.prefs.folder_colors[&PERSONAL], PRESETS[PRESETS.len() - 1]);
}

#[test]
fn several_folders_are_colored_and_an_item_among_them_is_not() {
    let mut b = Bench::new(&[CLOTHING, BODY, ITEM]);
    b.opened().click_swatch(GREEN);
    assert_eq!(b.colored(), [CLOTHING, BODY]);
}

/// Without a color the switch waits for one; the next opening shows it on, as
/// the folders below then have their folder's color.
#[test]
fn the_switch_leaves_the_menu_open_and_shows_what_is_there() {
    let mut b = Bench::new(&[PERSONAL]);
    b.opened();
    assert!(!b.on());
    let count = aurora_i18n::tr!("inventory-folder-color-subfolders", count = 3);
    assert!(b.texts.iter().any(|(text, _)| *text == count), "the switch says how many");
    b.click_switch();
    assert!(b.open && b.shown() && b.on(), "the switch leaves the sub-menu open");
    assert!(b.colored().is_empty(), "there is no color to give yet");
    b.click_swatch(GREEN);
    assert_eq!(b.colored(), [PERSONAL, ATTACHMENTS, CLOTHING, BODY]);
    b.opened();
    assert!(b.on(), "all of them have it");
    // off: the folder keeps its color, those below get their usual icon
    b.click_switch();
    assert!(b.open && b.shown() && !b.on());
    assert_eq!(b.colored(), [PERSONAL]);
    b.open = false;
    b.settle();
    b.opened();
    assert!(!b.on());
}

/// The folder's color goes down at once and comes back up as it was, also
/// when the pointer passed over another entry in between; closed, the menu
/// forgets what was there.
#[test]
fn the_switch_colors_the_folders_below_at_once_and_gives_theirs_back() {
    let mut b = Bench::new(&[PERSONAL]);
    set(&mut b.prefs, &[PERSONAL], Some(PRESETS[GREEN]));
    set(&mut b.prefs, &[CLOTHING], Some(PRESETS[0]));
    let before = b.prefs.folder_colors.clone();
    b.opened();
    assert!(!b.on());
    b.click_switch();
    assert!(b.open && b.shown());
    assert_eq!(b.colored(), [PERSONAL, ATTACHMENTS, CLOTHING, BODY]);
    assert!(b.prefs.folder_colors.values().all(|color| *color == PRESETS[GREEN]));
    b.click_switch();
    assert_eq!(b.prefs.folder_colors, before);
    b.click_switch();
    let other = b.st.menu_editor.rect("rename").expect("Rename").center();
    b.hover(other);
    assert!(b.open && !b.shown());
    b.opened();
    assert!(b.on());
    b.click_switch();
    assert_eq!(b.prefs.folder_colors, before, "the menu was open all along");
    // closed in between
    b.click_switch();
    b.open = false;
    b.settle();
    b.opened();
    assert!(b.on());
    b.click_switch();
    assert_eq!(b.colored(), [PERSONAL]);
}

/// A color closes the menu for good: opened again in the very next frame, as
/// when the frames are long, it knows no more than after a pause.
#[test]
fn a_menu_opened_again_right_after_a_color_starts_afresh() {
    for pause in [0, 4] {
        let mut b = Bench::new(&[PERSONAL]);
        set(&mut b.prefs, &[PERSONAL], Some(PRESETS[GREEN]));
        set(&mut b.prefs, &[CLOTHING], Some(PRESETS[0]));
        b.opened().click_switch();
        let pos = b.st.folder_color_menu.swatch(7).expect("the sub-menu is open");
        b.press_and_release(pos);
        assert!(!b.open, "a color closes the menu");
        assert_eq!(b.colored(), [PERSONAL, ATTACHMENTS, CLOTHING, BODY]);
        for _ in 0..pause {
            b.frame(Vec::new());
        }
        b.opened();
        assert!(b.on(), "all of them have it");
        b.click_switch();
        assert_eq!(b.colored(), [PERSONAL], "the usual icons below, {pause} frames later");
    }
}

#[test]
fn each_selected_folder_gives_its_own_color() {
    let shirts = Uuid::from_u128(8298);
    let mut b = Bench::new(&[CLOTHING, PERSONAL]);
    let mut folder = b.inv.folders[&BODY].clone();
    folder.info.id = shirts;
    folder.info.parent = CLOTHING;
    folder.children.clear();
    b.inv.folders.insert(shirts, folder);
    b.inv.folders.get_mut(&CLOTHING).expect("Clothing").children.push(shirts);
    set(&mut b.prefs, &[PERSONAL], Some(PRESETS[GREEN]));
    set(&mut b.prefs, &[CLOTHING], Some(PRESETS[0]));
    b.opened().click_switch();
    let color = |id| b.prefs.folder_colors.get(&id).copied();
    assert_eq!(color(PERSONAL), Some(PRESETS[GREEN]));
    assert_eq!([ATTACHMENTS, BODY].map(color), [Some(PRESETS[GREEN]); 2]);
    assert_eq!([CLOTHING, shirts].map(color), [Some(PRESETS[0]); 2]);
}

/// The folders below can be thousands: gathered at the opening, and again
/// only as the inventory changed.
#[test]
fn the_folders_below_are_gathered_once_while_the_submenu_is_open() {
    let gathered = |b: &Bench| b.st.folder_color_menu.picker.as_ref().map(|picker| picker.gathered);
    let shows = |b: &Bench, count: usize| {
        let label = aurora_i18n::tr!("inventory-folder-color-subfolders", count = count);
        b.texts.iter().any(|(text, _)| *text == label)
    };
    let mut b = Bench::new(&[PERSONAL]);
    b.opened();
    b.click_switch();
    b.settle();
    assert!(b.shown() && b.on() && shows(&b, 3));
    assert_eq!(gathered(&b), Some(1), "many frames, one count");
    // a folder arrives
    let new = Uuid::from_u128(8299);
    let mut folder = b.inv.folders[&BODY].clone();
    folder.info.id = new;
    folder.info.parent = PERSONAL;
    folder.children.clear();
    b.inv.folders.insert(new, folder);
    b.inv.folders.get_mut(&PERSONAL).expect("the folder").children.push(new);
    b.inv.generation += 1;
    b.settle();
    assert!(b.shown() && b.on() && shows(&b, 4));
    assert_eq!(gathered(&b), Some(2));
    // closed: nothing is kept
    b.open = false;
    b.settle();
    b.window();
    assert_eq!(gathered(&b), None);
}

#[test]
fn the_switch_is_greyed_without_subfolders() {
    let mut b = Bench::new(&[CLOTHING]);
    b.opened().click_switch();
    assert!(b.shown() && !b.on());
}

#[test]
fn restore_default_is_greyed_until_what_it_reaches_has_a_color() {
    let mut b = Bench::new(&[PERSONAL]);
    b.opened().click_text(restore());
    assert!(b.open, "greyed: the click does nothing");
    // a subfolder's color counts only with the switch on
    set(&mut b.prefs, &[BODY], Some(PRESETS[0]));
    b.click_text(restore());
    assert_eq!(b.colored(), [BODY]);
    b.click_switch();
    b.click_text(restore());
    assert!(b.colored().is_empty() && !b.open);
    // off: the folder's own color alone
    set(&mut b.prefs, &[PERSONAL, BODY], Some(PRESETS[0]));
    b.opened().click_text(restore());
    assert_eq!(b.colored(), [BODY]);
}

#[test]
fn custom_color_opens_the_palette_window_on_the_folders() {
    let mut b = Bench::new(&[CLOTHING, BODY, ITEM]);
    b.opened().click_text(aurora_i18n::tr!("ui-minimap-custom-marker"));
    assert!(!b.open);
    assert_eq!(b.st.folder_color.as_ref().expect("the window").ids, [CLOTHING, BODY]);
    assert!(b.colored().is_empty());
}

/// Without a color yet, the switch turned on in the sub-menu stays on in the
/// window: a color picked there goes where a preset of the sub-menu would.
#[test]
fn custom_color_takes_the_switch_to_the_palette_window() {
    let custom = aurora_i18n::tr!("ui-minimap-custom-marker");
    let mut b = Bench::new(&[PERSONAL]);
    // on, then not used: a window still open from the last time follows too
    for on in [true, false] {
        b.opened();
        if on {
            b.click_switch();
        }
        b.click_text(custom);
        assert!(!b.open, "{on}");
        b.window();
        let window = b.st.folder_color.as_mut().expect("the window");
        assert_eq!(window.subfolders, on);
        let reach = window.colored_by_a_click(&b.inv, &b.prefs.folder_colors);
        assert_eq!(reach.len(), if on { 4 } else { 1 });
        assert!(b.colored().is_empty(), "{on}: opening it colors nothing");
    }
}

/// The window shows what is there, also when a menu changes it meanwhile.
#[test]
fn the_palette_window_shows_whether_the_folders_below_have_the_color() {
    let custom = aurora_i18n::tr!("ui-minimap-custom-marker");
    let mut b = Bench::new(&[PERSONAL]);
    set(&mut b.prefs, &[PERSONAL], Some(PRESETS[GREEN]));
    b.opened().click_text(custom);
    b.window();
    let on = |b: &Bench| b.st.folder_color.as_ref().expect("the window").subfolders;
    assert!(!on(&b));
    // the menu's switch, the window open
    b.opened().click_switch();
    b.window();
    assert!(on(&b));
    b.opened().click_text(custom);
    b.window();
    assert!(on(&b));
    let gathered = b.st.folder_color.as_ref().expect("the window").gathered;
    assert_eq!(gathered, 1, "many frames, one count");
    // another folder's color says nothing about these
    set(&mut b.prefs, &[ITEM], Some(PRESETS[0]));
    b.window();
    assert_eq!(b.st.folder_color.as_ref().expect("the window").gathered, gathered);
    // turned off there: the usual icon, since they had the color as it opened
    let window = b.st.folder_color.as_mut().expect("the window");
    window.switch(&b.inv, &mut b.prefs.folder_colors, false);
    b.prefs.folder_colors.remove(&ITEM);
    assert_eq!(b.colored(), [PERSONAL]);
}

/// A right click in the Aurora inventory's folder column selects nothing: the
/// window colors the folder of its menu, as the presets beside it do, then
/// follows the selection.
#[test]
fn custom_color_stays_on_a_folder_that_is_not_selected() {
    let custom = aurora_i18n::tr!("ui-minimap-custom-marker");
    for selected in [Some(CLOTHING), None] {
        let mut b = Bench::new(&[PERSONAL]);
        b.st.selection.clear();
        b.st.selection.extend(selected);
        b.st.selected = selected;
        b.opened();
        b.click_switch();
        b.click_text(custom);
        b.window();
        let window = b.st.folder_color.as_ref().expect("the window");
        assert_eq!(window.ids, [PERSONAL], "{selected:?}");
        assert!(window.subfolders, "{selected:?}");
        b.st.selection.clear();
        b.st.selection.insert(BODY);
        b.window();
        let window = b.st.folder_color.as_ref().expect("the window");
        assert_eq!(window.ids, [BODY], "{selected:?}: it follows the selection");
        assert!(!window.subfolders, "{selected:?}");
    }
}

#[test]
fn the_menu_has_no_folder_color_in_the_trash_on_an_item_or_with_the_colors_off() {
    let has = |b: &Bench| {
        context_catalog::build(&b.inv, b.on, &b.st, &b.prefs, &Facts::default())
            .entries
            .iter()
            .any(|entry| entry.id == "folder-color")
    };
    let mut b = Bench::new(&[PERSONAL]);
    assert!(has(&b));
    b.prefs.folder_colors_enabled = false;
    assert!(!has(&b), "colors off");
    b.prefs.folder_colors_enabled = true;
    let trash = b
        .inv
        .folders
        .values()
        .find(|folder| folder.info.type_default == 14)
        .expect("the demo's Trash")
        .info
        .id;
    b.inv.folders.get_mut(&PERSONAL).expect("the folder").info.parent = trash;
    assert!(!has(&b), "a folder in the Trash");
    assert!(!has(&Bench::new(&[ITEM])), "an item");
}

/// The saved arrangements know the entry by its id: moved to an icon bar,
/// into a group opening downwards or one opening at its side, it opens the
/// same sub-menu.
#[test]
fn a_rearranged_entry_opens_the_same_submenu() {
    for outside in [false, true] {
        for place in ["bar", "down", "side"] {
            let mut b = Bench::new(&[PERSONAL]);
            b.outside = outside;
            b.ctx.set_embed_viewports(!outside);
            let layout = &mut b.profile().layout;
            if place == "bar" {
                layout.placements.insert("folder-color".into(), "top".into());
                layout.slots.entry("top".into()).or_default().insert("folder-color".into(), 7);
            } else {
                layout.groups.insert(
                    "custom:test".into(),
                    Group {
                        name: "Test".into(),
                        direction: if place == "down" {
                            Direction::Vertical
                        } else {
                            Direction::Horizontal
                        },
                        keep_empty: false,
                    },
                );
                layout.placements.insert("folder-color".into(), children("custom:test"));
            }
            b.settle();
            if place == "down" {
                b.profile().open.insert("custom:test".into(), true);
                b.settle();
            } else if place == "side" {
                let group = b.st.menu_editor.rect("custom:test").expect("the group").center();
                b.hover(group);
            }
            let entry = b.entry().unwrap_or_else(|| panic!("{place}, outside={outside}: no entry")).center();
            b.hover(entry);
            if place == "bar" {
                assert!(!b.shown(), "an icon opens on a click, never on hover");
                b.click(entry);
            }
            assert!(b.shown(), "{place}, outside={outside}: not open");
            b.click_switch();
            assert!(b.shown() && b.on(), "{place}, outside={outside}: the switch closed it");
            b.click_swatch(GREEN);
            assert_eq!(b.colored().len(), 4, "{place}, outside={outside}");
            assert!(!b.open, "{place}, outside={outside}");
        }
    }
}

/// In a window outside the viewer a menu scrolls past the height it was
/// measured at: the sub-menu, shown taller than measured, got a scroll bar
/// over "Custom color…", with room left in the window.
#[test]
fn the_submenu_shows_all_it_has_in_a_small_window_outside() {
    let custom = aurora_i18n::tr!("ui-minimap-custom-marker");
    let mut b = Bench::new(&[PERSONAL]);
    b.outside = true;
    b.ctx.set_embed_viewports(false);
    b.screen = Vec2::new(550.0, 710.0);
    b.opened();
    let line = b.st.folder_color_menu.switch.expect("the switch").height();
    assert!(line < 25.0, "the switch's label is on one line: {line}");
    for text in [restore(), custom] {
        assert!(b.texts.iter().any(|(shown, _)| shown == text), "{text:?} is not shown");
    }
    // narrower than the label in any language: it goes onto more lines, never
    // past the edge
    b = Bench::new(&[PERSONAL]);
    b.outside = true;
    b.ctx.set_embed_viewports(false);
    b.screen = Vec2::new(140.0, 710.0);
    b.opened();
    let switch = b.st.folder_color_menu.switch.expect("the switch");
    assert!(switch.right() <= b.screen.x, "past the edge: {switch:?}");
    assert!(switch.height() > 25.0, "on more lines: {switch:?}");
}

/// While the menu is arranged the entry moves as a command does, and opens
/// nothing.
#[test]
fn arranging_the_menu_moves_the_entry_without_opening_it() {
    let mut b = Bench::new(&[PERSONAL]);
    b.profile().locked = false;
    b.settle();
    let entry = b.entry().expect("the entry").center();
    b.hover(entry);
    assert!(b.open && !b.shown(), "hovering opens nothing");
    b.click(entry);
    assert!(b.open, "the click is inside the menu");
    assert!(!b.shown(), "a click opens nothing");
    assert!(!b.profile().locked);
    let live = context_catalog::build(&b.inv, b.on, &b.st, &b.prefs, &Facts::default()).entries;
    let editing = context_catalog::editing_entries(&live, &Facts::default());
    let find = |entries: &[super::super::menu_layout::Entry]| {
        let entry = entries.iter().find(|entry| entry.id == "folder-color").expect("the entry");
        (entry.kind.clone(), entry.zone.clone(), entry.enabled)
    };
    assert!(matches!(find(&live).0, Kind::Panel(index) if index != usize::MAX));
    assert_eq!(find(&editing), find(&live), "the editor shows the live entry");
    let layout = &mut b.profile().layout;
    for zone in [icon_zone("bar:top"), HIDDEN.into(), TEXT.into()] {
        assert!(layout.move_entry(&editing, "folder-color", &zone, None, None), "to {zone}");
        assert!(
            layout.resolve(&editing)[&zone].iter().any(|entry| entry.id == "folder-color"),
            "in {zone}"
        );
    }
    // a group made around it, as around a command
    assert!(layout.create_group(&editing, "Mine", Direction::Horizontal, Some("folder-color")));
}
