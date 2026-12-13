//! The keyboard in the texture and material picker's list (`keys`): a click
//! in the list takes the keyboard from the world, and the arrows choose rows
//! as clicks do.

use super::tests::PickerUi;
use super::*;

const AGENT: Uuid = Uuid::from_u128(0xa9e7);

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn asset(n: u128) -> Uuid {
    Uuid::from_u128(n + 1000)
}

/// Inventory › Other (closed) › Delta, and Textures › Alpha, Bravo, Charlie.
/// `bravo_mask` is what the owner may do with Bravo.
fn world(materials: bool, bravo_mask: u32) -> World {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.agent_id = AGENT;
    world.inventory.owner = AGENT;
    world.inventory.root = id(1);
    world.inventory.created_folders(
        [(1, 0, "Inventory"), (2, 1, "Textures"), (3, 1, "Other")]
            .into_iter()
            .map(|(folder, parent, name)| aurora_net::inventory::InvFolder {
                id: id(folder),
                parent: id(parent),
                name: name.into(),
                type_default: -1,
                ..Default::default()
            })
            .collect(),
    );
    for folder in world.inventory.folders.values_mut() {
        folder.state = crate::world::inventory::FetchState::Fetched;
    }
    world.inventory.add_items(
        [(100, 2, "Alpha"), (101, 2, "Bravo"), (102, 2, "Charlie"), (103, 3, "Delta")]
            .into_iter()
            .map(|(item, parent, name)| aurora_net::inventory::InvItem {
                id: id(item),
                asset_id: asset(item),
                parent: id(parent),
                owner: AGENT,
                inv_type: if materials { INV_MATERIAL } else { INV_TEXTURE },
                asset_type: if materials { 57 } else { 0 },
                name: name.into(),
                base_mask: actions::FULL,
                owner_mask: if item == 101 { bravo_mask } else { actions::FULL },
                ..Default::default()
            })
            .collect(),
    );
    world
}

struct Bench {
    picker: TexturePicker,
    world: World,
    /// What the picker applied, in order.
    applied: Vec<Uuid>,
}

impl Bench {
    /// The picker open on Alpha, drawn until it settles.
    fn new(ui: &mut PickerUi, materials: bool, bravo_mask: u32) -> Self {
        let mut bench = Self {
            picker: TexturePicker::default(),
            world: world(materials, bravo_mask),
            applied: Vec::new(),
        };
        if materials {
            bench.picker.open_materials("Material", asset(100));
        } else {
            bench.picker.open("Texture", asset(100));
        }
        ui.settle(|ctx, p| bench.draw(ctx, p));
        bench
    }

    fn draw(&mut self, ctx: &egui::Context, p: &Palette) {
        if let Some(value) = self.picker.show_live(ctx, p, &mut self.world, &HashMap::new()) {
            self.applied.push(value);
        }
    }

    fn click(&mut self, ui: &mut PickerUi, label: &str) {
        ui.click(label, |ctx, p| self.draw(ctx, p));
        ui.settle(|ctx, p| self.draw(ctx, p));
    }

    fn key(&mut self, ui: &mut PickerUi, key: egui::Key) {
        ui.frame(
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            |ctx, p| self.draw(ctx, p),
        );
        ui.settle(|ctx, p| self.draw(ctx, p));
    }

    fn rows(&self) -> Vec<Uuid> {
        self.picker.tree.state.rows.iter().map(|row| row.id).collect()
    }
}

/// The world moves the avatar with the arrows unless egui has the keyboard
/// (`App::update_move_input`'s `typing`).
fn world_has_the_keys(ui: &PickerUi) -> bool {
    !ui.ctx().egui_wants_keyboard_input()
}

#[test]
fn a_click_in_the_list_takes_the_keyboard_and_the_arrows_choose_rows() {
    for materials in [false, true] {
        let mut ui = PickerUi::new();
        let mut bench = Bench::new(&mut ui, materials, actions::FULL);
        assert_eq!(bench.rows(), [1, 3, 2, 100, 101, 102].map(id));
        assert!(world_has_the_keys(&ui), "opening the picker takes no key from the world");

        bench.click(&mut ui, "Bravo");
        assert!(!world_has_the_keys(&ui), "the arrows would still move the avatar");
        assert_eq!(bench.picker.selected_item, Some(id(101)));
        assert_eq!(bench.applied, [asset(101)]);

        // Down and Up choose the next rows, each applied as its click is.
        bench.key(&mut ui, egui::Key::ArrowDown);
        assert_eq!(bench.picker.selected_item, Some(id(102)));
        assert_eq!(bench.picker.shown(), Some(asset(102)));
        assert_eq!(bench.applied, [asset(101), asset(102)]);
        bench.key(&mut ui, egui::Key::ArrowDown);
        assert_eq!(bench.picker.selected_item, Some(id(102)), "the last row holds");
        bench.key(&mut ui, egui::Key::ArrowUp);
        bench.key(&mut ui, egui::Key::ArrowUp);
        assert_eq!(bench.picker.selected_item, Some(id(100)));
        assert_eq!(bench.applied, [asset(101), asset(102), asset(101), asset(100)]);
        assert!(!world_has_the_keys(&ui), "the list keeps the keyboard from one key to the next");
    }
}

#[test]
fn the_arrows_go_through_folders_without_choosing_them() {
    let mut ui = PickerUi::new();
    let mut bench = Bench::new(&mut ui, false, actions::FULL);
    bench.click(&mut ui, "Bravo");
    let applied = bench.applied.clone();

    // Left from an item: its folder takes the keyboard, the choice stays.
    bench.key(&mut ui, egui::Key::ArrowLeft);
    assert_eq!(bench.picker.key_folder, Some((false, id(2))));
    assert_eq!(bench.picker.selected_item, Some(id(101)));
    // Left again closes it, Right opens it again.
    bench.key(&mut ui, egui::Key::ArrowLeft);
    assert_eq!(bench.rows(), [1, 3, 2].map(id));
    bench.key(&mut ui, egui::Key::ArrowRight);
    assert_eq!(bench.rows(), [1, 3, 2, 100, 101, 102].map(id));

    // Up to the closed folder above, opened with Right; Down takes its item.
    bench.key(&mut ui, egui::Key::ArrowUp);
    assert_eq!(bench.picker.key_folder, Some((false, id(3))));
    bench.key(&mut ui, egui::Key::ArrowRight);
    assert_eq!(bench.rows(), [1, 3, 103, 2, 100, 101, 102].map(id));
    assert_eq!(bench.applied, applied, "a folder row applies nothing");
    bench.key(&mut ui, egui::Key::ArrowDown);
    assert_eq!(bench.picker.selected_item, Some(id(103)));
    assert_eq!(bench.picker.key_folder, None);
    assert_eq!(bench.applied.last(), Some(&asset(103)));

    // Left from a closed folder goes to its parent, and holds at the top.
    bench.key(&mut ui, egui::Key::ArrowLeft);
    bench.key(&mut ui, egui::Key::ArrowLeft);
    bench.key(&mut ui, egui::Key::ArrowLeft);
    assert_eq!(bench.picker.key_folder, Some((false, id(1))));
    assert_eq!(bench.rows(), [1, 3, 2, 100, 101, 102].map(id), "Other closed on the way");
}

#[test]
fn up_from_the_top_row_gives_the_filter_the_keyboard_and_down_gives_it_back() {
    let mut ui = PickerUi::new();
    let mut bench = Bench::new(&mut ui, false, actions::FULL);
    let (field, _) = ui
        .ctx()
        .data(|data| data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique("picker_search_field")))
        .expect("the filter field");
    bench.click(&mut ui, aurora_i18n::tr!("common-my-inventory"));
    bench.key(&mut ui, egui::Key::ArrowRight);
    assert_eq!(bench.picker.key_folder, Some((false, id(1))));
    assert_eq!(
        bench.rows(),
        [1, 3, 2, 100, 101, 102].map(id),
        "the click closed it, Right opened it"
    );

    bench.key(&mut ui, egui::Key::ArrowUp);
    assert_eq!(ui.ctx().memory(|m| m.focused()), Some(field));
    assert!(ui.ctx().text_edit_focused());

    // Down in the field: back to the row the keyboard was on.
    bench.key(&mut ui, egui::Key::ArrowDown);
    assert!(!ui.ctx().text_edit_focused());
    assert!(!world_has_the_keys(&ui));
    assert_eq!(bench.picker.key_folder, Some((false, id(1))));
    bench.key(&mut ui, egui::Key::ArrowDown);
    assert_eq!(bench.picker.key_folder, Some((false, id(3))));
    assert!(bench.applied.is_empty(), "only folders so far");
}

#[test]
fn enter_in_the_filter_gives_the_list_the_keyboard() {
    let mut ui = PickerUi::new();
    let mut bench = Bench::new(&mut ui, false, actions::FULL);
    let (field, _) = ui
        .ctx()
        .data(|data| data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique("picker_search_field")))
        .expect("the filter field");
    ui.ctx().memory_mut(|m| m.request_focus(field));
    ui.frame(vec![egui::Event::Text("char".into())], |ctx, p| bench.draw(ctx, p));
    ui.settle(|ctx, p| bench.draw(ctx, p));
    assert_eq!(bench.rows(), [1, 2, 102].map(id));

    bench.key(&mut ui, egui::Key::Enter);
    assert!(!ui.ctx().text_edit_focused());
    assert!(!world_has_the_keys(&ui), "Enter left the keys to the world");
    assert_eq!(
        bench.picker.selected_item,
        Some(id(100)),
        "Alpha is not listed, and still the choice"
    );
    assert_eq!(
        bench.picker.key_folder,
        Some((false, id(1))),
        "with no row of its own, the first one"
    );
    bench.key(&mut ui, egui::Key::ArrowDown);
    bench.key(&mut ui, egui::Key::ArrowDown);
    assert_eq!(bench.picker.selected_item, Some(id(102)));
    assert_eq!(bench.applied, [asset(102)]);
}

#[test]
fn the_arrows_step_over_a_greyed_out_texture() {
    let mut ui = PickerUi::new();
    // Bravo cannot be transferred: a control that needs copy and transfer
    // lists it greyed out.
    let mut bench = Bench::new(&mut ui, false, actions::COPY | actions::MODIFY);
    bench.picker.required_permissions = actions::COPY | actions::TRANSFER;
    ui.settle(|ctx, p| bench.draw(ctx, p));
    bench.click(&mut ui, "Charlie");
    bench.key(&mut ui, egui::Key::ArrowUp);
    assert_eq!(bench.picker.selected_item, Some(id(100)), "Bravo is never chosen");
    bench.key(&mut ui, egui::Key::ArrowDown);
    assert_eq!(bench.picker.selected_item, Some(id(102)));
    assert_eq!(bench.applied, [asset(102), asset(100), asset(102)]);
}

#[test]
fn the_local_tab_takes_the_arrows_too() {
    let mut ui = PickerUi::new();
    let mut bench = Bench::new(&mut ui, false, actions::FULL);
    let files = [(id(2000), "Local one"), (id(2001), "Local two")];
    for (order, (file, name)) in files.into_iter().enumerate() {
        bench.world.local_assets.insert(file, (name.into(), false));
        bench.world.local_asset_order.insert(file, order);
    }
    bench.picker.allow_local = true;
    bench.picker.source = 1;
    ui.ctx()
        .data_mut(|data| data.insert_persisted(egui::Id::unique("texture_picker_local_newest"), false));
    ui.settle(|ctx, p| bench.draw(ctx, p));

    bench.click(&mut ui, "Local one");
    assert!(!world_has_the_keys(&ui));
    assert_eq!(bench.picker.shown(), Some(id(2000)));
    bench.key(&mut ui, egui::Key::ArrowDown);
    assert_eq!(bench.picker.shown(), Some(id(2001)));
    assert_eq!(bench.applied, [id(2000), id(2001)]);
    // Left: the "Local files" header, then it closes.
    bench.key(&mut ui, egui::Key::ArrowLeft);
    assert_eq!(bench.picker.key_folder, Some((true, Uuid::nil())));
    assert!(bench.picker.local_open[0]);
    bench.key(&mut ui, egui::Key::ArrowLeft);
    assert!(!bench.picker.local_open[0]);
    bench.key(&mut ui, egui::Key::ArrowRight);
    assert!(bench.picker.local_open[0]);
    assert_eq!(bench.picker.shown(), Some(id(2001)), "the header chooses nothing");
}

#[test]
fn the_list_follows_the_keyboard_and_the_scrolling_keys_leave_the_choice() {
    let mut ui = PickerUi::new();
    let mut bench = Bench::new(&mut ui, false, actions::FULL);
    bench.world.inventory.add_items(
        (0..200)
            .map(|i| aurora_net::inventory::InvItem {
                id: id(5000 + i),
                asset_id: asset(5000 + i),
                parent: id(2),
                owner: AGENT,
                inv_type: INV_TEXTURE,
                name: format!("Echo {i:03}"),
                base_mask: actions::FULL,
                owner_mask: actions::FULL,
                ..Default::default()
            })
            .collect(),
    );
    ui.settle(|ctx, p| bench.draw(ctx, p));
    bench.click(&mut ui, "Bravo");
    let selected_row = |ui: &PickerUi| {
        ui.ctx()
            .data(|data| data.get_temp::<(egui::Rect, egui::Rect)>(egui::Id::unique("picker_selected_row")))
    };

    // End and Home scroll the list; the choice stays where it was.
    bench.key(&mut ui, egui::Key::End);
    assert!(bench.picker.key_view.offset > 1000.0, "{:?}", bench.picker.key_view);
    assert_eq!(bench.picker.selected_item, Some(id(101)));
    assert!(selected_row(&ui).is_none(), "the chosen row is far above the view");
    bench.key(&mut ui, egui::Key::PageUp);
    let page = bench.picker.key_view;
    assert!(page.offset < page.content - page.height - 1.0, "{page:?}");
    bench.key(&mut ui, egui::Key::Home);
    assert_eq!(bench.picker.key_view.offset, 0.0);
    assert_eq!(bench.applied, [asset(101)], "scrolling applies nothing");

    // Each arrow keeps the row it chooses in view.
    for _ in 0..60 {
        bench.key(&mut ui, egui::Key::ArrowDown);
        let (row, clip) = selected_row(&ui).expect("the chosen row is drawn");
        assert!(clip.contains(row.center()), "{row:?} outside {clip:?}");
    }
    assert!(bench.picker.key_view.offset > 0.0, "the list scrolled after the keyboard");
    assert!(!world_has_the_keys(&ui));
}

#[test]
fn the_list_stays_in_place_while_the_chosen_texture_loads() {
    let mut ui = PickerUi::new();
    let mut bench = Bench::new(&mut ui, false, actions::FULL);
    let field = |ui: &PickerUi| {
        ui.ctx()
            .data(|data| data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique("picker_search_field")))
            .expect("the filter field")
            .1
    };
    // Alpha's image is not there yet: "…" stands for its size.
    let loading = field(&ui);
    assert!(ui.has("…") && !ui.has("64 × 32"));
    // Loaded: its size shows, and nothing below the preview moved.
    let image = egui::ColorImage::filled([64, 32], egui::Color32::GRAY); // theme-guard: content — a test image
    let images = HashMap::from([(asset(100), ui.ctx().load_texture("alpha", image, Default::default()))]);
    ui.settle(|ctx, p| {
        bench.picker.show_live(ctx, p, &mut bench.world, &images);
    });
    assert!(ui.has("64 × 32") && !ui.has("…"));
    assert_eq!(field(&ui), loading);
    // The next choice loads in turn: still in place.
    bench.click(&mut ui, "Bravo");
    assert!(ui.has("…") && !ui.has("64 × 32"));
    assert_eq!(field(&ui), loading);
}

#[test]
fn the_list_stays_in_place_while_the_chosen_material_s_preview_is_made() {
    let mut ui = PickerUi::new();
    let mut bench = Bench::new(&mut ui, true, actions::FULL);
    let field = |ui: &PickerUi| {
        ui.ctx()
            .data(|data| data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique("picker_search_field")))
            .expect("the filter field")
            .1
    };
    // Alpha's sphere is not made yet.
    assert!(bench.picker.material_model.is_none());
    let waiting = field(&ui);
    assert!(!ui.has("…"), "a material has no size to wait for");
    let avatars = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
    let mut scene = crate::scene::Scene::new(std::env::temp_dir(), avatars);
    scene.materials.insert(asset(100), aurora_assets::PbrMaterial::default());
    // the preview job runs on this thread: the model is there on the next
    // poll, whatever the load of the machine
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ready = (0..3).any(|_| {
        bench.picker.prepare_material_preview(ui.ctx(), &mut scene);
        bench.picker.material_model.is_some()
    });
    assert!(ready, "material preview not built");
    ui.settle(|ctx, p| bench.draw(ctx, p));
    assert_eq!(field(&ui), waiting, "the sphere takes the place its frame had");
}
