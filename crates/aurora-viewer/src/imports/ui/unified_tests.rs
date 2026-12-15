use super::*;

#[test]
fn file_picker_closes_with_its_import_floater_and_reopening_keeps_existing_drafts() {
    for owner in [Choice::Bulk, Choice::Texture, Choice::Local] {
        let mut f = Fixture::new();
        if owner != Choice::Bulk {
            f.imports.open = false;
            f.imports.open_type_window(&f.ctx, owner);
        }
        f.settle();
        let cancellation = crate::imports::file_picker::Cancellation::default();
        f.imports.pending_files = Some(Uuid::new_v4());
        f.imports.pending_file_choice = Some(owner);
        f.imports.pending_picker = Some(crate::imports::file_picker::Pending {
            owner: Some(owner),
            cancellation: cancellation.clone(),
        });
        widgets::close_floater(&f.ctx, owner.window_id());
        f.frame(Vec::new());
        assert!(!f.imports.window_open(owner));
        assert!(cancellation.cancelled());
        assert!(f.imports.pending_files.is_none());
        assert_eq!(f.imports.entries.len(), 2);
        f.imports.open_type_window(&f.ctx, owner);
        let output = f.settle();
        assert!(f.imports.window_open(owner));
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("import-loading"))));
        let pos = text_position(&output, aurora_i18n::tr!("import-choose-files")) + egui::vec2(5.0, 5.0);
        let mut actions = Vec::new();
        for pressed in [true, false] {
            actions.extend(
                f.frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ])
                .1,
            );
        }
        assert!(
            actions.iter().any(|action| matches!(action, Action::Files | Action::Choose(_))),
            "Add files must be enabled after reopening"
        );
    }
}

struct Fixture {
    ctx: egui::Context,
    theme: crate::theme::Theme,
    world: crate::world::World,
    imports: Imports,
    prefs: Preferences,
}

impl Fixture {
    fn new() -> Self {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let mesh = Entry::new(
            "first mesh.dae".into(),
            Ok(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture()))),
            Default::default(),
        );
        let texture = Entry::new(
            "second texture.png".into(),
            Ok(Source::Texture(crate::imports::tests::image(2048, 1024))),
            Default::default(),
        );
        Self {
            ctx,
            theme,
            world: crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load())),
            imports: Imports {
                open: true,
                entries: vec![mesh, texture],
                ..Default::default()
            },
            prefs: Default::default(),
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Vec<Action>) {
        let mut actions = Vec::new();
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1440.0, 1000.0))),
                events,
                ..Default::default()
            },
            |ui| {
                actions = show(
                    ui.ctx(),
                    &self.theme.palette(),
                    &mut self.imports,
                    &mut self.prefs,
                    &self.world,
                    &Default::default(),
                );
            },
        );
        output.textures_delta.clear();
        (output, actions)
    }

    fn settle(&mut self) -> egui::FullOutput {
        for _ in 0..5 {
            self.frame(Vec::new());
        }
        self.frame(Vec::new()).0
    }

    fn click_row(&mut self, id: Uuid) {
        let rect = self
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("import_queue_row", id))))
            .expect("queue row");
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(rect.center()),
                egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    }
}

fn has_text(output: &egui::FullOutput, label: &str) -> bool {
    output
        .shapes
        .iter()
        .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label))
}

fn text_position(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
    output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos),
            _ => None,
        })
        .unwrap_or_else(|| panic!("visible {label}"))
}

#[test]
fn import_queue_drag_reveals_names_and_remembers_each_window_without_changing_selection() {
    for window in [Choice::Bulk, Choice::Material] {
        let mut f = Fixture::new();
        f.imports.entries = ["Laundry SPP (CABINETS 1001)", "Laundry SPP (CABINETS 1002)"]
            .into_iter()
            .map(|name| {
                let mut entry = Entry::new(
                    "laundry.glb".into(),
                    Ok(Source::Material {
                        value: PbrMaterial::default(),
                        images: Box::new([None, None, None, None]),
                    }),
                    Default::default(),
                );
                entry.name = name.into();
                entry
            })
            .collect();
        if window != Choice::Bulk {
            f.imports.open = false;
            f.imports.open_type_window(&f.ctx, window);
        }
        f.settle();
        let window_id = egui::Id::unique(window.window_id());
        let key = window_id.with("queue_width");
        let row_key = egui::Id::unique(("import_queue_row", f.imports.entries[0].id));
        let row = |f: &Fixture| f.ctx.data(|data| data.get_temp::<egui::Rect>(row_key)).expect("queue row");
        let handle = |f: &Fixture| {
            f.ctx
                .data(|data| data.get_temp::<egui::Rect>(key.with("handle")))
                .expect("queue resize handle")
        };
        let initial_row = row(&f);
        let initial_window = f.ctx.memory(|memory| memory.area_rect(window_id)).unwrap();
        let active = f.imports.active_ids().collect::<Vec<_>>();
        let from = handle(&f).center();
        let to = from + Vec2::new(140.0, 0.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        f.frame(vec![egui::Event::PointerMoved(from)]);
        f.frame(vec![button(from, true)]);
        f.frame(vec![egui::Event::PointerMoved(to)]);
        let (_, actions) = f.frame(vec![button(to, false)]);
        f.settle();
        assert!((row(&f).width() - initial_row.width() - 140.0).abs() < 1.0);
        let full_name = f.ctx.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(
                    f.imports.entries[0].name.clone(),
                    egui::FontId::proportional(14.0),
                    f.theme.palette().ink,
                )
                .size()
                .x
        });
        assert!(row(&f).width() > full_name + 16.0, "the full material name fits");
        assert_eq!(f.imports.active_ids().collect::<Vec<_>>(), active);
        assert!(f.imports.entries.iter().all(|entry| entry.selected));
        assert!(
            !actions
                .iter()
                .any(|action| matches!(action, Action::Start | Action::StartFor(_) | Action::Remove(_)))
        );
        let after_window = f.ctx.memory(|memory| memory.area_rect(window_id)).unwrap();
        assert!(
            (after_window.size() - initial_window.size()).length() < 1.0,
            "only the columns resize"
        );
        let saved_width = f.ctx.data_mut(|data| data.get_persisted::<f32>(key)).expect("saved width");
        let other = egui::Id::unique(Choice::Texture.window_id()).with("queue_width");
        assert!(f.ctx.data_mut(|data| data.get_persisted::<f32>(other)).is_none());
        let saved = ron::to_string(&f.ctx.memory(|memory| memory.clone())).expect("saved layout");
        // layout::restore preserves the current theme/options around the memory.
        let options = f.ctx.options(|options| options.clone());
        f.ctx.memory_mut(|memory| *memory = ron::from_str(&saved).expect("restored layout"));
        f.ctx.options_mut(|current| *current = options);
        f.settle();
        assert_eq!(f.ctx.data_mut(|data| data.get_persisted::<f32>(key)), Some(saved_width));
        assert!(
            (row(&f).width() - initial_row.width() - 140.0).abs() < 1.0,
            "{window:?}: restored row {:?}, initial {initial_row:?}, saved {saved_width}",
            row(&f)
        );
        let reset = handle(&f).center();
        for _ in 0..2 {
            f.frame(vec![egui::Event::PointerMoved(reset), button(reset, true)]);
            f.frame(vec![button(reset, false)]);
        }
        f.settle();
        assert!(
            f.ctx.data_mut(|data| data.get_persisted::<f32>(key)).is_none(),
            "double-click resets the width"
        );
        assert!((row(&f).width() - initial_row.width()).abs() < 1.0);
    }
}

#[test]
fn unified_import_selects_the_first_entry_and_pins_destinations_above_the_existing_mesh_inspector() {
    let mut f = Fixture::new();
    let first = f.imports.entries[0].id;
    let output = f.settle();
    assert_eq!(f.imports.active, Some(first));
    assert!(
        text_position(&output, aurora_i18n::tr!("import-use-default-folders")).y
            < text_position(&output, aurora_i18n::tr!("common-name")).y
    );
    text_position(&output, aurora_i18n::tr!("import-mesh-section-physics"));
    text_position(&output, aurora_i18n::tr!("import-queue"));
    assert!(f.ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW))).is_some());
    assert!(f.ctx.memory(|m| m.area_rect(egui::Id::unique("import_launcher"))).is_none());
}

#[test]
fn unified_import_queue_clicks_switch_panels_without_changing_mesh_options_or_window_identity() {
    let mut f = Fixture::new();
    let mesh = f.imports.entries[0].id;
    let texture = f.imports.entries[1].id;
    f.settle();
    f.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("mesh_section", mesh)), 1usize));
    let before = f
        .ctx
        .data_mut(|d| d.get_persisted::<Vec2>(egui::Id::unique(WINDOW).with("expanded_size")))
        .unwrap();
    f.imports.tab = Tab::Folder;
    f.settle();
    f.click_row(texture);
    let output = f.settle();
    assert_eq!(f.imports.active, Some(texture));
    assert_eq!(f.imports.tab, Tab::Batch);
    text_position(&output, aurora_i18n::tr!("import-image-size-limit"));
    assert!(
        !output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == aurora_i18n::tr!("import-mesh-section-physics")))
    );
    f.imports.tab = Tab::Permissions;
    f.settle();
    f.click_row(mesh);
    assert_eq!(f.imports.tab, Tab::Batch);
    let output = f.settle();
    text_position(&output, aurora_i18n::tr!("import-mesh-section-physics"));
    f.imports.tab = Tab::Folder;
    f.settle();
    f.click_row(mesh);
    assert_eq!(f.imports.tab, Tab::Batch, "clicking the already active item also opens Files");
    assert_eq!(
        f.ctx.data(|d| d.get_temp::<usize>(egui::Id::unique(("mesh_section", mesh)))),
        Some(1)
    );
    assert_eq!(
        f.ctx
            .data_mut(|d| d.get_persisted::<Vec2>(egui::Id::unique(WINDOW).with("expanded_size"))),
        Some(before)
    );
}

#[test]
fn unified_import_filters_keep_upload_selection_and_reconcile_the_visible_active_entry() {
    let mut f = Fixture::new();
    f.imports.entries[0].name = "Zulu mesh".into();
    f.imports.entries[1].name = "Alpha texture".into();
    f.settle();
    f.imports.type_filters[4] = false;
    f.imports.reconcile_active();
    assert_eq!(f.imports.visible_indices(), vec![1]);
    assert_eq!(f.imports.active, Some(f.imports.entries[1].id));
    assert!(f.imports.entries.iter().all(|e| e.selected));
    assert!(f.imports.entries.iter().all(|e| Choice::Bulk.accepts(e)));
    f.imports.type_filters[4] = true;
    f.imports.reconcile_active();
    assert_eq!(f.imports.visible_indices(), vec![0, 1]);
}

#[test]
fn unified_import_shortcut_opens_one_window_without_opening_a_native_picker() {
    let mut f = Fixture::new();
    f.imports.open = false;
    f.imports.toggle_window(&f.ctx);
    assert!(f.imports.open);
    let (_, actions) = f.frame(Vec::new());
    assert!(!actions.iter().any(|a| matches!(a, Action::Files)));
    let mut windows = std::collections::HashSet::new();
    for choice in [
        Choice::Texture,
        Choice::Sound,
        Choice::Animation,
        Choice::Material,
        Choice::Mesh,
        Choice::Bulk,
        Choice::Local,
    ] {
        assert!(windows.insert(choice.window_id()), "each type has independent geometry");
    }
    assert_eq!(Choice::Bulk.window_id(), WINDOW);
    f.imports.toggle_window(&f.ctx);
    assert!(!f.imports.open);
}

/// A type's window, as the import menu opens it (the quick import bar's
/// buttons are the toolbar's now: `ui::toolbar::floating`).
fn open_type(f: &mut Fixture, choice: Choice) {
    f.settle();
    f.imports.open_type_window(&f.ctx, choice);
    f.settle();
}

/// Import (Build › Import, its shortcut, the toolbar's "Import") opens the
/// import window and leaves the import floating block as it is: the quick
/// import bar it could open is that block now (human request, 2026-11-25).
#[test]
fn import_opens_the_window_and_leaves_the_import_block_alone() {
    let mut f = Fixture::new();
    let ids: Vec<_> = f.imports.entries.iter().map(|e| e.id).collect();
    f.imports.open = false;
    f.imports.toggle_import(&f.ctx, false);
    let (_, actions) = f.frame(Vec::new());
    assert!(f.imports.open);
    assert!(!f.imports.launcher_open);
    assert!(actions.is_empty());
    f.imports.toggle_bar(&f.ctx);
    f.imports.toggle_import(&f.ctx, false);
    assert!(f.imports.launcher_open && !f.imports.open);
    assert_eq!(f.imports.entries.iter().map(|e| e.id).collect::<Vec<_>>(), ids);
}

#[test]
fn type_windows_reuse_their_typed_drafts() {
    let mut f = Fixture::new();
    f.imports.open = false;
    f.imports.launcher_open = true;
    let mesh = f.imports.entries[0].id;
    open_type(&mut f, Choice::Mesh);
    assert!(!f.imports.open);
    assert!(f.imports.window_open(Choice::Mesh));
    f.imports.with_window(Choice::Mesh, |imports| {
        assert_eq!(imports.active, Some(mesh));
        assert_eq!(imports.visible_indices(), vec![0]);
    });
    assert!(f.imports.entries.iter().all(|e| e.selected));
    for choice in [Choice::Sound, Choice::Animation, Choice::Material, Choice::Local] {
        open_type(&mut f, choice);
        assert!(!f.imports.open);
        assert!(f.imports.window_open(choice));
        assert!(f.imports.launcher_open);
    }
    open_type(&mut f, Choice::Texture);
    let texture = f.imports.entries[1].id;
    f.imports.with_window(Choice::Texture, |imports| {
        assert_eq!(imports.active, Some(texture));
        assert_eq!(imports.visible_indices(), vec![1]);
    });
    assert!(f.imports.window_open(Choice::Mesh) && f.imports.window_open(Choice::Texture));
    f.settle();
    let mesh_rect = f
        .ctx
        .memory(|memory| memory.area_rect(egui::Id::unique(Choice::Mesh.window_id())))
        .unwrap();
    let texture_rect = f
        .ctx
        .memory(|memory| memory.area_rect(egui::Id::unique(Choice::Texture.window_id())))
        .unwrap();
    assert_ne!(mesh_rect, texture_rect);
    assert!(f.imports.open_folder_import(&f.ctx));
    assert!(f.imports.open);
    assert_eq!(f.imports.visible_indices(), vec![0, 1]);
    assert_eq!(f.imports.entries.len(), 2);
}

#[test]
fn import_icon_bar_escape_keeps_drafts_while_loading() {
    let mut f = Fixture::new();
    f.imports.open = false;
    f.imports.launcher_open = true;
    f.imports.pending_files = Some(Uuid::new_v4());
    f.settle();
    assert!(!f.imports.open);
    f.frame(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(!f.imports.launcher_open);
    assert_eq!(f.imports.entries.len(), 2);
    assert!(f.imports.pending_files.is_some());
}

#[test]
fn type_queue_actions_wrap_between_buttons_with_large_text_instead_of_breaking_their_labels() {
    let mut f = Fixture::new();
    f.theme.apply(&f.ctx, 1.5);
    f.imports.open = false;
    f.imports.open_type_window(&f.ctx, Choice::Texture);
    let output = f.settle();
    for label in [aurora_i18n::tr!("import-reload"), aurora_i18n::tr!("common-remove")] {
        let text = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some(text),
                _ => None,
            })
            .expect("queue action label");
        assert_eq!(text.galley.rows.len(), 1, "{label} stays on one line");
    }
}

#[test]
fn type_window_confirmation_keeps_its_price_and_action_when_another_type_is_opened() {
    let mut f = Fixture::new();
    f.world.inventory.root = Uuid::from_u128(1);
    f.world.inventory.created_folders(vec![aurora_net::inventory::InvFolder {
        id: f.world.inventory.root,
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    f.world.balance = Some(1000);
    f.imports.demo_started = true;
    f.imports.open = false;
    f.imports.launcher_open = true;
    open_type(&mut f, Choice::Texture);
    let (rect, clip, enabled) = f.ctx.data(|data| {
        data.get_temp::<(egui::Rect, egui::Rect, bool)>(egui::Id::unique("import_upload_action"))
            .expect("type upload action")
    });
    assert!(
        enabled && clip.contains_rect(rect),
        "an unquoted mesh cannot block the texture window"
    );
    let click = |f: &mut Fixture, rect: egui::Rect| {
        let mut actions = Vec::new();
        for pressed in [true, false] {
            actions.extend(
                f.frame(vec![
                    egui::Event::PointerMoved(rect.center()),
                    egui::Event::PointerButton {
                        pos: rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ])
                .1,
            );
        }
        actions
    };
    assert!(click(&mut f, rect).is_empty());
    assert!(f.imports.confirm);
    assert_eq!(f.imports.confirm_choice, Some(Choice::Texture));
    assert_eq!(f.imports.choice, Choice::Bulk);
    f.imports.open_type_window(&f.ctx, Choice::Mesh);
    f.settle();
    let rect = f.ctx.data(|data| {
        data.get_temp::<egui::Rect>(egui::Id::unique("import_confirm_upload"))
            .expect("confirmation stays above the type windows")
    });
    let actions = click(&mut f, rect);
    assert!(matches!(actions.as_slice(), [Action::StartFor(Choice::Texture)]));
    assert!(!f.imports.confirm && f.imports.confirm_choice.is_none());
    assert!(f.imports.window_open(Choice::Mesh) && f.imports.window_open(Choice::Texture));
}

#[test]
fn advanced_sound_piece_count_matches_the_selected_sounds_and_the_price() {
    let mut f = Fixture::new();
    let source = Source::Sound(Arc::new(Sound {
        source_channels: 1,
        source_bits: Some(16),
        mono: vec![0.0; 3 * 44100],
    }));
    let mut track = Entry::new("track.wav".into(), Ok(source.clone()), Default::default());
    track.sound.options.segment = Some(1.0);
    let tone = Entry::new("tone.wav".into(), Ok(source.clone()), Default::default());
    let mut skipped = Entry::new("skipped.wav".into(), Ok(source), Default::default());
    skipped.selected = false;
    f.imports.entries = vec![track, tone, skipped];
    f.imports.demo_started = true;
    f.imports.open = false;
    f.imports.confirm = true;
    f.imports.confirm_choice = Some(Choice::Sound);
    let output = f.settle();
    for label in [
        aurora_i18n::tr!("import-confirm-price", cost = 40),
        aurora_i18n::tr!("import-confirm-sound-pieces", count = 4),
    ] {
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)),
            "missing label: {label}"
        );
    }
}

#[test]
fn confirmation_mentions_shared_textures_only_when_the_selected_type_actually_reuses_them() {
    let mut f = Fixture::new();
    let map = LocalImage {
        path: None,
        key: Uuid::new_v4(),
        name: "Shared".into(),
        pixels: crate::imports::tests::image(4, 4),
        asset: None,
        empty_alpha: false,
    };
    let material = Source::Material {
        value: PbrMaterial::default(),
        // base colour and emissive: both colour, one upload (a normal map of
        // the same picture is another, lossless and coded as a normal map)
        images: Box::new([Some(map.clone()), None, None, Some(map)]),
    };
    f.imports.entries = vec![
        Entry::new(
            "tone.wav".into(),
            Ok(Source::Sound(Arc::new(Sound {
                source_channels: 1,
                source_bits: Some(16),
                mono: vec![0.0; 44100],
            }))),
            Default::default(),
        ),
        Entry::new("shared.gltf".into(), Ok(material), Default::default()),
    ];
    f.imports.demo_started = true;
    f.imports.open = false;
    f.imports.confirm = true;
    for (choice, selected, shared) in [
        (Choice::Sound, true, false),
        (Choice::Material, true, true),
        (Choice::Material, false, false),
    ] {
        f.imports.confirm_choice = Some(choice);
        f.imports.entries[1].selected = selected;
        let output = f.settle();
        assert_eq!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("import-confirm-shared-textures"))), shared);
    }
}

#[test]
fn unified_import_add_files_requests_the_picker_only_after_an_explicit_click() {
    let mut f = Fixture::new();
    let output = f.settle();
    let pos = text_position(&output, aurora_i18n::tr!("import-choose-files")) + egui::vec2(5.0, 5.0);
    for pressed in [true, false] {
        let (_, actions) = f.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        assert_eq!(
            actions.iter().filter(|action| matches!(action, Action::Files)).count(),
            usize::from(!pressed)
        );
    }
    assert!(!f.frame(Vec::new()).1.iter().any(|action| matches!(action, Action::Files)));
}

#[test]
fn unified_import_keeps_its_size_when_the_queue_empties_and_a_receipt_appears() {
    let mut f = Fixture::new();
    f.settle();
    let size = f.ctx.memory(|memory| memory.area_rect(egui::Id::unique(WINDOW))).unwrap().size();
    f.imports.entries.clear();
    f.imports.spent = 51;
    f.prefs.show_payment = true;
    for _ in 0..120 {
        f.frame(Vec::new());
        assert_eq!(
            f.ctx.memory(|memory| memory.area_rect(egui::Id::unique(WINDOW))).unwrap().size(),
            size,
            "retiring the last upload and displaying its receipt retain the window geometry"
        );
    }
}

#[test]
fn clearing_the_queue_removes_hidden_and_unchecked_drafts_without_removing_local_previews() {
    fn click_clear(f: &mut Fixture) -> Vec<Uuid> {
        f.settle();
        let pos = f
            .ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique("import_queue_clear")))
            .expect("queue trash icon")
            .center();
        let mut removed = Vec::new();
        for pressed in [true, false] {
            let (_, actions) = f.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            removed.extend(actions.into_iter().filter_map(|action| match action {
                Action::Remove(id) => Some(id),
                _ => None,
            }));
        }
        removed
    }

    let mut f = Fixture::new();
    let ids: Vec<_> = f.imports.entries.iter().map(|entry| entry.id).collect();
    f.imports.entries[0].selected = false;
    f.imports.type_filters[0] = false;
    let mut local = Entry::new(
        "local.png".into(),
        Ok(Source::Texture(crate::imports::tests::image(4, 4))),
        Default::default(),
    );
    local.local = true;
    f.imports.entries.push(local);
    assert_eq!(
        click_clear(&mut f),
        ids,
        "clear the whole upload queue, including filtered and unchecked entries"
    );

    f.imports.pending_files = Some(Uuid::new_v4());
    assert!(click_clear(&mut f).is_empty(), "wait for the file loader before clearing the queue");
    f.imports.pending_files = None;
    f.imports.entries.retain(|entry| entry.local);
    assert!(click_clear(&mut f).is_empty(), "an empty upload queue cannot remove local previews");
}

#[test]
fn upload_tabs_embed_folders_and_permissions_and_preserve_the_active_mesh() {
    let mut f = Fixture::new();
    f.settle();
    let mesh = f.imports.entries[0].id;
    f.ctx
        .data_mut(|data| data.insert_temp(egui::Id::unique(("mesh_section", mesh)), 1usize));
    let size = f.ctx.memory(|memory| memory.area_rect(egui::Id::unique(WINDOW))).unwrap().size();
    for (label, tab, body) in [
        (
            aurora_i18n::tr!("import-tab-permissions"),
            Tab::Permissions,
            aurora_i18n::tr!("import-show-payment"),
        ),
        (
            aurora_i18n::tr!("import-tab-folder"),
            Tab::Folder,
            aurora_i18n::tr!("import-folders-preview"),
        ),
        (
            aurora_i18n::tr!("import-tab-batch"),
            Tab::Batch,
            aurora_i18n::tr!("import-mesh-section-physics"),
        ),
    ] {
        let output = f.settle();
        let pos = text_position(&output, label) + egui::vec2(5.0, 5.0);
        for pressed in [true, false] {
            f.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let output = f.settle();
        assert_eq!(f.imports.tab, tab);
        text_position(&output, body);
        let upload = f
            .ctx
            .data(|data| data.get_temp::<(egui::Rect, egui::Rect, bool)>(egui::Id::unique("import_upload_action")));
        if tab == Tab::Permissions {
            assert!(upload.is_none(), "permissions has no import actions");
        } else {
            let (button, clip, _) = upload.expect("tab import footer");
            let window = f.ctx.memory(|memory| memory.area_rect(egui::Id::unique(WINDOW))).unwrap();
            assert!(clip.contains_rect(button));
            assert!(button.left() > window.left() + 228.0, "actions belong to the right pane");
            assert!(window.bottom() - button.bottom() < 40.0, "actions stay at the bottom of the tab");
        }
        assert_eq!(f.imports.active, Some(mesh));
        assert_eq!(
            f.ctx.memory(|memory| memory.area_rect(egui::Id::unique(WINDOW))).unwrap().size(),
            size
        );
        assert!(
            f.ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("import_settings")))
                .is_none()
        );
    }
    assert_eq!(
        f.ctx.data(|data| data.get_temp::<usize>(egui::Id::unique(("mesh_section", mesh)))),
        Some(1)
    );
}

#[test]
fn batch_default_folders_choice_routes_every_row_and_survives_tab_navigation() {
    use aurora_net::inventory::InvFolder;
    let mut f = Fixture::new();
    f.world.inventory.root = Uuid::from_u128(1);
    let common = Uuid::from_u128(2);
    f.world.inventory.created_folders(vec![
        InvFolder {
            id: f.world.inventory.root,
            name: "Inventory".into(),
            type_default: 8,
            ..Default::default()
        },
        InvFolder {
            id: common,
            parent: f.world.inventory.root,
            name: "Common".into(),
            type_default: -1,
            ..Default::default()
        },
    ]);
    f.prefs.batch_folder = common;
    f.prefs.folder_layout = Some(folders::Layout::Flat);
    let output = f.settle();
    assert!(f.prefs.use_default_folders);
    assert!(f.imports.entries.iter().all(|entry| entry.folder == f.world.inventory.root));
    let pos = text_position(&output, aurora_i18n::tr!("import-use-default-folders")) + egui::vec2(5.0, 5.0);
    for pressed in [true, false] {
        f.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    f.settle();
    assert!(!f.prefs.use_default_folders);
    assert!(f.imports.entries.iter().all(|entry| entry.folder == common));
    for tab in [Tab::Permissions, Tab::Batch] {
        f.imports.tab = tab;
        f.settle();
        assert!(!f.prefs.use_default_folders);
        assert!(f.imports.entries.iter().all(|entry| entry.folder == common));
    }
}

#[test]
fn shared_routing_header_retains_layout_and_edited_paths_in_both_views() {
    let mut f = Fixture::new();
    f.prefs.use_default_folders = false;
    f.prefs.folder_layout = Some(folders::Layout::Mirror);
    f.imports.entries[0].source_folders = vec!["Pack".into()];
    f.settle();
    let edited = vec!["Edited".into(), "Mesh".into()];
    f.imports.entries[0].upload_path = Some(edited.clone());
    for tab in [Tab::Folder, Tab::Batch, Tab::Folder] {
        f.imports.tab = tab;
        let output = f.settle();
        text_position(&output, aurora_i18n::tr!("import-use-default-folders"));
        text_position(&output, aurora_i18n::tr!("import-folders-mirror"));
        text_position(&output, aurora_i18n::tr!("import-folders-type"));
        text_position(&output, aurora_i18n::tr!("import-folders-flat"));
        assert_eq!(f.imports.entries[0].upload_path.as_ref(), Some(&edited));
    }
    f.prefs.use_default_folders = true;
    f.settle();
    f.prefs.use_default_folders = false;
    f.settle();
    assert_eq!(f.imports.entries[0].upload_path.as_ref(), Some(&edited));
}

/// The import block's button, "Advanced import" and "Import settings"
/// (human requests, 2026-11-25): the block, the window in the bar's Folder
/// mode, and the bar's Settings.
#[test]
fn the_toolbar_import_buttons_do_what_the_bar_does() {
    let mut f = Fixture::new();
    f.imports.open = false;
    f.imports.toggle_bar(&f.ctx);
    assert!(f.imports.launcher_open && !f.imports.open);
    f.imports.toggle_bar(&f.ctx);
    assert!(!f.imports.launcher_open);
    assert!(f.imports.open_folder_import(&f.ctx));
    assert!(f.imports.open);
    assert_eq!(f.imports.tab, Tab::Batch);
    f.imports.open_import_settings(&f.ctx);
    assert_eq!(f.imports.tab, Tab::Permissions);
    // waiting for a confirmation: the window, no folder chooser
    f.imports.confirm = true;
    assert!(!f.imports.open_folder_import(&f.ctx));
    assert_eq!(f.imports.tab, Tab::Permissions, "left where it was");
}

#[test]
fn texture_size_tiles_leave_out_sizes_a_small_file_cannot_reach() {
    let options = aurora_assets::import_texture::Options::default();
    let sizes = |width, height| -> Vec<(u32, u32)> {
        type_cards::size_tiles(width, height, options, false)
            .into_iter()
            .map(|(_, size)| size)
            .collect()
    };
    // a picture is never made bigger than its file: one tile, not three alike
    assert_eq!(sizes(512, 256), vec![(512, 256)]);
    assert_eq!(sizes(1024, 1024), vec![(512, 512), (1024, 1024)]);
    assert_eq!(sizes(4096, 2048), vec![(512, 256), (1024, 512), (2048, 1024)]);
    // each tile keeps the limit that gives its size
    let tiles = type_cards::size_tiles(2048, 2048, options, false);
    assert_eq!(
        tiles.iter().map(|(limit, _)| *limit).collect::<Vec<_>>(),
        vec![ImageSizeLimit::Size512, ImageSizeLimit::Size1024, ImageSizeLimit::Size2048]
    );
}

#[test]
fn land_impact_fix_changes_the_collision_shape_and_undo_puts_it_back() {
    let mut f = Fixture::new();
    let id = f.imports.entries[0].id;
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        // the High level as its collision shape: the physics weight sets it
        draft.options.physics_source = 3;
        let mut data = aurora_llsd::Llsd::new_map();
        for (key, value) in [
            ("model_streaming_cost", 0.62),
            ("physics_cost", 2.31),
            ("simulation_cost", 0.5),
            ("resource_cost", 2.31),
        ] {
            data.insert(key, aurora_llsd::Llsd::Real(value));
        }
        draft.quote = Some(aurora_net::inventory::mesh_upload::Quote {
            token: Uuid::new_v4(),
            cost: 15,
            data,
        });
    }
    f.settle();
    f.click_row(id);
    let output = f.settle();
    assert!(
        output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("import-li-reason-physics"))),
        "the card says physics sets it"
    );
    let press = |f: &mut Fixture, output: &egui::FullOutput, label: &str| {
        let pos = text_position(output, label) + Vec2::new(5.0, 5.0);
        for pressed in [true, false] {
            f.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    };
    press(&mut f, &output, aurora_i18n::tr!("import-li-fix-physics-action"));
    let Some(Source::Mesh(draft)) = &f.imports.entries[0].source else {
        panic!("mesh fixture");
    };
    assert_eq!(draft.options.physics_source, 0, "the Lowest level");
    assert!(draft.quote.is_none(), "the old price no longer stands");
    assert!(draft.previous_quote.is_some(), "its figures stay, dimmed");
    let output = f.settle();
    // the figures are said to be from before the change, and Undo is offered
    text_position(&output, aurora_i18n::tr!("import-li-stale"));
    press(&mut f, &output, aurora_i18n::tr!("import-check-undo"));
    let Some(Source::Mesh(draft)) = &f.imports.entries[0].source else {
        panic!("mesh fixture");
    };
    assert_eq!(draft.options.physics_source, 3, "Undo puts the High level back");
}

/// A quote answer with these weights, as the server sends it.
fn quote_with(physics: f64) -> aurora_net::inventory::mesh_upload::Quote {
    let mut data = aurora_llsd::Llsd::new_map();
    for (key, value) in [
        ("model_streaming_cost", 0.62),
        ("physics_cost", physics),
        ("simulation_cost", 0.5),
        ("resource_cost", physics.max(0.62)),
    ] {
        data.insert(key, aurora_llsd::Llsd::Real(value));
    }
    aurora_net::inventory::mesh_upload::Quote {
        token: Uuid::new_v4(),
        cost: 15,
        data,
    }
}

#[test]
fn a_one_press_fix_asks_for_the_new_price_itself_and_says_what_it_saved() {
    let mut f = Fixture::new();
    // signed in: the window can ask Second Life
    f.imports.demo_started = true;
    let id = f.imports.entries[0].id;
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.options.physics_source = 3;
        draft.options.decompose = true;
        draft.quote = Some(quote_with(2.31));
    }
    f.settle();
    f.click_row(id);
    let output = f.settle();
    let press = |f: &mut Fixture, output: &egui::FullOutput, label: &str| -> Vec<Action> {
        let pos = text_position(output, label) + Vec2::new(5.0, 5.0);
        let mut actions = Vec::new();
        for pressed in [true, false] {
            actions.extend(
                f.frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ])
                .1,
            );
        }
        actions
    };
    let quotes = |actions: &[Action]| actions.iter().filter(|a| matches!(a, Action::Quote(e) if *e == id)).count();
    let mut actions = press(&mut f, &output, aurora_i18n::tr!("import-li-fix-physics-action"));
    // the shape is rebuilt first: nothing is asked while it is
    for _ in 0..3 {
        actions.extend(f.frame(Vec::new()).1);
    }
    assert_eq!(quotes(&actions), 0, "no request while the preview rebuilds");
    let output = f.frame(Vec::new()).0;
    // the shape is rebuilt first: the card says what comes next, "Checked
    // for you" spins for the shape
    text_position(&output, aurora_i18n::tr!("import-li-asking-after-shape"));
    f.imports.entries[0].preview_not_before = None;
    let mut actions = Vec::new();
    for _ in 0..4 {
        actions.extend(f.frame(Vec::new()).1);
    }
    assert_eq!(quotes(&actions), 1, "one request, once the shape is ready");
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        assert!(!draft.auto_quote, "asked once");
        assert!(
            draft.fix_baseline.is_some_and(|before| before > 2.0),
            "the land impact before the fix"
        );
        // Second Life answers: the collision weighs less now
        draft.quote = Some(quote_with(0.4));
    }
    let output = f.settle();
    let saved = aurora_i18n::tr!("import-li-fix-less", delta = aurora_i18n::number(2.31 - 0.62, 2));
    text_position(&output, &saved);
    // Undo stays beside the new figures, and asks again
    let mut actions = press(&mut f, &output, aurora_i18n::tr!("import-check-undo"));
    {
        let Some(Source::Mesh(draft)) = &f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        assert_eq!(draft.options.physics_source, 3, "Undo puts the High level back");
        assert!(draft.fix_baseline.is_none(), "nothing to compare once undone");
    }
    f.imports.entries[0].preview_not_before = None;
    for _ in 0..4 {
        actions.extend(f.frame(Vec::new()).1);
    }
    assert_eq!(quotes(&actions), 1, "the undone shape's price is asked too");
}

/// A quote answer whose download weight comes from a heavy Lowest level.
fn quote_download(download: f64, lowest_bytes: f64) -> aurora_net::inventory::mesh_upload::Quote {
    let mut data = aurora_llsd::Llsd::new_map();
    for (key, value) in [
        ("model_streaming_cost", download),
        ("physics_cost", 0.2),
        ("simulation_cost", 0.5),
        ("resource_cost", download),
    ] {
        data.insert(key, aurora_llsd::Llsd::Real(value));
    }
    let mut params = aurora_llsd::Llsd::new_map();
    for (key, value) in [
        ("lowest_lod", lowest_bytes),
        ("low_lod", 400.0),
        ("medium_lod", 400.0),
        ("high_lod", 2000.0),
    ] {
        params.insert(key, aurora_llsd::Llsd::Real(value));
    }
    data.insert("streaming_params", params);
    aurora_net::inventory::mesh_upload::Quote {
        token: Uuid::new_v4(),
        cost: 15,
        data,
    }
}

/// The fixture's scene with each face's triangles repeated `times` more,
/// as a level of its own file.
fn heavier_scene(draft: &crate::imports::mesh::Draft, times: usize) -> Arc<aurora_assets::import_mesh::Scene> {
    let mut scene = (*draft.scene).clone();
    for face in scene.models.iter_mut().flat_map(|model| model.faces.iter_mut()) {
        let indices = face.indices.clone();
        for _ in 0..times {
            face.indices.extend_from_slice(&indices);
        }
    }
    Arc::new(scene)
}

#[test]
fn the_same_fix_again_sits_right_of_undo_and_each_undo_takes_back_one() {
    let mut f = Fixture::new();
    f.imports.demo_started = true;
    let id = f.imports.entries[0].id;
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        // a Lowest level of its own file, with many triangles
        draft.lods[0].source = crate::imports::mesh::LodSource::File;
        draft.lods[0].file = Some(heavier_scene(draft, 40));
        draft.quote = Some(quote_download(6.0, 60_000.0));
    }
    f.settle();
    f.click_row(id);
    let output = f.settle();
    let press = |f: &mut Fixture, pos: egui::Pos2| {
        let pos = pos + Vec2::new(5.0, 5.0);
        for pressed in [true, false] {
            f.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    };
    let lowest = |f: &Fixture| {
        let Some(Source::Mesh(draft)) = &f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        (draft.lods[0].source, draft.lods[0].triangles, draft.fix_baseline)
    };
    let action = aurora_i18n::tr!("import-li-fix-level-action");
    let shown = |f: &Fixture| {
        let Some(Source::Mesh(draft)) = &f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.preview_lod
    };
    let before = shown(&f);
    press(&mut f, text_position(&output, action));
    assert_eq!(shown(&f), before, "the preview stays on the level the user chose");
    let (source, first, baseline) = lowest(&f);
    assert_ne!(source, crate::imports::mesh::LodSource::File, "the Lowest level is generated now");
    assert_eq!(baseline, Some(6.0), "the land impact before the fix");
    // Second Life answers: lighter, and the Lowest still weighs most; the
    // level kept fewer triangles
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.lods[0].file = Some(heavier_scene(draft, 10));
        draft.quote = Some(quote_download(4.0, 30_000.0));
    }
    f.imports.entries[0].preview_not_before = None;
    let output = f.settle();
    let undo = text_position(&output, aurora_i18n::tr!("import-check-undo"));
    let again = text_position(&output, action);
    assert!((undo.y - again.y).abs() < 4.0, "on the same line");
    assert!(again.x > undo.x, "right of Undo");
    press(&mut f, again);
    let (_, second, baseline) = lowest(&f);
    assert!(second <= first, "lighter again, or at the floor");
    assert_eq!(baseline, Some(6.0), "still measured from before the first fix");
    // the shape could not be built from it: the card says so beside Undo,
    // not to press Calculate price again
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.quote = None;
        draft.auto_quote = false;
        draft.quote_error = Some("no hull".into());
    }
    f.imports.entries[0].preview_not_before = None;
    let output = f.settle();
    text_position(&output, &aurora_i18n::tr!("import-li-failed-fix", error = "no hull"));
    text_position(&output, aurora_i18n::tr!("import-check-undo"));
    assert!(
        !output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == aurora_i18n::tr!("import-li-fix-done"))),
        "no Calculate price again"
    );
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.quote = Some(quote_download(3.0, 15_000.0));
    }
    f.imports.entries[0].preview_not_before = None;
    let output = f.settle();
    text_position(
        &output,
        &aurora_i18n::tr!("import-li-fix-less", delta = aurora_i18n::number(3.0, 2)),
    );
    // one Undo takes back the second fix only
    press(&mut f, text_position(&output, aurora_i18n::tr!("import-check-undo")));
    let (source, triangles, baseline) = lowest(&f);
    assert_ne!(source, crate::imports::mesh::LodSource::File, "the first fix stays");
    assert_eq!(triangles, first);
    assert_eq!(baseline, Some(6.0), "the first fix is still measured");
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.quote = Some(quote_download(4.0, 30_000.0));
    }
    f.imports.entries[0].preview_not_before = None;
    let output = f.settle();
    press(&mut f, text_position(&output, aurora_i18n::tr!("import-check-undo")));
    let (source, _, baseline) = lowest(&f);
    assert_eq!(source, crate::imports::mesh::LodSource::File, "both fixes undone");
    assert!(baseline.is_none());
}

#[test]
fn a_fix_asks_for_its_price_even_when_a_texture_of_the_queue_has_no_valid_folder() {
    let mut f = Fixture::new();
    f.world.inventory.root = Uuid::from_u128(1);
    f.world.inventory.created_folders(vec![aurora_net::inventory::InvFolder {
        id: f.world.inventory.root,
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    f.imports.demo_started = true;
    f.prefs.use_default_folders = false;
    f.prefs.folder_layout = Some(folders::Layout::Mirror);
    f.settle();
    let id = f.imports.entries[0].id;
    // the texture's folder name cannot be made; the mesh's can
    f.imports.entries[1].upload_path = Some(vec!["invalid/name".into()]);
    assert!(!f.imports.folder_plan_valid(&f.world), "the whole queue cannot go up");
    assert!(
        f.imports.with_choice(Choice::Mesh, |imports| imports.folder_plan_valid(&f.world)),
        "the mesh can"
    );
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.quote = Some(quote_with(2.31));
        draft.one_press_fix();
        draft.invalidate_quote();
    }
    f.imports.entries[0].preview_not_before = None;
    let mut actions = Vec::new();
    for _ in 0..3 {
        actions.extend(f.frame(Vec::new()).1);
    }
    assert!(
        actions.iter().any(|a| matches!(a, Action::Quote(e) if *e == id)),
        "the mesh's price is asked for"
    );
    // with no valid folder for the mesh either, the card stops asking and
    // says to press Calculate price, which says why
    f.imports.entries[0].upload_path = Some(vec!["invalid/name".into()]);
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.pending = None;
        draft.auto_quote = true;
    }
    let mut actions = Vec::new();
    for _ in 0..3 {
        actions.extend(f.frame(Vec::new()).1);
    }
    assert!(!actions.iter().any(|a| matches!(a, Action::Quote(_))));
    let Some(Source::Mesh(draft)) = &f.imports.entries[0].source else {
        panic!("mesh fixture");
    };
    assert!(!draft.auto_quote, "no endless Asking");
}

#[test]
fn a_press_that_could_not_make_its_level_lighter_is_not_offered_again_and_the_collision_note_says_what_else_changes() {
    let mut f = Fixture::new();
    f.imports.demo_started = true;
    let id = f.imports.entries[0].id;
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.lods[0].source = crate::imports::mesh::LodSource::File;
        draft.lods[0].file = Some(heavier_scene(draft, 40));
        // the collision shape is built from the Lowest level
        draft.options.physics_source = 0;
        draft.quote = Some(quote_download(6.0, 60_000.0));
    }
    f.settle();
    f.click_row(id);
    let output = f.settle();
    let action = aurora_i18n::tr!("import-li-fix-level-action");
    let level = lod_label(0);
    let note = aurora_i18n::tr!("import-li-fix-level-collision", level = level);
    text_position(&output, &note);
    let pos = text_position(&output, action) + Vec2::new(5.0, 5.0);
    for pressed in [true, false] {
        f.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    // the answer comes, but the level kept as many triangles as before
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.quote = Some(quote_download(5.9, 59_000.0));
    }
    f.imports.entries[0].preview_not_before = None;
    let output = f.settle();
    text_position(&output, aurora_i18n::tr!("import-check-undo"));
    assert!(
        !output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == action)),
        "no press that would change nothing"
    );
}

#[test]
fn the_price_request_has_one_line_on_the_land_impact_card_with_its_cancel() {
    let mut f = Fixture::new();
    f.imports.demo_started = true;
    let id = f.imports.entries[0].id;
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.quote = Some(quote_with(2.31));
    }
    f.settle();
    f.click_row(id);
    f.settle();
    let has = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label))
    };
    // the shape is ready, the request is with Second Life
    let generation = f.imports.entries[0].preview_generation;
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.invalidate_quote();
        draft.prepared = Some(Arc::new(crate::imports::mesh::prepare(draft).expect("shape")));
        draft.pending = Some((Uuid::new_v4(), generation));
    }
    let output = f.frame(Vec::new()).0;
    assert!(has(&output, aurora_i18n::tr!("import-li-asking")));
    assert!(!has(&output, aurora_i18n::tr!("import-li-asking-after-shape")));
    // the shape is being made first: "Checked for you" spins, the card waits
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        let pending = draft.pending;
        draft.invalidate();
        draft.pending = pending;
    }
    let output = f.frame(Vec::new()).0;
    assert!(has(&output, aurora_i18n::tr!("import-li-asking-after-shape")));
    assert!(!has(&output, aurora_i18n::tr!("import-li-asking")));
    assert!(has(&output, aurora_i18n::tr!("import-check-analyzing")), "the shape's own line");
    // Cancel on that line stops the request
    let pos = text_position(&output, aurora_i18n::tr!("common-cancel")) + Vec2::new(4.0, 4.0);
    for pressed in [true, false] {
        f.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    let Some(Source::Mesh(draft)) = &f.imports.entries[0].source else {
        panic!("mesh fixture");
    };
    assert!(draft.pending.is_none() && !draft.auto_quote, "nothing asked any more");
}

#[test]
fn an_image_shows_transparency_and_lossless_only_when_there_is_a_choice() {
    let has = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label))
    };
    let shown = |components: u8, size: u32, empty_alpha: bool| {
        let mut f = Fixture::new();
        f.imports.entries[1] = Entry::new(
            "picture.png".into(),
            Ok(Source::Texture(Arc::new(aurora_assets::DecodedImage {
                width: size,
                height: size,
                components,
                data: vec![200; size as usize * size as usize * components as usize],
                discard: 0,
            }))),
            Default::default(),
        );
        f.imports.entries[1].empty_alpha = empty_alpha;
        let id = f.imports.entries[1].id;
        f.settle();
        f.click_row(id);
        f.settle()
    };
    let transparency = aurora_i18n::tr!("import-card-transparency");
    let lossless = aurora_i18n::tr!("import-lossless");
    // no alpha, or one in use: nothing to decide
    let output = shown(3, 1024, false);
    assert!(!has(&output, transparency) && !has(&output, lossless));
    let output = shown(4, 1024, false);
    assert!(!has(&output, transparency), "an alpha in use goes up as it is");
    // an alpha that hides nothing: keep it or remove it
    let output = shown(4, 1024, true);
    assert!(has(&output, transparency));
    assert!(has(&output, aurora_i18n::tr!("import-alpha-remove")));
    // a small texture: lossless is offered
    let output = shown(3, 128, false);
    assert!(has(&output, lossless));
}

#[test]
fn a_one_press_fix_signed_out_says_to_calculate_and_asks_nothing() {
    let mut f = Fixture::new();
    let id = f.imports.entries[0].id;
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.options.physics_source = 3;
        draft.quote = Some(quote_with(2.31));
    }
    f.settle();
    f.click_row(id);
    let output = f.settle();
    let pos = text_position(&output, aurora_i18n::tr!("import-li-fix-physics-action")) + Vec2::new(5.0, 5.0);
    let mut actions = Vec::new();
    for pressed in [true, false] {
        actions.extend(
            f.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ])
            .1,
        );
    }
    f.imports.entries[0].preview_not_before = None;
    for _ in 0..4 {
        actions.extend(f.frame(Vec::new()).1);
    }
    assert!(!actions.iter().any(|a| matches!(a, Action::Quote(_))), "nothing can ask");
    let output = f.settle();
    text_position(&output, aurora_i18n::tr!("import-li-stale"));
}

#[test]
fn a_tip_fix_asks_for_the_price_and_its_undo_puts_exact_fit_back() {
    let mut entry = Entry::new(
        "mesh.dae".into(),
        Ok(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture()))),
        Default::default(),
    );
    {
        let Some(Source::Mesh(draft)) = &mut entry.source else {
            panic!("mesh fixture");
        };
        draft.options.physics_source = -1;
        draft.options.decompose = true;
        draft.quote = Some(quote_with(2.31));
    }
    let check = crate::imports::checks::Check {
        kind: crate::imports::checks::Kind::NoPhysics,
        value: 0.0,
    };
    let mut actions = Vec::new();
    crate::imports::checks::fix(&mut entry, check, false, &mut actions);
    {
        let Some(Source::Mesh(draft)) = &entry.source else {
            panic!("mesh fixture");
        };
        assert_eq!((draft.options.physics_source, draft.options.decompose), (0, false));
        assert!(draft.auto_quote && draft.fix_baseline.is_some());
    }
    crate::imports::checks::undo(&mut entry, crate::imports::checks::Kind::NoPhysics, false, &mut actions);
    let Some(Source::Mesh(draft)) = &entry.source else {
        panic!("mesh fixture");
    };
    assert_eq!(
        (draft.options.physics_source, draft.options.decompose),
        (-1, true),
        "Exact fit is back"
    );
    assert!(draft.auto_quote && draft.fix_baseline.is_none());
}

/// A mesh rigged to the pelvis and its Fitted Mesh volume, the file moving
/// the pelvis 2 cm, uploaded with its weights and joint positions.
fn rigged_entry() -> Entry {
    let mut draft = crate::imports::tests::mesh_fixture();
    let scene = std::sync::Arc::make_mut(&mut draft.scene);
    for model in &mut scene.models {
        model.skin = Some(aurora_assets::import_mesh::Skin {
            names: vec!["mPelvis".into(), "PELVIS".into()],
            inverse_bind: vec![glam::Mat4::IDENTITY; 2],
            alternate_bind: vec![
                glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, 0.02)),
                glam::Mat4::from_translation(glam::Vec3::new(f32::NAN, 0.0, 0.0)),
            ],
            bind_shape: glam::Mat4::IDENTITY,
            pelvis_offset: 0.0,
        });
    }
    draft.inspector = crate::imports::mesh::inspector::Inspector::new(&draft.scene);
    draft.options.skin = true;
    draft.options.joints = true;
    draft.options.lock_scale = true;
    draft.quote = Some(quote_with(2.31));
    Entry::new("dress.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default())
}

#[test]
fn a_rigged_mesh_counts_its_fitted_mesh_bones_and_the_bones_its_file_moves() {
    let entry = rigged_entry();
    let Some(Source::Mesh(draft)) = &entry.source else {
        panic!("mesh fixture");
    };
    assert_eq!(draft.inspector.avatar.fitted, 1, "PELVIS is a collision volume");
    assert_eq!(draft.inspector.avatar.moved(), 1, "only mPelvis is moved");
}

#[test]
fn joint_positions_that_move_bones_offer_to_turn_them_off_and_undo_puts_them_back() {
    use crate::imports::checks::{self, Kind};
    let mut entry = rigged_entry();
    let prices = Default::default();
    let open = checks::open(&entry, 30, &prices);
    let check = *open
        .iter()
        .find(|c| c.kind == Kind::JointPositions)
        .expect("the joint positions tip");
    assert_eq!(check.value, 1.0, "one bone moved");
    let mut actions = Vec::new();
    checks::fix(&mut entry, check, false, &mut actions);
    {
        let Some(Source::Mesh(draft)) = &entry.source else {
            panic!("mesh fixture");
        };
        assert!(
            !draft.options.joints && !draft.options.lock_scale,
            "both off: lock scale needs joints"
        );
        assert!(draft.auto_quote, "the new price is asked for");
    }
    assert!(
        !checks::open(&entry, 30, &prices).iter().any(|c| c.kind == Kind::JointPositions),
        "answered"
    );
    checks::undo(&mut entry, Kind::JointPositions, false, &mut actions);
    let Some(Source::Mesh(draft)) = &entry.source else {
        panic!("mesh fixture");
    };
    assert!(draft.options.joints && draft.options.lock_scale, "both back as they were");
}

#[test]
fn a_static_mesh_or_one_without_moved_bones_has_no_joint_positions_tip() {
    use crate::imports::checks::{self, Kind};
    let prices = Default::default();
    let mut entry = rigged_entry();
    if let Some(Source::Mesh(draft)) = &mut entry.source {
        draft.options.joints = false;
    }
    assert!(!checks::open(&entry, 30, &prices).iter().any(|c| c.kind == Kind::JointPositions));
    let entry = Entry::new(
        "box.dae".into(),
        Ok(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture()))),
        Default::default(),
    );
    assert!(!checks::open(&entry, 30, &prices).iter().any(|c| c.kind == Kind::JointPositions));
}

#[test]
fn a_collision_tile_keeps_its_place_when_the_cards_above_change_height() {
    let mut f = Fixture::new();
    f.ctx
        .all_styles_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
    let id = f.imports.entries[0].id;
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        // a level as its collision shape: no "no physics shape" tip yet
        draft.options.physics_source = 3;
    }
    f.settle();
    f.click_row(id);
    let output = f.settle();
    let column = text_position(&output, aurora_i18n::tr!("import-li-card")) + Vec2::new(20.0, 10.0);
    // the collision card well inside the column, above the try band
    f.frame(vec![
        egui::Event::PointerMoved(column),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -480.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    // the wheel's scroll is spread over frames: let it end
    for _ in 0..6 {
        f.settle();
    }
    let output = f.settle();
    let hull = aurora_i18n::tr!("import-shape-hull");
    let tile = text_position(&output, hull);
    for pressed in [true, false] {
        f.frame(vec![
            egui::Event::PointerMoved(tile + Vec2::new(4.0, 4.0)),
            egui::Event::PointerButton {
                pos: tile + Vec2::new(4.0, 4.0),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    let Some(Source::Mesh(draft)) = &f.imports.entries[0].source else {
        panic!("mesh fixture");
    };
    assert_eq!(draft.options.physics_source, -1, "the simple hull is chosen");
    let output = f.settle();
    let moved = text_position(&output, hull).y - tile.y;
    assert!(moved.abs() < 1.0, "the tile stayed under the pointer, moved {moved}");
}

impl Fixture {
    fn click_at(&mut self, at: egui::Pos2) {
        // egui hits what the frame before drew: a cell enabled by the last
        // click needs one frame first
        self.frame(Vec::new());
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    }

    fn rect(&self, key: impl std::hash::Hash + std::fmt::Debug) -> egui::Rect {
        self.ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(key))).expect("drawn")
    }
}

#[test]
fn the_settings_page_hides_the_preview_column_and_the_window_gives_its_room_back() {
    let mut f = Fixture::new();
    f.imports.active = Some(f.imports.entries[0].id);
    f.imports.tab = Tab::Permissions;
    f.settle();
    let wide = crate::ui::widgets::floater_size(&f.ctx, WINDOW).expect("drawn");
    assert!(f.prefs.show_preview, "shown by default");
    assert!(
        f.ctx
            .data(|d| d.get_temp::<String>(egui::Id::unique("import_footer_figures")))
            .is_none(),
        "the figures stay in the preview while it is shown"
    );
    f.click_at(f.rect(("import_layout_choice", false)).center());
    assert!(!f.prefs.show_preview);
    f.settle();
    let narrow = crate::ui::widgets::floater_size(&f.ctx, WINDOW).expect("drawn");
    assert!(
        (wide.x - narrow.x - super::studio::PREVIEW).abs() < 1.5,
        "narrower by the preview's width: {wide:?} -> {narrow:?}"
    );
    assert_eq!(
        f.ctx.data(|d| d.get_temp::<String>(egui::Id::unique("import_footer_figures"))),
        Some(aurora_i18n::tr!("import-not-calculated").to_owned()),
        "the land impact in the footer"
    );
    f.click_at(f.rect(("import_layout_choice", true)).center());
    assert!(f.prefs.show_preview);
    f.settle();
    let back = crate::ui::widgets::floater_size(&f.ctx, WINDOW).expect("drawn");
    assert!((back.x - wide.x).abs() < 1.5, "the room is taken again: {back:?}");
}

#[test]
fn the_settings_page_locks_transfer_while_copy_is_off() {
    let mut f = Fixture::new();
    f.imports.tab = Tab::Permissions;
    f.settle();
    let mesh = Kind::Mesh;
    let click = |f: &mut Fixture, column: usize| {
        let cell = f.rect(("import_permission", mesh, column));
        f.click_at(cell.center());
        f.prefs.next_owner_for(mesh)
    };
    assert!(!f.prefs.next_owner_for(mesh).copy, "no Copy by default");
    assert!(click(&mut f, 2).transfer, "Copy off: Transfer locked on");
    assert!(click(&mut f, 1).copy);
    let row = click(&mut f, 2);
    assert!(row.copy && !row.transfer, "Copy on: Transfer free");
    let row = click(&mut f, 1);
    assert!(!row.copy && row.transfer, "Copy off again: Transfer back on");
    // a sharing column becomes the type's own
    f.click_at(f.rect(("import_permission", mesh, 3usize)).center());
    assert_eq!(f.prefs.next_owner_for(mesh).share_group, Some(true));
    assert!(!f.prefs.share_group, "the shared choice is left alone");
}

/// With the floating bar setting, Ctrl+U (Import) brings the bar with the
/// window: the bar alone while the queue is empty, both with items, and
/// both away when the window closes.
#[test]
fn import_with_the_floating_bar_brings_the_bar_and_the_window_only_when_the_queue_has_items() {
    let mut f = Fixture::new();
    f.prefs.use_import_bar = true;
    f.imports.open = false;
    let items = std::mem::take(&mut f.imports.entries);
    f.imports.toggle_import(&f.ctx, true);
    f.settle();
    assert!(f.imports.launcher_open && !f.imports.open, "an empty queue: the bar alone");
    f.imports.toggle_import(&f.ctx, true);
    f.settle();
    assert!(!f.imports.launcher_open && !f.imports.open, "and the same key hides it");
    f.imports.entries = items;
    f.imports.toggle_import(&f.ctx, true);
    f.settle();
    assert!(f.imports.launcher_open && f.imports.open, "items: the window and the bar");
    f.imports.toggle_import(&f.ctx, true);
    f.settle();
    assert!(!f.imports.launcher_open && !f.imports.open, "both go together");
    // the bar already shown on its own stays shown when the window opens
    f.imports.toggle_bar(&f.ctx);
    f.imports.toggle_import(&f.ctx, true);
    assert!(f.imports.launcher_open && f.imports.open);
}

/// The import block's shortcut (Ctrl+U as given) and its button: the window
/// alone with the window's own Add files, the floating bar's rule with the
/// setting.
#[test]
fn the_import_block_shortcut_follows_the_floating_bar_setting() {
    let mut f = Fixture::new();
    f.imports.open = false;
    f.imports.launcher_open = true;
    f.imports.import_block_pressed(&f.ctx, false);
    assert!(
        f.imports.open && !f.imports.launcher_open,
        "the window's own buttons: the window alone"
    );
    f.imports.import_block_pressed(&f.ctx, false);
    assert!(!f.imports.open);
    let items = std::mem::take(&mut f.imports.entries);
    f.imports.import_block_pressed(&f.ctx, true);
    assert!(f.imports.launcher_open && !f.imports.open, "an empty queue: the bar alone");
    f.imports.import_block_pressed(&f.ctx, true);
    assert!(!f.imports.launcher_open && !f.imports.open);
    f.imports.entries = items;
    f.imports.import_block_pressed(&f.ctx, true);
    assert!(f.imports.launcher_open && f.imports.open, "items: the window and the bar");
    f.imports.import_block_pressed(&f.ctx, true);
    assert!(!f.imports.launcher_open && !f.imports.open);
}

/// The queue's top row (Add files, or the type strip when the floating bar
/// brings the files), the first card's title and the preview's tools share
/// one line, and the strip takes Add files' place exactly: same top (the
/// first card's, all columns having the same top margin) and same height
/// (human request and choice, round 14 grid test).
#[test]
fn the_queue_top_row_the_first_card_title_and_the_preview_tools_share_one_line() {
    let mut rows = Vec::new();
    for floating_bar in [false, true] {
        let mut f = Fixture::new();
        f.prefs.use_import_bar = floating_bar;
        let id = f.imports.entries[0].id;
        f.settle();
        f.click_row(id);
        let output = f.settle();
        let queue = if floating_bar {
            f.rect("import_category_strip")
        } else {
            f.rect("import_queue_top_row")
        }
        .center()
        .y;
        let title = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == aurora_i18n::tr!("import-checks") => Some(t.pos.y + t.galley.size().y / 2.0),
                _ => None,
            })
            .expect("Checked for you");
        rows.push(if floating_bar {
            f.rect("import_category_strip")
        } else {
            f.rect("import_queue_top_row")
        });
        let tools = f.rect("import_preview_tools").center().y;
        assert!(
            (queue - title).abs() <= 1.0,
            "queue {queue} and card title {title} (floating bar {floating_bar})"
        );
        assert!(
            (tools - title).abs() <= 1.0,
            "preview tools {tools} and card title {title} (floating bar {floating_bar})"
        );
    }
    assert_eq!(rows[1].top(), rows[0].top(), "the strip starts where Add files does");
    let mut f = Fixture::new();
    f.settle();
    assert_eq!(rows[0].top(), f.rect("import_preview_column").top(), "on the preview panel's top");
    assert_eq!(rows[1].height(), rows[0].height(), "and is as tall");
}

/// Options open from the button at the queue's foot, which goes back to
/// the list from the options page; the title bar has no gear for them any
/// more (human request, round 14 grid test).
#[test]
fn the_options_button_at_the_queue_foot_opens_the_options_and_goes_back() {
    let mut f = Fixture::new();
    let id = f.imports.entries[0].id;
    f.settle();
    f.click_row(id);
    let output = f.settle();
    assert!(has_text(&output, aurora_i18n::tr!("import-options")));
    let button = f.rect("import_options_button");
    let queue = f.rect("import_queue_top_row");
    assert!((button.left() - queue.left()).abs() < 1.0, "at the queue's left edge");
    f.click_at(button.center());
    f.settle();
    assert_eq!(f.imports.tab, Tab::Permissions);
    f.click_at(f.rect("import_options_button").center());
    f.settle();
    assert_ne!(f.imports.tab, Tab::Permissions, "and back to the list");
}

#[test]
fn the_floating_import_bar_setting_takes_the_add_buttons_out_of_the_window() {
    let mut f = Fixture::new();
    let shows = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label))
    };
    let output = f.settle();
    assert!(
        shows(&output, aurora_i18n::tr!("import-add-files")),
        "the window's own buttons by default"
    );
    f.prefs.use_import_bar = true;
    let output = f.settle();
    assert!(
        !shows(&output, aurora_i18n::tr!("import-add-files")),
        "the floating bar brings the files"
    );
    assert!(!f.imports.launcher_open, "the bar is left to its shortcut");
}
