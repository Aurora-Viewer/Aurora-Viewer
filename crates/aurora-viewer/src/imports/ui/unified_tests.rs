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
        widgets::close_floater(&f.ctx, WINDOW);
        f.frame(Vec::new());
        assert!(!f.imports.open);
        assert!(cancellation.cancelled());
        assert!(f.imports.pending_files.is_none());
        assert_eq!(f.imports.entries.len(), 2);
        f.imports.open_type_window(&f.ctx, owner);
        let output = f.settle();
        assert!(f.imports.open);
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("import-loading"))));
        let pos = text_position(&output, aurora_i18n::tr!("import-add-files")) + egui::vec2(5.0, 5.0);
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

#[test]
fn closing_the_window_answers_its_paid_confirmation_not_now() {
    let mut f = Fixture::new();
    f.settle();
    f.imports.confirm = true;
    f.frame(Vec::new());
    assert!(f.imports.confirm, "the footer asks while the window shows");
    widgets::close_floater(&f.ctx, WINDOW);
    f.frame(Vec::new());
    assert!(!f.imports.open);
    assert!(!f.imports.confirm, "nothing waits on a question nobody sees");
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

/// While an upload runs, its bar is on the line of the count, right beside
/// "Cancel remaining", and a long name stops before it.
#[test]
fn the_upload_bar_is_beside_its_cancel_button_on_the_line_of_the_text() {
    for name in ["short", "a very long material name ".repeat(12).as_str()] {
        let mut f = Fixture::new();
        f.imports.entries[1].name = name.to_owned();
        f.imports.entries[1].status = Status::Uploading;
        let entry = &f.imports.entries[1];
        let step = crate::imports::tests::step_of(entry);
        f.imports.current = Some((Uuid::new_v4(), step));
        f.imports.batch = 4;
        let output = f.settle();
        let text = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(t.galley.rect.translate(t.pos.to_vec2())),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("visible {label}"))
        };
        let count = text(&aurora_i18n::tr!("import-uploading-count", done = 4, all = 4));
        let cancel = text(aurora_i18n::tr!("import-cancel-remaining"));
        let track = f.theme.palette().raised;
        let bar = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == track && r.rect.height() == 6.0 && r.rect.width() == 220.0 => Some(r.rect),
                _ => None,
            })
            .expect("the bar is drawn");
        assert!(
            (bar.center().y - count.center().y).abs() <= 1.5,
            "on the text's line: {bar:?} / {count:?}"
        );
        assert!(
            (bar.center().y - cancel.center().y).abs() <= 1.5,
            "on the button's line: {bar:?} / {cancel:?}"
        );
        let gap = cancel.left() - bar.right();
        assert!((0.0..=32.0).contains(&gap), "beside the button: {gap}");
        // (the queue's row has the name too: the one of the footer is on the bar's line)
        let shown = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => Some(t.galley.rect.translate(t.pos.to_vec2())),
                _ => None,
            })
            .find(|r| (r.center().y - bar.center().y).abs() <= 1.5)
            .expect("the name is on the line");
        assert!(
            shown.left() > count.right() && shown.right() <= bar.left(),
            "between them: {shown:?} / {bar:?}"
        );
    }
}

/// A row put back after an upload whose outcome is not known says so, even
/// once the footer says something else.
#[test]
fn a_row_that_may_be_in_the_inventory_already_says_so() {
    let mut f = Fixture::new();
    let doubt = aurora_i18n::tr!("import-unknown-outcome");
    f.imports.message = "No price".into();
    assert!(!has_text(&f.settle(), doubt));
    let id = f.imports.active.expect("a row is shown");
    let entry = f.imports.entries.iter_mut().find(|entry| entry.id == id).expect("its row");
    entry.unsure = Some(doubt.into());
    assert!(matches!(entry.status, Status::Ready));
    assert_eq!(status(entry), doubt, "the queue's tooltip");
    assert!(has_text(&f.settle(), doubt));
    // the footer says it: once is enough
    f.imports.message = doubt.into();
    let output = f.settle();
    let said = |s: &&egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == doubt);
    assert_eq!(output.shapes.iter().filter(said).count(), 1);

    // refused when sent again: the refusal shows, and the doubt with it
    let refused = aurora_i18n::tr!("import-rejected");
    f.imports.message = "No price".into();
    let entry = f.imports.entries.iter_mut().find(|entry| entry.id == id).expect("its row");
    entry.status = Status::Error(refused.into());
    assert_eq!(status(entry), format!("{refused}\n{doubt}"));
    let output = f.settle();
    assert!(has_text(&output, refused) && has_text(&output, doubt));
    // the doubt is the error itself: not said once more than any error (the
    // settings and the try band)
    let entry = f.imports.entries.iter_mut().find(|entry| entry.id == id).expect("its row");
    entry.status = Status::Error(doubt.into());
    assert_eq!(status(entry), doubt);
    let with_doubt = f.settle().shapes.iter().filter(said).count();
    let entry = f.imports.entries.iter_mut().find(|entry| entry.id == id).expect("its row");
    entry.unsure = None;
    let error_alone = f.settle().shapes.iter().filter(said).count();
    assert!(error_alone > 0);
    assert_eq!(with_doubt, error_alone);
}

/// "Checked for you" never says that a file can go as it is while an earlier
/// upload of it may have reached the inventory.
#[test]
fn the_checks_card_does_not_clear_a_row_that_may_be_in_the_inventory_already() {
    let mut f = Fixture::new();
    let id = f.imports.entries[1].id;
    f.settle();
    f.click_row(id);
    let clear = [
        aurora_i18n::tr!("import-checks-all-good"),
        aurora_i18n::tr!("import-checks-nothing"),
    ];
    let unsure = [
        aurora_i18n::tr!("import-checks-unsure"),
        aurora_i18n::tr!("import-checks-nothing-unsure"),
    ];
    let output = f.settle();
    assert!(clear.iter().all(|said| has_text(&output, said)));
    assert!(!unsure.iter().any(|said| has_text(&output, said)));

    let doubt = aurora_i18n::tr!("import-unknown-outcome");
    let refused = aurora_i18n::tr!("import-rejected");
    f.imports.entries[1].unsure = Some(doubt.into());
    // put back, failed with the doubt itself, or refused since
    for status in [Status::Ready, Status::Error(doubt.into()), Status::Error(refused.into())] {
        f.imports.entries[1].status = status;
        let output = f.settle();
        assert!(!clear.iter().any(|said| has_text(&output, said)));
        assert!(unsure.iter().all(|said| has_text(&output, said)));
    }

    // a tip left as it is takes the sentence's place: the title still says it
    f.imports.entries[1].status = Status::Ready;
    f.imports.entries[1].checks.skipped.push(crate::imports::checks::Kind::LargeTexture);
    let output = f.settle();
    assert!(!clear.iter().any(|said| has_text(&output, said)));
    assert!(has_text(&output, unsure[0]) && !has_text(&output, unsure[1]));
}

#[test]
fn unified_import_selects_the_first_entry_and_opens_one_window() {
    let mut f = Fixture::new();
    let first = f.imports.entries[0].id;
    let output = f.settle();
    assert_eq!(f.imports.active, Some(first));
    // the first row, a mesh, shows its own cards
    text_position(&output, aurora_i18n::tr!("import-collision"));
    assert!(f.ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW))).is_some());
    assert!(f.ctx.memory(|m| m.area_rect(egui::Id::unique("import_launcher"))).is_none());
}

#[test]
fn unified_import_queue_clicks_switch_panels_without_changing_mesh_options_or_window_identity() {
    let mut f = Fixture::new();
    let mesh = f.imports.entries[0].id;
    let texture = f.imports.entries[1].id;
    f.settle();
    let options = |f: &Fixture| match &f.imports.entries[0].source {
        Some(Source::Mesh(draft)) => draft.options.clone(),
        _ => panic!("mesh"),
    };
    let mesh_options = options(&f);
    let window = |f: &Fixture| f.ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW))).expect("import window");
    let before = window(&f);
    let shows = |output: &egui::FullOutput, key: &'static str| {
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == aurora_i18n::text(key)))
    };
    f.imports.tab = Tab::Folder;
    f.settle();
    f.click_row(texture);
    let output = f.settle();
    assert_eq!(f.imports.active, Some(texture));
    assert_eq!(f.imports.tab, Tab::Batch);
    assert!(shows(&output, "import-card-size"), "the image's own cards");
    assert!(!shows(&output, "import-collision"), "no mesh card for an image");
    f.imports.tab = Tab::Permissions;
    f.settle();
    f.click_row(mesh);
    assert_eq!(f.imports.tab, Tab::Batch);
    let output = f.settle();
    assert!(shows(&output, "import-collision"));
    f.imports.tab = Tab::Folder;
    f.settle();
    f.click_row(mesh);
    assert_eq!(f.imports.tab, Tab::Batch, "clicking the already active item also opens its cards");
    assert!(options(&f) == mesh_options, "a click only shows: the mesh's options stay");
    assert_eq!(window(&f), before, "the same window, the same place and size");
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
    f.imports.toggle_window(&f.ctx);
    assert!(!f.imports.open);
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
    // the window's inline confirmation, in its footer
    f.imports.confirm = true;
    let output = f.settle();
    let texts: Vec<String> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    for label in [
        aurora_i18n::tr!("import-pay-and-upload", cost = 40),
        aurora_i18n::tr!("import-confirm-sound-pieces", count = 4),
    ] {
        assert!(texts.iter().any(|text| text.contains(&label)), "missing label: {label}");
    }
}

#[test]
fn confirmation_mentions_shared_textures_only_when_a_checked_material_reuses_them() {
    let mut f = Fixture::new();
    let map = LocalImage {
        path: None,
        key: Uuid::new_v4(),
        name: "Shared".into(),
        pixels: crate::imports::tests::image(4, 4),
        asset: None,
        empty_alpha: false,
        from_group: false,
        stored: None,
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
    // the window's inline confirmation: the note only while the material
    // that reuses the picture is checked
    for (selected, shared) in [(true, true), (false, false)] {
        f.imports.confirm = true;
        f.imports.entries[1].selected = selected;
        let output = f.settle();
        assert!(f.imports.confirm, "the confirmation stays open");
        assert_eq!(
            output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.text().contains(aurora_i18n::tr!("import-confirm-shared-textures")))),
            shared
        );
    }
}

#[test]
fn unified_import_add_files_requests_the_picker_only_after_an_explicit_click() {
    let mut f = Fixture::new();
    let output = f.settle();
    let pos = text_position(&output, aurora_i18n::tr!("import-add-files")) + egui::vec2(5.0, 5.0);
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
fn clearing_the_queue_asks_then_removes_hidden_and_unchecked_drafts_without_removing_local_previews() {
    // Clear queue asks first ("Clear 3?"), the second press clears
    fn click_clear(f: &mut Fixture) -> Vec<Uuid> {
        f.ctx
            .data_mut(|data| data.remove::<egui::Rect>(egui::Id::unique("import_queue_clear")));
        f.settle();
        let Some(rect) = f
            .ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique("import_queue_clear")))
        else {
            return Vec::new();
        };
        let pos = rect.center();
        let mut removed = Vec::new();
        for pressed in [true, false, true, false] {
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
    // every upload row goes, unchecked and filtered-out ones included; a
    // local preview stays, it may be on an object or the avatar
    let mut uploads = ids.clone();
    let mut removed = click_clear(&mut f);
    removed.sort();
    uploads.sort();
    assert_eq!(removed, uploads);

    f.imports.pending_files = Some(Uuid::new_v4());
    assert!(click_clear(&mut f).is_empty(), "wait for the file loader before clearing the queue");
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
    // a fix of the checks card undone meanwhile (it clears the baseline and
    // asks again): this card's fix is still on, and keeps its Undo once
    // the new figures come
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.one_press_undo();
        draft.auto_quote = false;
        draft.quote = Some(quote_with(0.4));
    }
    let output = f.settle();
    text_position(&output, aurora_i18n::tr!("import-check-undo"));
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

/// Calculate price pressed by hand answers for more than the fixes: the
/// Land impact card's Undo ends with its answer; a fix pressed after it
/// starts a history of its own.
#[test]
fn calculate_price_by_hand_ends_the_land_impact_undo_and_a_new_fix_starts_again() {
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
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        // as Calculate price pressed by hand leaves it
        draft.priced_by_hand = true;
        draft.fix_baseline = None;
        draft.quote = Some(quote_with(0.4));
    }
    let output = f.settle();
    assert!(!has_text(&output, aurora_i18n::tr!("import-check-undo")), "the history ended");
    let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
        panic!("mesh fixture");
    };
    draft.one_press_fix();
    assert!(!draft.priced_by_hand, "a new fix starts a history of its own");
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
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.invalidate_quote();
        draft.prepared = Some(Arc::new(crate::imports::mesh::prepare(draft).expect("shape")));
        draft.pending = Some(Uuid::new_v4());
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

/// The preview expanded takes the settings' room beside the queue, the
/// price moving over Options under the queue; Esc, a question of the footer
/// and Options each bring the settings back.
#[test]
fn the_expanded_preview_takes_the_settings_room_until_esc_a_question_or_options() {
    let mut f = Fixture::new();
    f.settle();
    let column = |f: &Fixture| {
        f.ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("import_preview_column")))
            .expect("preview column")
    };
    let rect = |f: &Fixture, key: &str| f.ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(key))).expect(key);
    let beside = column(&f);
    let options = rect(&f, "import_options_button");
    let expand = |f: &mut Fixture| {
        f.imports.preview_expanded = true;
        for _ in 0..30 {
            f.frame(Vec::new());
        }
    };
    expand(&mut f);
    let wide = column(&f);
    assert_eq!(wide.right(), beside.right(), "the preview keeps its right edge");
    assert!(
        wide.left() < beside.left() - 300.0,
        "the preview takes the settings' room: {wide:?} from {beside:?}"
    );
    let price = rect(&f, "import_footer_price");
    let under = rect(&f, "import_options_button");
    assert!(price.bottom() <= under.top(), "the price over Options");
    assert!(price.right() <= wide.left() + 1.0, "the price under the queue");
    assert!((under.left() - options.left()).abs() < 1.0, "Options stays where it was");
    // Esc brings the settings back, and the app leaves it to the window
    assert!(f.imports.takes_escape(&f.ctx));
    f.frame(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(!f.imports.preview_expanded, "Esc");
    assert!(!f.imports.takes_escape(&f.ctx), "the next Esc is the world's");
    assert!(f.imports.open, "Esc only sets the preview back: the window stays");
    for _ in 0..30 {
        f.frame(Vec::new());
    }
    assert_eq!(column(&f), beside, "back beside the settings");
    // closed while expanded: it opens again beside the settings
    expand(&mut f);
    f.imports.window_closed();
    assert!(!f.imports.preview_expanded, "closed");
    // the footer's question needs its whole width
    expand(&mut f);
    f.imports.confirm = true;
    f.frame(Vec::new());
    assert!(!f.imports.preview_expanded, "a question of the footer");
    f.imports.confirm = false;
    // Options opens the settings' page
    expand(&mut f);
    f.imports.tab = Tab::Permissions;
    f.frame(Vec::new());
    assert!(!f.imports.preview_expanded, "Options");
    f.imports.tab = Default::default();
    // a row whose preview has no expand button (the texture)
    expand(&mut f);
    let texture = f.imports.entries[1].id;
    f.click_row(texture);
    f.frame(Vec::new());
    assert_eq!(f.imports.active, Some(texture));
    assert!(!f.imports.preview_expanded, "a texture's preview has no button to set it back");
    // a message, in the price's place where the queue has no room for
    // both, over the button and whole (its line's room is added)
    let mesh = f.imports.entries[0].id;
    f.click_row(mesh);
    f.frame(Vec::new());
    f.imports.message = "Something went wrong".into();
    f.ctx
        .data_mut(|d| d.remove::<egui::Rect>(egui::Id::unique("import_footer_message")));
    expand(&mut f);
    let message = rect(&f, "import_footer_message");
    let options = rect(&f, "import_options_button");
    assert!(
        message.bottom() < options.top() && message.height() > 10.0,
        "{message:?} over {options:?}"
    );
    assert!(message.top() > column(&f).top() + 400.0, "in the footer: {message:?}");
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

/// Upload all takes the checked drafts the category strip hides too: the
/// confirmation says how many, and none when nothing is hidden.
#[test]
fn the_confirmation_counts_the_checked_drafts_the_filter_hides() {
    let mut f = Fixture::new();
    let sound = Entry::new(
        "track.wav".into(),
        Ok(Source::Sound(Arc::new(Sound {
            source_channels: 1,
            source_bits: Some(16),
            mono: vec![0.0; 44100],
        }))),
        Default::default(),
    );
    let texture = f.imports.entries.remove(1);
    f.imports.entries = vec![texture, sound];
    f.imports.demo_started = true;
    f.imports.confirm = true;
    // named, not only counted
    let note = aurora_i18n::tr!("import-confirm-hidden", count = 1, names = f.imports.entries[1].name.clone());
    let shown = |f: &mut Fixture| {
        f.settle()
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains(note.as_str())))
    };
    // Import textures: the sound is hidden, still checked
    let sound_type = Imports::type_index(Imports::type_choice(&f.imports.entries[1])).expect("a type");
    f.imports.type_filters = [true; 5];
    f.imports.type_filters[sound_type] = false;
    assert!(shown(&mut f), "the hidden sound is counted");
    f.imports.type_filters = [true; 5];
    assert!(!shown(&mut f), "nothing hidden, nothing said");
}

/// A sound's player card has no stage under it: it sits on the preview
/// column's edges like the other types' stages, its top on the queue's top
/// row (human request, round 15 test).
#[test]
fn the_sound_player_card_starts_on_the_preview_column_top() {
    let mut f = Fixture::new();
    let sound = Entry::new(
        "track.wav".into(),
        Ok(Source::Sound(Arc::new(Sound {
            source_channels: 1,
            source_bits: Some(16),
            mono: vec![0.0; 3 * 44100],
        }))),
        Default::default(),
    );
    let id = sound.id;
    f.imports.entries.push(sound);
    f.settle();
    f.click_row(id);
    f.settle();
    let column = f.rect("import_preview_column");
    let card = f.rect("import_sound_preview_card");
    assert_eq!(card.top(), column.top());
    assert_eq!((card.left(), card.right()), (column.left(), column.right()));
    assert_eq!(card.top(), f.rect("import_queue_top_row").top(), "on the queue's top row");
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

/// An unknown fee is said so, and Pay waits: never "Pay L$ 0".
#[test]
fn an_unknown_fee_is_never_shown_as_zero() {
    let mut f = Fixture::new();
    let mut sound = Entry::new(
        "track.wav".into(),
        Ok(Source::Sound(Arc::new(Sound {
            source_channels: 1,
            source_bits: Some(16),
            mono: vec![0.0; 44100],
        }))),
        Default::default(),
    );
    // a range that cannot go up: no fee can be counted
    sound.sound.options.end = Some(0.0);
    f.imports.entries.push(sound);
    f.imports.demo_started = true;
    f.imports.confirm = true;
    f.imports.type_filters = [true; 5];
    let texts: Vec<String> = f
        .settle()
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|text| text == aurora_i18n::tr!("import-pay-unknown")), "{texts:?}");
    let zero = aurora_i18n::tr!("import-pay-and-upload", cost = 0);
    assert!(!texts.contains(&zero), "no Pay L$ 0");
}

/// Past five hidden drafts, every name is under the pointer on the note.
#[test]
fn every_hidden_draft_is_named_in_the_confirmation() {
    let mut f = Fixture::new();
    let texture = f.imports.entries.remove(1);
    let sounds: Vec<Entry> = (0..7)
        .map(|i| {
            Entry::new(
                format!("track{i}.wav").into(),
                Ok(Source::Sound(Arc::new(Sound {
                    source_channels: 1,
                    source_bits: Some(16),
                    mono: vec![0.0; 44100],
                }))),
                Default::default(),
            )
        })
        .collect();
    let names: Vec<String> = sounds.iter().map(|entry| entry.name.clone()).collect();
    f.imports.entries = std::iter::once(texture).chain(sounds).collect();
    f.imports.demo_started = true;
    f.imports.confirm = true;
    let sound_type = Imports::type_index(Imports::type_choice(&f.imports.entries[1])).expect("a type");
    f.imports.type_filters = [true; 5];
    f.imports.type_filters[sound_type] = false;
    f.settle();
    let note = f.rect("import_confirm_hidden");
    // (the test's clock does not run: the tip shows at once)
    f.ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let mut texts = Vec::new();
    for _ in 0..4 {
        let (output, _) = f.frame(vec![egui::Event::PointerMoved(note.center())]);
        texts = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>();
    }
    let all = texts.join("\n");
    for name in &names {
        assert!(all.contains(name.as_str()), "{name} named: {all}");
    }
}

/// The texture size menu offers the Global setting first, checked while the
/// row follows it; a size is checked only once the row picked it.
#[test]
fn the_texture_size_menu_can_follow_the_global_setting_again() {
    let options = aurora_assets::import_texture::Options::default();
    let tiles = type_cards::size_tiles(2048, 2048, options, false);
    let current = (2048, 2048);
    let choices = type_cards::size_choices(ImageSizeLimit::Default, &tiles, current);
    assert_eq!(choices[0], (ImageSizeLimit::Default, true), "Global setting, checked");
    assert!(choices[1..].iter().all(|(_, checked)| !checked), "no size pinned");
    let choices = type_cards::size_choices(ImageSizeLimit::Size2048, &tiles, current);
    assert_eq!(choices[0], (ImageSizeLimit::Default, false));
    assert!(choices.contains(&(ImageSizeLimit::Size2048, true)), "the size picked");
}

/// A fix's price goes out even when another row is shown: the row not
/// shown gets no preview, so its preview's delay never ends.
#[test]
fn a_fix_asks_for_its_price_when_another_row_is_shown() {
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
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        draft.quote = Some(quote_with(2.31));
        draft.one_press_fix();
        draft.invalidate_quote();
    }
    f.imports.entries[0].preview_not_before = Some(std::time::Instant::now());
    f.imports.active = Some(f.imports.entries[1].id);
    let mut actions = Vec::new();
    for _ in 0..3 {
        actions.extend(f.frame(Vec::new()).1);
    }
    assert!(
        actions.iter().any(|a| matches!(a, Action::Quote(e) if *e == id)),
        "the mesh's price is asked for"
    );
}

/// A fix's Undo stays when the new price comes back without the weights
/// (no physics cost): the card shows "?", and Undo still takes the fix back.
#[test]
fn a_fix_keeps_its_undo_when_the_reply_has_no_weights() {
    let mut f = Fixture::new();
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
    let pos = text_position(&output, aurora_i18n::tr!("import-li-fix-physics-action")) + Vec2::new(5.0, 5.0);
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
    {
        let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
            panic!("mesh fixture");
        };
        assert_ne!(draft.options.physics_source, 3, "the fix is on");
        // Second Life answers with a price and no physics cost
        let mut quote = quote_with(0.4);
        if let aurora_llsd::Llsd::Map(map) = &mut quote.data {
            map.remove("physics_cost");
        }
        draft.quote = Some(quote);
        draft.pending = None;
        draft.auto_quote = false;
    }
    f.imports.entries[0].preview_not_before = None;
    let output = f.settle();
    assert!(has_text(&output, "?"), "no figures without the weights");
    assert!(has_text(&output, aurora_i18n::tr!("import-check-undo")), "Undo stays");
}

/// Calculate price pressed in the frame a fix's own request goes out asks
/// once for that mesh: a second request would retire the first.
#[test]
fn calculate_price_with_a_fix_s_request_asks_once() {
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
    let id = f.imports.entries[0].id;
    f.imports.active = Some(f.imports.entries[1].id);
    let output = f.settle();
    let pos = text_position(&output, aurora_i18n::tr!("import-calculate-price")) + Vec2::new(5.0, 5.0);
    let press = |pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    f.frame(press(true));
    // the fix's own request comes due in the frame of the click
    if let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source {
        draft.auto_quote = true;
    }
    let actions = f.frame(press(false)).1;
    let quotes = actions.iter().filter(|a| matches!(a, Action::Quote(e) if *e == id)).count();
    assert_eq!(quotes, 1, "one request for the mesh");
    let Some(Source::Mesh(draft)) = &f.imports.entries[0].source else {
        panic!("mesh fixture");
    };
    assert!(draft.priced_by_hand, "priced by hand: the Land impact history ends with the answer");
}

/// The footer's spinner is for work under way: a mesh off screen whose
/// preview's delay will never run (no preview job for it) is not being
/// checked; the shown row's delay is.
#[test]
fn an_unshown_mesh_s_preview_delay_is_not_work_under_way() {
    let mut f = Fixture::new();
    f.settle();
    let id = f.imports.entries[0].id;
    f.imports.entries[0].preview_not_before = Some(std::time::Instant::now());
    f.imports.entries[0].preview_pending = false;
    if let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source {
        draft.prepared = None;
        draft.pending = None;
        draft.quote = None;
    }
    let work = |f: &Fixture| {
        let selected: Vec<&Entry> = f.imports.entries.iter().filter(|e| e.id == id).collect();
        super::studio::mesh_work(&f.imports, &selected)
    };
    f.imports.active = Some(f.imports.entries[1].id);
    assert_eq!(work(&f), (false, false, false), "nothing runs for it");
    f.imports.active = Some(id);
    assert_eq!(work(&f), (false, true, false), "its shape is on its way");
}

/// A row shown in the world through its twin carries the queue's dot; the
/// queue finds the shown rows once (`Imports::shown_rows`).
#[test]
fn a_row_shown_in_the_world_carries_its_dot_in_the_queue() {
    let mut f = Fixture::new();
    let violet = f.theme.palette().violet_light;
    let dots = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, egui::Shape::Circle(c) if (c.radius - 3.5).abs() < 0.01 && c.fill == violet))
            .count()
    };
    let before = dots(&f.settle());
    let row = f.imports.entries[0].id;
    let twin = f.imports.ensure_twin(row).expect("twin");
    f.imports.local_targets.insert(
        Uuid::from_u128(1),
        crate::imports::local::Target {
            entry: twin,
            model: 0,
            use_scale: false,
            scene: false,
        },
    );
    assert_eq!(dots(&f.settle()), before + 1, "its dot");
}

#[test]
fn the_footers_message_never_runs_under_its_price_or_its_button() {
    let error = "photo 023.png changed or is no longer there since it was imported. Reload the file before uploading it.";
    let least = super::studio::MIN_SIZE.x;
    for failed in [true, false] {
        for width in [least, 980.0, 1340.0] {
            let mut f = Fixture::new();
            f.imports.demo_started = true;
            f.world.balance = Some(1000);
            f.imports.entries.remove(0);
            f.imports.active = Some(f.imports.entries[0].id);
            f.imports.message = error.into();
            if failed {
                f.imports.entries[0].status = Status::Error(error.into());
            }
            f.settle();
            widgets::size_floater(&f.ctx, WINDOW, Vec2::new(width, 700.0));
            f.settle();
            // only what the last frame draws
            for key in ["import_footer_message", "import_footer_price"] {
                f.ctx.data_mut(|d| d.remove::<egui::Rect>(egui::Id::unique(key)));
            }
            f.frame(Vec::new());
            let message = f.rect("import_footer_message");
            let price = f.ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("import_footer_price")));
            let (button, ..) = f
                .ctx
                .data(|d| d.get_temp::<(egui::Rect, egui::Rect, bool)>(egui::Id::unique("import_upload_action")))
                .expect("the upload button");
            let case = format!("failed {failed}, {width} wide: {message:?}, {price:?}, {button:?}");
            assert!(message.width() > 80.0, "the message can be read: {case}");
            assert!(message.right() <= button.left(), "clear of the button: {case}");
            if let Some(price) = price {
                assert!(message.right() <= price.left(), "clear of the price: {case}");
            }
            assert!(failed || price.is_some(), "a price always shows: {case}");
            assert!(!failed || width > 1000.0 || price.is_none(), "the reason gives way: {case}");
            // the message gone, the price or its reason stays clear of
            // Options, in large letters too
            f.imports.message.clear();
            f.theme.apply(&f.ctx, 1.6);
            f.settle();
            let (price, options) = (f.rect("import_footer_price"), f.rect("import_options_button"));
            assert!(
                price.width() > 20.0 && price.left() >= options.right(),
                "clear of Options: {case}, {price:?}, {options:?}"
            );
        }
    }
}

/// Upload all greyed by the balance says so beside the price, with the quick
/// import's sentence, and only then.
#[test]
fn a_balance_too_low_is_said_beside_the_price() {
    let short = aurora_i18n::tr!("import-insufficient-balance");
    let mut f = Fixture::new();
    f.imports.demo_started = true;
    f.imports.entries.remove(0);
    let texture = f.imports.entries[0].id;
    f.imports.active = Some(texture);
    let price = |f: &mut Fixture, cost: i32| {
        for large in [false, true] {
            f.imports.cost_overrides.insert((Kind::Texture, large), cost);
        }
    };
    // (the sentence shown, Upload all enabled)
    let look = |f: &mut Fixture, balance: Option<i32>| {
        f.world.balance = balance;
        let output = f.settle();
        let (.., enabled) = f
            .ctx
            .data(|d| d.get_temp::<(egui::Rect, egui::Rect, bool)>(egui::Id::unique("import_upload_action")))
            .expect("the upload button");
        (has_text(&output, short), enabled)
    };
    price(&mut f, 40);
    assert_eq!(look(&mut f, Some(39)), (true, false), "one L$ short");
    assert_eq!(look(&mut f, Some(40)), (false, true), "just enough");
    assert_eq!(look(&mut f, None), (false, false), "not known yet");
    // nothing chosen: nothing to pay
    f.imports.entries[0].selected = false;
    assert_eq!(look(&mut f, Some(39)), (false, false), "unchecked");
    f.imports.entries[0].selected = true;
    // what went wrong comes first
    let error = "Something went wrong";
    f.imports.message = error.into();
    assert_eq!(look(&mut f, Some(39)), (false, false), "another message");
    assert!(has_text(&f.settle(), error));
    f.imports.message.clear();
    price(&mut f, 0);
    assert_eq!(look(&mut f, Some(0)), (false, true), "free");
}

#[test]
fn a_balance_too_low_has_its_line_over_the_price_beside_an_expanded_preview() {
    let mut f = Fixture::new();
    f.imports.demo_started = true;
    f.imports.entries.truncate(1);
    let Some(Source::Mesh(draft)) = &mut f.imports.entries[0].source else {
        panic!("mesh")
    };
    let quote = quote_with(2.31);
    let cost = quote.cost;
    draft.quote = Some(quote);
    f.imports.active = Some(f.imports.entries[0].id);
    f.settle();
    f.imports.preview_expanded = true;
    let mut rows = |balance: i32| {
        f.world.balance = Some(balance);
        for key in ["import_footer_message", "import_footer_price"] {
            f.ctx.data_mut(|d| d.remove::<egui::Rect>(egui::Id::unique(key)));
        }
        for _ in 0..30 {
            f.frame(Vec::new());
        }
        let message = f.ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("import_footer_message")));
        (message, f.rect("import_footer_price"), f.rect("import_options_button"))
    };
    let (message, price, options) = rows(cost - 1);
    let message = message.expect("the sentence");
    let case = format!("{message:?}, {price:?}, {options:?}");
    assert!(message.height() > 10.0 && message.width() > 80.0, "it can be read: {case}");
    assert!(message.bottom() <= price.top() + 1.0, "over the price: {case}");
    assert!(price.bottom() <= options.top(), "both over Options: {case}");
    let (message, after, _) = rows(cost);
    assert!(message.is_none(), "enough");
    assert!((after.top() - price.top()).abs() < 1.0, "the price stays: {after:?}, {case}");
}

#[test]
fn the_footers_shortened_message_shows_whole_once_under_the_pointer() {
    let error = "photo 023.png changed or is no longer there since it was imported. Reload the file before uploading it.";
    let mut f = Fixture::new();
    f.ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    f.imports.demo_started = true;
    f.imports.message = error.into();
    f.settle();
    widgets::size_floater(&f.ctx, WINDOW, Vec2::new(super::studio::MIN_SIZE.x, 700.0));
    f.settle();
    let at = f.rect("import_footer_message").center();
    f.frame(vec![egui::Event::PointerMoved(at)]);
    let output = f.settle();
    let drawn = |cut: bool| {
        let shapes = output.shapes.iter();
        shapes
            .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == error && t.galley.elided == cut))
            .count()
    };
    assert_eq!(drawn(true), 1, "cut short in the footer");
    assert_eq!(drawn(false), 1, "whole, in one tip");
}

#[test]
fn the_footers_message_keeps_a_sign_beside_the_price_in_a_short_row() {
    // The message's and the price's room is what the row's words leave, so
    // it depends on the interface language, which is process-wide and
    // follows the PC's by default: English in the CI, French on a French PC,
    // where "Tout envoyer" is wider than "Upload all": the message is its
    // sign from 160 % letters, and at 200 % a price of five figures is cut
    // short too, whole under the pointer. Run alone and check each language
    // with its own widths. Japanese is left out: the tests' fonts do not
    // have its letters.
    const ALONE: &str = "AURORA_TEST_IMPORT_FOOTER_SIGN_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let path = concat!(module_path!(), "::the_footers_message_keeps_a_sign_beside_the_price_in_a_short_row");
        let (_, name) = path.split_once("::").expect("test module path");
        let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args([name, "--exact", "--test-threads=1"])
            .env(ALONE, "1")
            .output()
            .expect("the test binary starts");
        let stdout = String::from_utf8_lossy(&run.stdout);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "the run in each language failed:\n{stdout}\n{stderr}");
        assert!(stdout.contains("1 passed"), "the run in each language ran this test:\n{stdout}");
        return;
    }
    // letters, price, then in English and in French: the message as its
    // sign, the price whole
    let cases = [
        (1.0, 960, [(false, true), (false, true)]),
        (1.6, 960, [(false, true), (true, true)]),
        (2.0, 20_000, [(true, true), (true, false)]),
        (2.0, 1_000_000, [(true, false), (true, false)]),
    ];
    for (column, language) in ["en", "fr"].into_iter().enumerate() {
        aurora_i18n::select(language, None);
        assert_eq!(aurora_i18n::language(), language);
        for (letters, cost, expected) in cases {
            let (sign, whole) = expected[column];
            footer_message_in_a_short_row(language, letters, cost, sign, whole);
        }
    }
}

/// One case of the test above, in the current language.
fn footer_message_in_a_short_row(language: &str, letters: f32, cost: i32, sign: bool, whole: bool) {
    let error = "photo 023.png changed or is no longer there since it was imported. Reload the file before uploading it.";
    let mut f = Fixture::new();
    f.theme.apply(&f.ctx, letters);
    f.ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    // the queue folded to its rail: the shortest row
    f.ctx
        .data_mut(|d| d.insert_persisted(egui::Id::unique("import_queue_width"), 64.0_f32));
    f.imports.demo_started = true;
    f.world.balance = Some(1_000_000);
    f.imports.entries.remove(0);
    f.imports.active = Some(f.imports.entries[0].id);
    f.imports.message = error.into();
    for large in [false, true] {
        f.imports.cost_overrides.insert((Kind::Texture, large), cost);
    }
    f.settle();
    widgets::size_floater(&f.ctx, WINDOW, Vec2::new(super::studio::MIN_SIZE.x, 700.0));
    f.settle();
    let (options, message, price) = (
        f.rect("import_options_button"),
        f.rect("import_footer_message"),
        f.rect("import_footer_price"),
    );
    let case = format!("{language}, {letters}, L$ {cost}: {options:?}, {message:?}, {price:?}");
    assert!(
        message.left() >= options.right() && message.right() <= price.left(),
        "clear of both: {case}"
    );
    assert_eq!(message.width() <= 18.0, sign, "words, or their sign: {case}");
    f.frame(vec![egui::Event::PointerMoved(message.center())]);
    let output = f.settle();
    let texts: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t),
            _ => None,
        })
        .collect();
    let tips = texts.iter().filter(|t| t.galley.text() == error && !t.galley.elided).count();
    assert_eq!(tips, 1, "the whole message, once: {case}");
    let priced = texts
        .iter()
        .find(|t| t.galley.text() == format!("L$ {cost}") && price.contains(t.visual_bounding_rect().center()))
        .expect("the price");
    assert_eq!(!priced.galley.elided, whole, "the price whole: {case}");
    let word = aurora_i18n::tr!("import-options");
    assert!(
        texts.iter().all(|t| t.galley.text() != word || !t.galley.elided),
        "Options whole: {case}"
    );
}

/// The second word is about as wide as the Japanese one, whose letters the
/// fonts of the tests do not have.
#[test]
fn options_is_whole_beside_a_folded_queue_in_large_letters() {
    use super::studio::{OPTIONS_LEFT, OPTIONS_RIGHT, options_width};
    for letters in [1.0, 1.6, 2.0] {
        for word in ["Options", "Parametres"] {
            let f = Fixture::new();
            f.theme.apply(&f.ctx, letters);
            // what `options_button` leaves its word
            let mut cut = true;
            let output = f.ctx.run_ui(Default::default(), |ui| {
                let room = options_width(ui, word) - OPTIONS_LEFT - OPTIONS_RIGHT;
                cut = widgets::paint_elided(
                    ui,
                    word,
                    egui::pos2(0.0, 20.0),
                    room,
                    egui::FontId::proportional(13.0),
                    egui::Color32::WHITE,
                );
            });
            crate::ui::login::test_output(output);
            assert!(!cut, "{word} at {letters}");
        }
    }
}
