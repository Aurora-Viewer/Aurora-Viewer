use super::*;
use crate::imports::tests::image;
use aurora_net::inventory::InvFolder;

struct Fixture {
    imports: Imports,
    world: crate::world::World,
    inventory: crate::ui::inventory::InventoryPreferences,
    prefs: Preferences,
    prices: Prices,
    ctx: egui::Context,
    jobs: crate::scene::jobs::Jobs,
}

fn fixture(price: i32) -> Fixture {
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.inventory.root = Uuid::from_u128(1);
    world.inventory.created_folders(vec![InvFolder {
        id: world.inventory.root,
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    world.balance = Some(1000);
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    Fixture {
        imports: Imports::default(),
        world,
        inventory: Default::default(),
        prefs: Preferences::default(),
        prices: Prices {
            texture: Some(price),
            large_texture: Some(price * 4),
            sound: Some(price),
            animation: Some(price),
        },
        ctx: egui::Context::default(),
        jobs,
    }
}

fn texture(name: &str, side: u32) -> Entry {
    Entry::new(name.into(), Ok(Source::Texture(image(side, side))), Default::default())
}

impl Fixture {
    /// The quick import of `choice` given `entries` by its file chooser.
    fn pick(&mut self, choice: Choice, entries: Vec<Entry>) -> Vec<Uuid> {
        let request = Uuid::new_v4();
        self.imports.pending_files = Some(request);
        self.imports.quick = Some(Quick {
            choice,
            request,
            ids: None,
            ask: None,
            sent: false,
            shown: 0,
        });
        let ids = entries.iter().map(|entry| entry.id).collect();
        self.imports.tx.send(Worker::Loaded(request, entries)).expect("loaded");
        self.frame();
        ids
    }

    fn frame(&mut self) {
        self.imports.poll(&self.ctx, &self.jobs, &self.world, &self.inventory);
        self.imports
            .advance_quick(&self.ctx, &self.world, &self.inventory, &self.prefs, &self.prices);
    }

    fn answer(&mut self, answer: Answer) {
        self.imports.answer_quick(
            answer,
            &self.ctx,
            &self.jobs,
            &self.world,
            &self.inventory,
            &self.prefs,
            &self.prices,
        );
    }

    fn ask(&self) -> Option<Ask> {
        self.imports.quick.as_ref().and_then(|quick| quick.ask)
    }

    /// The entries the upload took, in its queue.
    fn sent(&self) -> Vec<Uuid> {
        self.imports
            .current
            .iter()
            .map(|(_, step)| step)
            .chain(&self.imports.queue)
            .filter_map(|step| step.entry)
            .collect()
    }
}

fn material(name: &str, side: u32) -> Entry {
    let map = files::local_image((*image(side, side)).clone(), "Map".into());
    let source = Source::Material {
        value: Default::default(),
        images: Box::new([Some(map), None, None, None]),
    };
    Entry::new(name.into(), Ok(source), Default::default())
}

#[test]
fn paid_files_ask_their_price_once_and_go_up_alone() {
    let mut f = fixture(10);
    // a texture already in the import list stays there, selected
    let listed = texture("listed.png", 16);
    let listed_id = listed.id;
    f.imports.entries.push(listed);
    let picked = f.pick(Choice::Texture, vec![texture("a.png", 16), texture("b.png", 16)]);
    assert_eq!(
        f.ask(),
        Some(Ask::Price {
            count: 2,
            cost: 20,
            sound_pieces: None
        })
    );
    assert!(!f.imports.busy(), "nothing sent before the answer");
    assert!(!f.imports.open, "no list");
    f.answer(Answer::Upload(None));
    assert!(f.imports.busy());
    let mut sent = f.sent();
    sent.sort();
    let mut expected = picked.clone();
    expected.sort();
    assert_eq!(sent, expected, "the files picked, not the list's");
    let listed = f.imports.entries.iter().find(|entry| entry.id == listed_id).expect("kept");
    assert!(listed.selected && matches!(listed.status, Status::Ready));
}

#[test]
fn free_files_go_up_at_once() {
    let mut f = fixture(0);
    f.pick(Choice::Texture, vec![texture("a.png", 16)]);
    assert_eq!(f.ask(), None);
    assert!(f.imports.busy(), "sent without a question");
}

#[test]
fn images_that_could_be_2048_ask_the_size_with_both_prices() {
    for (large, maximum) in [(false, 1024), (true, 2048)] {
        let mut f = fixture(10);
        f.pick(Choice::Texture, vec![texture("big.png", 2048), texture("small.png", 16)]);
        assert_eq!(
            f.ask(),
            Some(Ask::Size {
                count: 2,
                small: 20,
                large: 50
            })
        );
        f.answer(Answer::Upload(Some(large)));
        assert!(f.imports.busy());
        let big = f.imports.entries.iter().find(|entry| entry.name == "big").expect("big");
        assert_eq!(f.imports.options(big).max_width, maximum);
    }
    // free too: the size is still a question
    let mut f = fixture(0);
    f.pick(Choice::Texture, vec![texture("big.png", 2048)]);
    assert_eq!(
        f.ask(),
        Some(Ask::Size {
            count: 1,
            small: 0,
            large: 0
        })
    );
}

#[test]
fn free_images_can_go_up_at_2048_without_the_question() {
    for (price, asked) in [(0, false), (10, true)] {
        let mut f = fixture(price);
        f.prefs.quick_free_full_size = true;
        f.pick(Choice::Texture, vec![texture("big.png", 2048)]);
        assert_eq!(f.ask().is_some(), asked, "price {price}");
        assert_eq!(f.imports.busy(), !asked);
        if !asked {
            let big = f.imports.entries.iter().find(|entry| entry.name == "big").expect("big");
            assert_eq!(f.imports.options(big).max_width, 2048);
        }
    }
}

#[test]
fn cancelling_takes_the_files_picked_out_of_the_queue() {
    let mut f = fixture(10);
    let listed = texture("listed.png", 16);
    f.imports.entries.push(listed);
    let picked = f.pick(Choice::Texture, vec![texture("a.png", 16)]);
    f.answer(Answer::Cancel);
    assert!(f.imports.quick.is_none());
    assert!(!f.imports.busy());
    assert_eq!(f.imports.entries.len(), 1, "the list's file stays");
    assert!(f.imports.entries.iter().all(|entry| !picked.contains(&entry.id)));
}

#[test]
fn a_chooser_closed_with_nothing_ends_the_quick_import() {
    let mut f = fixture(10);
    let request = Uuid::new_v4();
    f.imports.quick = Some(Quick {
        choice: Choice::Texture,
        request,
        ids: None,
        ask: None,
        sent: false,
        shown: 0,
    });
    f.imports.pending_files = Some(request);
    f.frame();
    assert!(f.imports.quick.is_some(), "the chooser is still open");
    f.imports.pending_files = None;
    f.frame();
    assert!(f.imports.quick.is_none());
}

#[test]
fn what_cannot_go_up_as_it_is_opens_its_window() {
    // a file that failed to read
    let mut f = fixture(10);
    let broken = Entry::new("broken.png".into(), Err("unreadable".into()), Default::default());
    f.pick(Choice::Texture, vec![texture("a.png", 16), broken]);
    assert!(f.imports.quick.is_none());
    assert!(f.imports.open);
    assert!(!f.imports.busy());
    // a sound longer than the grid takes, to cut in the window
    let mut f = fixture(10);
    let long = Source::Sound(Arc::new(aurora_assets::import_sound::Sound {
        source_channels: 1,
        source_bits: Some(16),
        mono: vec![0.0; 44100 * 40],
    }));
    f.pick(Choice::Sound, vec![Entry::new("long.wav".into(), Ok(long), Default::default())]);
    assert!(f.imports.quick.is_none());
    assert!(f.imports.open);
    // a sound that fits asks its price
    let mut f = fixture(10);
    let short = Source::Sound(Arc::new(aurora_assets::import_sound::Sound {
        source_channels: 1,
        source_bits: Some(16),
        mono: vec![0.0; 44100],
    }));
    f.pick(Choice::Sound, vec![Entry::new("bell.wav".into(), Ok(short), Default::default())]);
    assert_eq!(
        f.ask(),
        Some(Ask::Price {
            count: 1,
            cost: 10,
            sound_pieces: None
        })
    );
}

#[test]
fn quick_sound_piece_count_appears_with_the_price_and_insufficient_balance() {
    let mut f = fixture(10);
    f.world.balance = Some(5);
    let source = Source::Sound(Arc::new(Sound {
        source_channels: 1,
        source_bits: Some(16),
        mono: vec![0.0; 13 * 44100],
    }));
    let mut entry = Entry::new("track.wav".into(), Ok(source.clone()), Default::default());
    entry.sound.options.segment = Some(1.0);
    f.imports
        .entries
        .push(Entry::new("listed.wav".into(), Ok(source), Default::default()));
    f.pick(Choice::Sound, vec![entry]);
    assert_eq!(
        f.ask(),
        Some(Ask::Price {
            count: 1,
            cost: 130,
            sound_pieces: Some(13)
        })
    );

    let theme = crate::theme::Theme::default();
    theme.apply(&f.ctx, 1.0);
    let mut output = egui::FullOutput::default();
    for _ in 0..3 {
        output = f.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                ..Default::default()
            },
            |ui| {
                super::super::ui::show(ui.ctx(), &theme.palette(), &mut f.imports, &mut f.prefs, &f.world, &f.inventory);
            },
        );
        output.textures_delta.clear();
    }
    for label in [
        aurora_i18n::tr!("import-quick-sounds", count = 1, cost = 130),
        aurora_i18n::tr!("import-confirm-sound-pieces", count = 13),
        aurora_i18n::tr!("import-insufficient-balance").to_owned(),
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
fn a_balance_too_low_is_refused_before_anything_is_sent() {
    let mut f = fixture(10);
    f.world.balance = Some(5);
    f.pick(Choice::Texture, vec![texture("a.png", 16)]);
    assert_eq!(
        f.ask(),
        Some(Ask::Price {
            count: 1,
            cost: 10,
            sound_pieces: None
        })
    );
    // the question's OK is greyed out; an answer all the same is refused
    f.answer(Answer::Upload(None));
    assert!(!f.imports.busy());
    assert!(f.imports.quick.is_none());
    assert!(f.imports.open, "the window says why");
}

#[test]
fn the_quick_import_ends_once_its_files_are_uploaded() {
    let mut f = fixture(0);
    let picked = f.pick(Choice::Texture, vec![texture("a.png", 16)]);
    assert!(f.imports.quick.as_ref().is_some_and(|quick| quick.sent));
    // uploaded: the queue retires it
    f.imports.current = None;
    f.imports.queue.clear();
    for entry in f.imports.entries.iter_mut().filter(|entry| picked.contains(&entry.id)) {
        entry.status = Status::Done(Uuid::new_v4());
    }
    f.frame();
    assert!(f.imports.quick.is_none());
    assert!(!f.imports.open);
}

// With the image preview (`Preferences::quick_preview`, off by default).

#[test]
fn picked_images_open_their_preview_when_the_settings_ask_for_it() {
    assert!(!Preferences::default().quick_preview, "off by default");
    let mut f = fixture(10);
    f.prefs.quick_preview = true;
    // a texture already in the import list stays there, selected
    let listed = texture("listed.png", 16);
    let listed_id = listed.id;
    f.imports.entries.push(listed);
    let picked = f.pick(Choice::Texture, vec![texture("a.png", 16), texture("b.png", 16)]);
    assert_eq!(f.ask(), Some(Ask::Preview { count: 2 }));
    let (ids, shown) = f.imports.quick_preview().expect("preview");
    assert_eq!(
        (ids.clone(), shown),
        (picked.clone(), picked[0]),
        "the files picked, the first shown"
    );
    let cost = f
        .imports
        .quick_estimate(&ids, Choice::Texture, &f.prices, None)
        .map(|estimate| estimate.cost);
    assert_eq!(cost, Some(20), "the price of them all");
    assert!(f.imports.entry_visible(picked[0]), "its picture is made");
    assert!(!f.imports.entry_visible(picked[1]));
    f.imports.quick_preview_step(1);
    assert_eq!(f.imports.quick_preview().map(|(_, shown)| shown), Some(picked[1]));
    f.imports.quick_preview_step(1);
    assert_eq!(
        f.imports.quick_preview().map(|(_, shown)| shown),
        Some(picked[1]),
        "stops at the last"
    );
    f.imports.quick_preview_step(-1);
    assert_eq!(f.imports.quick_preview().map(|(_, shown)| shown), Some(picked[0]));
    assert!(!f.imports.busy(), "nothing sent before the answer");
    assert!(!f.imports.open, "no list");
    f.answer(Answer::Upload(None));
    assert!(f.imports.busy(), "sent");
    let listed = f.imports.entries.iter().find(|entry| entry.id == listed_id).expect("listed");
    assert!(listed.selected, "the list's own selection is kept");
}

#[test]
fn free_images_open_the_preview_too_when_the_settings_ask_for_it() {
    let mut f = fixture(0);
    f.prefs.quick_preview = true;
    f.pick(Choice::Texture, vec![texture("a.png", 16)]);
    assert_eq!(f.ask(), Some(Ask::Preview { count: 1 }));
    assert!(!f.imports.busy(), "nothing sent before Upload");
    f.answer(Answer::Upload(None));
    assert!(f.imports.busy());
}

#[test]
fn the_preview_price_follows_the_size_chosen() {
    let mut f = fixture(10);
    f.prefs.quick_preview = true;
    let picked = f.pick(Choice::Texture, vec![texture("big.png", 2048), texture("small.png", 16)]);
    assert_eq!(f.ask(), Some(Ask::Preview { count: 2 }), "in place of the size question");
    for (limit, maximum, cost) in [(ImageSizeLimit::Size1024, 1024, 20), (ImageSizeLimit::Size2048, 2048, 50)] {
        let big = f.imports.entries.iter_mut().find(|entry| entry.name == "big").expect("big");
        big.image_size_limit = limit;
        big.sync_image_size(false);
        let estimate = f.imports.quick_estimate(&picked, Choice::Texture, &f.prices, None);
        assert_eq!(estimate.map(|estimate| estimate.cost), Some(cost));
        let big = f.imports.entries.iter().find(|entry| entry.name == "big").expect("big");
        assert_eq!(f.imports.options(big).max_width, maximum);
    }
    f.answer(Answer::Upload(None));
    assert!(f.imports.busy());
    let big = f.imports.entries.iter().find(|entry| entry.name == "big").expect("big");
    assert_eq!(f.imports.options(big).max_width, 2048, "sent at the size chosen");
}

#[test]
fn free_images_open_the_preview_at_2048_when_both_settings_are_on() {
    for (price, full_size) in [(0, true), (10, false)] {
        let mut f = fixture(price);
        f.prefs.quick_preview = true;
        f.prefs.quick_free_full_size = true;
        f.pick(Choice::Texture, vec![texture("big.png", 2048)]);
        assert_eq!(f.ask(), Some(Ask::Preview { count: 1 }), "price {price}");
        assert!(!f.imports.busy());
        let big = f.imports.entries.iter().find(|entry| entry.name == "big").expect("big");
        let expected = if full_size {
            ImageSizeLimit::Size2048
        } else {
            ImageSizeLimit::Default
        };
        assert_eq!(big.image_size_limit, expected, "price {price}");
    }
}

#[test]
fn the_preview_leaves_materials_and_sounds_as_they_are() {
    let mut f = fixture(0);
    f.prefs.quick_preview = true;
    f.pick(Choice::Material, vec![material("wood.gltf", 16)]);
    assert_eq!(f.ask(), None);
    assert!(f.imports.busy(), "a free material still goes up at once");
}

#[test]
fn a_balance_too_low_is_refused_in_the_preview_too() {
    let mut f = fixture(10);
    f.prefs.quick_preview = true;
    f.world.balance = Some(5);
    f.pick(Choice::Texture, vec![texture("a.png", 16)]);
    assert_eq!(f.ask(), Some(Ask::Preview { count: 1 }));
    // the preview's Upload is greyed out; an answer all the same is refused
    f.answer(Answer::Upload(None));
    assert!(!f.imports.busy());
    assert!(f.imports.quick.is_none());
}

#[test]
fn the_image_preview_shows_the_picture_size_and_price() {
    let mut f = fixture(10);
    f.prefs.quick_preview = true;
    // the window reads the session's prices: the demo's are L$10 an image
    f.imports.demo_started = true;
    f.pick(Choice::Texture, vec![texture("a.png", 16), texture("b.png", 16)]);
    let theme = crate::theme::Theme::default();
    theme.apply(&f.ctx, 1.0);
    let mut output = egui::FullOutput::default();
    for _ in 0..3 {
        output = f.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                super::super::ui::show(ui.ctx(), &theme.palette(), &mut f.imports, &mut f.prefs, &f.world, &f.inventory);
            },
        );
        output.textures_delta.clear();
    }
    let texts: Vec<String> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    for label in [
        aurora_i18n::tr!("import-quick-preview-position", index = 1, count = 2),
        aurora_i18n::tr!("import-texture-size", width = 16, height = 16),
        aurora_i18n::tr!("import-quick-preview-upload", count = 2, cost = 20),
        "a".to_owned(),
    ] {
        assert!(texts.contains(&label), "missing label: {label} in {texts:?}");
    }
}

#[test]
fn the_image_preview_can_be_dragged_around() {
    let mut f = fixture(10);
    f.prefs.quick_preview = true;
    f.pick(Choice::Texture, vec![texture("a.png", 16)]);
    let theme = crate::theme::Theme::default();
    theme.apply(&f.ctx, 1.0);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 900.0));
    let frame = |f: &mut Fixture, events: Vec<egui::Event>| {
        let output = f.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ui| {
                super::super::ui::show(ui.ctx(), &theme.palette(), &mut f.imports, &mut f.prefs, &f.world, &f.inventory);
            },
        );
        crate::ui::login::test_output(output);
        f.ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique("import_quick_ok")))
            .expect("the Upload button")
    };
    for _ in 0..3 {
        frame(&mut f, Vec::new());
    }
    let before = frame(&mut f, Vec::new());
    // the frame's margin, left of the Upload button: free space
    let grab = before.left_center() - egui::vec2(8.0, 0.0);
    let to = grab + egui::vec2(-150.0, 60.0);
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut f, vec![egui::Event::PointerMoved(grab)]);
    frame(&mut f, vec![press(grab, true)]);
    for step in 1..=5 {
        frame(&mut f, vec![egui::Event::PointerMoved(grab + (to - grab) * step as f32 / 5.0)]);
    }
    // while it is dragged the app keeps the cursor in the viewer's window,
    // as for a window dragged by its title (app/window_drag_cursor.rs)
    assert!(crate::ui::layout::take_window_dragged(&f.ctx), "the cursor is kept in the viewer");
    frame(&mut f, vec![press(to, false)]);
    crate::ui::layout::take_window_dragged(&f.ctx);
    let after = frame(&mut f, Vec::new());
    assert!(!crate::ui::layout::take_window_dragged(&f.ctx), "let go, the cursor is free");
    let moved = after.min - before.min;
    assert!((moved - egui::vec2(-150.0, 60.0)).length() < 1.0, "moved by {moved:?}");
    assert_eq!(f.ask(), Some(Ask::Preview { count: 1 }), "still open");
    // pushed far past the left edge, then back by as much: it stops at the
    // edge, and is back where it was grabbed, under the cursor
    let grab = after.left_center() - egui::vec2(8.0, 0.0);
    let far = grab - egui::vec2(2000.0, 0.0);
    frame(&mut f, vec![egui::Event::PointerMoved(grab)]);
    frame(&mut f, vec![press(grab, true)]);
    for step in 1..=5 {
        frame(&mut f, vec![egui::Event::PointerMoved(grab + (far - grab) * step as f32 / 5.0)]);
    }
    frame(&mut f, Vec::new());
    let stopped = frame(&mut f, Vec::new());
    assert!(stopped.min.x > 0.0, "kept on the screen: {stopped:?}");
    for step in 1..=5 {
        frame(&mut f, vec![egui::Event::PointerMoved(far + (grab - far) * step as f32 / 5.0)]);
    }
    frame(&mut f, vec![press(grab, false)]);
    let back = frame(&mut f, Vec::new());
    assert!((back.min - after.min).length() < 1.0, "back under the cursor: {back:?} {after:?}");
}

/// The toolbar's typed button picks without the window (its picker owned by
/// its type, as the window's typed buttons): closing the window cancels only
/// the window's own pickers, and answers its paid confirmation Not now.
#[test]
fn closing_the_import_window_leaves_a_quick_import_chooser_open() {
    for quick in [true, false] {
        let mut f = fixture(10);
        let request = Uuid::new_v4();
        let cancellation = crate::imports::file_picker::Cancellation::default();
        f.imports.pending_files = Some(request);
        f.imports.pending_picker = Some(crate::imports::file_picker::Pending {
            owner: Some(Choice::Texture),
            cancellation: cancellation.clone(),
        });
        if quick {
            f.imports.quick = Some(Quick {
                choice: Choice::Texture,
                request,
                ids: None,
                ask: None,
                sent: false,
                shown: 0,
            });
        }
        f.imports.confirm = true;
        f.imports.window_closed();
        assert_eq!(cancellation.cancelled(), !quick, "quick import: {quick}");
        assert_eq!(f.imports.pending_files.is_some(), quick);
        assert!(!f.imports.confirm);
    }
}

#[test]
fn a_file_the_preview_cannot_read_again_opens_the_window() {
    let mut f = fixture(10);
    f.prefs.quick_preview = true;
    let picked = f.pick(Choice::Texture, vec![texture("a.png", 16), texture("b.png", 16)]);
    assert_eq!(f.ask(), Some(Ask::Preview { count: 2 }));
    f.frame();
    assert!(f.ask().is_some(), "the question stays while its files are good");
    let generation = f.imports.entries[0].preview_generation;
    let changed = stored::Unread::Changed(vec!["a.png".into()]);
    f.imports
        .tx
        .send(Worker::Unreadable(picked[0], generation, changed.clone()))
        .expect("reply");
    f.frame();
    assert!(f.imports.quick.is_none(), "no question without a price");
    assert!(f.imports.open);
    assert_eq!(f.imports.entries.len(), 2, "both stay in the list");
    assert_eq!(f.imports.message, changed.to_string());
}

#[test]
fn the_footer_forgets_a_file_taken_out_with_the_question() {
    let mut f = fixture(10);
    f.prefs.quick_preview = true;
    let picked = f.pick(Choice::Texture, vec![texture("a.png", 16)]);
    let generation = f.imports.entries[0].preview_generation;
    let changed = stored::Unread::Changed(vec!["a.png".into()]);
    f.imports.unreadable(picked[0], generation, changed.clone());
    assert_eq!(f.imports.message, changed.to_string());
    f.answer(Answer::Cancel);
    f.frame();
    assert!(f.imports.entries.is_empty());
    assert!(f.imports.message.is_empty() && f.imports.message_preview.is_none());
}

#[test]
fn an_upload_stopped_by_a_file_before_it_is_paid_for_opens_the_window() {
    let root = std::env::temp_dir().join(format!("aurora-import-quick-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("folder");
    for held in [false, true] {
        let mut f = fixture(10);
        let paths: Vec<_> = (0..3u8)
            .map(|index| {
                let path = root.join(format!("{index}.png"));
                image::RgbImage::from_pixel(16, 16, image::Rgb([index, 0, 0]))
                    .save(&path)
                    .expect("image");
                path
            })
            .collect();
        let prefs = Preferences::default();
        let budget = stored::Budget::of(1);
        let entries = files::load_paths_within(
            paths.clone(),
            Choice::Texture,
            prefs.texture(),
            30,
            &prefs,
            false,
            [true; 5],
            budget,
        );
        assert!(matches!(entries[2].source, Some(Source::Stored(..))));
        let picked = f.pick(Choice::Texture, entries);
        f.answer(Answer::Upload(None));
        let error = if held {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !matches!(f.imports.check, stored::Check::Running(_)) {
                assert!(std::time::Instant::now() < deadline, "the files are looked at");
                f.imports.poll(&f.ctx, &f.jobs, &f.world, &f.inventory);
            }
            let stored::Check::Running(request) = f.imports.check else {
                unreachable!()
            };
            let error = stored::Unread::Held(vec![paths[2].clone()]);
            f.imports.checked(request, vec![(picked[2], error.clone())]);
            error
        } else {
            std::fs::remove_file(&paths[2]).expect("remove");
            stored::Unread::Changed(vec![paths[2].clone()])
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while f.imports.quick.is_some() {
            assert!(std::time::Instant::now() < deadline, "the window opens");
            f.frame();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(f.imports.open, "held: {held}");
        assert_eq!(f.imports.message, error.to_string());
        assert_eq!(f.imports.spent, 0);
        let listed: Vec<_> = f.imports.entries.iter().map(|entry| entry.id).collect();
        assert_eq!(listed, picked, "all stay in the list");
        let failed = matches!(f.imports.entries[2].status, Status::Error(_));
        assert_eq!(failed, !held, "a held file can go up once it is free");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_unreadable_file_leaves_the_queue_with_the_batch_it_came_in() {
    let mut f = fixture(0);
    let uploaded = Entry::new("a.png".into(), Ok(Source::Texture(image(16, 16))), Default::default());
    let mut kept = Entry::new("b.png".into(), Ok(Source::Texture(image(16, 16))), Default::default());
    kept.selected = false;
    let unreadable = Entry::new("notes.txt".into(), Err("unsupported".into()), Default::default());
    let (kept_id, unreadable_id) = (kept.id, unreadable.id);
    f.imports.choice = Choice::Bulk;
    f.imports.entries = vec![uploaded, kept, unreadable];
    // nothing uploaded yet: the unreadable file stays to say why
    f.frame();
    assert_eq!(f.imports.entries.len(), 3);
    // the window's Upload all leaves it out (`start`)
    f.imports.left_out = f.imports.unreadable_rows();
    assert_eq!(f.imports.left_out, [unreadable_id]);
    f.imports.entries[0].status = Status::Done(Uuid::new_v4());
    f.frame();
    // the unchecked draft stays for a later upload; the unreadable file can never upload
    assert_eq!(f.imports.entries.iter().map(|entry| entry.id).collect::<Vec<_>>(), [kept_id]);
}

#[test]
fn an_unreadable_file_being_reloaded_stays_when_a_batch_is_retired() {
    let mut f = fixture(0);
    let uploaded = Entry::new("a.png".into(), Ok(Source::Texture(image(16, 16))), Default::default());
    let mut reloading = Entry::new("fixed.png".into(), Err("unreadable".into()), Default::default());
    // fixed on disk and reloaded: its result needs the entry
    reloading.reloading = true;
    let reloading_id = reloading.id;
    f.imports.entries = vec![uploaded, reloading];
    f.imports.left_out = vec![reloading_id];
    f.imports.entries[0].status = Status::Done(Uuid::new_v4());
    f.frame();
    assert_eq!(f.imports.entries.iter().map(|entry| entry.id).collect::<Vec<_>>(), [reloading_id]);
    // the reload fails: its new error stays to be read
    f.imports.entries[0].reloading = false;
    f.frame();
    assert_eq!(f.imports.entries.iter().map(|entry| entry.id).collect::<Vec<_>>(), [reloading_id]);
}

#[test]
fn the_window_upload_takes_its_unreadable_rows_a_quick_import_none() {
    let mut f = fixture(10);
    f.imports.choice = Choice::Bulk;
    let broken = Entry::new("broken.png".into(), Err("unreadable".into()), Default::default());
    let broken_id = broken.id;
    f.imports.entries = vec![texture("a.png", 16), broken];
    // rows land in the inventory's root, as a load puts them (`Worker::Loaded`)
    f.imports.entries.iter_mut().for_each(|entry| entry.folder = f.world.inventory.root);
    f.frame();
    f.imports.start_confirmed(&f.world, &f.inventory, &f.prefs, &f.prices);
    assert!(f.imports.busy(), "the window's upload starts: {}", f.imports.message);
    assert_eq!(f.imports.left_out, [broken_id]);
    // a quick import's upload records none, even a row the window's kind accepts
    let mut f = fixture(10);
    f.imports.choice = Choice::Texture;
    let mut broken = Entry::new("broken.png".into(), Err("unreadable".into()), Default::default());
    broken.load_choice = Some(Choice::Texture);
    f.imports.entries.push(broken);
    f.pick(Choice::Texture, vec![texture("b.png", 16)]);
    f.answer(Answer::Upload(None));
    assert!(f.imports.busy());
    assert!(f.imports.left_out.is_empty());
}

#[test]
fn a_reload_that_fails_after_the_upload_keeps_its_row() {
    let mut f = fixture(10);
    f.imports.choice = Choice::Bulk;
    let mut broken = Entry::new("broken.png".into(), Err("unreadable".into()), Default::default());
    // Reload pressed before Upload all: the state `load_again` makes
    broken.reloading = true;
    broken.status = Status::Preparing;
    let broken_id = broken.id;
    let uploaded = texture("a.png", 16);
    let uploaded_id = uploaded.id;
    f.imports.entries = vec![uploaded, broken];
    f.imports.entries.iter_mut().for_each(|entry| entry.folder = f.world.inventory.root);
    f.imports.start_confirmed(&f.world, &f.inventory, &f.prefs, &f.prices);
    assert!(f.imports.busy(), "the window's upload starts: {}", f.imports.message);
    assert!(f.imports.left_out.is_empty(), "a row reloading is not left out");
    // a.png goes up while the reload still reads
    f.imports.current = None;
    f.imports.queue.clear();
    for entry in f.imports.entries.iter_mut().filter(|entry| entry.id == uploaded_id) {
        entry.status = Status::Done(Uuid::new_v4());
    }
    f.frame();
    // then the reload fails: its row and its new error stay
    f.imports
        .tx
        .send(Worker::Reloaded(broken_id, Err("still unreadable".into())))
        .expect("reloaded");
    f.frame();
    f.frame();
    let row = f.imports.entries.iter().find(|entry| entry.id == broken_id).expect("kept");
    assert!(matches!(row.status, Status::Error(_)));
}

#[test]
fn a_row_being_reloaded_does_not_hold_back_the_retirement() {
    let mut f = fixture(10);
    f.imports.choice = Choice::Bulk;
    let broken = Entry::new("broken.png".into(), Err("unreadable".into()), Default::default());
    let broken_id = broken.id;
    let mut reloading = Entry::new("again.png".into(), Err("unreadable".into()), Default::default());
    // Reload pressed: `load_again` marks the row Preparing while it reads
    reloading.reloading = true;
    reloading.status = Status::Preparing;
    let reloading_id = reloading.id;
    let uploaded = texture("a.png", 16);
    f.imports.entries = vec![uploaded, broken, reloading];
    f.imports.left_out = vec![broken_id];
    f.imports.entries[0].status = Status::Done(Uuid::new_v4());
    f.frame();
    f.frame();
    let ids: Vec<_> = f.imports.entries.iter().map(|entry| entry.id).collect();
    assert_eq!(ids, [reloading_id], "the left-out row goes, the reloading one stays");
}

#[test]
fn an_unreadable_file_stays_when_another_upload_ends() {
    let mut f = fixture(0);
    // a toolbar quick import the file had no part in
    let uploaded = texture("other.png", 16);
    let unreadable = Entry::new("broken.png".into(), Err("unreadable".into()), Default::default());
    let unreadable_id = unreadable.id;
    f.imports.entries = vec![uploaded, unreadable];
    f.imports.entries[0].status = Status::Done(Uuid::new_v4());
    f.frame();
    assert_eq!(f.imports.entries.iter().map(|entry| entry.id).collect::<Vec<_>>(), [unreadable_id]);
}

#[test]
fn a_reload_that_ends_while_the_price_is_confirmed_stays_unchecked() {
    for confirming in [true, false] {
        let mut f = fixture(10);
        f.imports.choice = Choice::Bulk;
        let broken = Entry::new("broken.png".into(), Err("unreadable".into()), Default::default());
        let id = broken.id;
        f.imports.entries = vec![texture("a.png", 16), broken];
        f.frame();
        let before = f.imports.total(&f.prices);
        assert!(before.is_some_and(|total| total > 0));
        f.imports.confirm = confirming;
        let mut fixed = texture("broken.png", 16);
        fixed.id = id;
        f.imports.tx.send(Worker::Reloaded(id, Ok(vec![fixed]))).expect("reloaded");
        f.frame();
        let row = f.imports.entries.iter().find(|entry| entry.id == id).expect("kept");
        assert!(row.source.is_some(), "the reload is applied");
        if confirming {
            assert!(!row.selected, "the amount asked does not grow by itself");
            assert_eq!(f.imports.total(&f.prices), before);
        } else {
            assert!(row.selected, "its first good load joins the next upload");
            assert_eq!(f.imports.total(&f.prices), before.map(|total| total * 2));
        }
    }
}

#[test]
fn files_dropped_while_a_quick_import_asks_wait_for_it() {
    let mut f = fixture(10);
    let picked = f.pick(Choice::Texture, vec![texture("a.png", 16)]);
    assert!(f.ask().is_some());
    f.imports.drop_file("dropped.png".into());
    f.imports.load_dropped(&f.jobs, &f.ctx, Default::default());
    assert!(f.imports.pending_files.is_none(), "nothing read while the question waits");
    assert!(!f.imports.open, "the question stays alone");
    f.answer(Answer::Upload(None));
    assert!(f.imports.busy(), "the answer starts its own upload");
    f.imports.load_dropped(&f.jobs, &f.ctx, Default::default());
    assert!(f.imports.pending_files.is_none(), "still held during its upload");
    // uploaded: the quick import ends and the dropped files load
    f.imports.current = None;
    f.imports.queue.clear();
    for entry in f.imports.entries.iter_mut().filter(|entry| picked.contains(&entry.id)) {
        entry.status = Status::Done(Uuid::new_v4());
    }
    f.frame();
    assert!(f.imports.quick.is_none());
    f.imports.load_dropped(&f.jobs, &f.ctx, Default::default());
    assert!(f.imports.pending_files.is_some());
    assert!(f.imports.open);
}

#[test]
fn an_unreadable_file_stays_while_the_rest_of_its_upload_goes_on() {
    let mut f = fixture(0);
    let uploaded = texture("a.png", 16);
    let mut uploading = texture("b.png", 16);
    uploading.status = Status::Uploading;
    let unreadable = Entry::new("broken.png".into(), Err("unreadable".into()), Default::default());
    f.imports.left_out = vec![unreadable.id];
    f.imports.entries = vec![uploaded, uploading, unreadable];
    f.imports.entries[0].status = Status::Done(Uuid::new_v4());
    f.frame();
    // b.png still uploads: the row that says why broken.png was left out stays
    assert_eq!(f.imports.entries.len(), 2);
    f.imports.entries[0].status = Status::Error("refused".into());
    f.frame();
    // the upload is over (its last row failed): the unreadable file leaves
    assert_eq!(f.imports.entries.len(), 1);
    assert!(f.imports.entries[0].source.is_some());
}

#[test]
fn an_unreadable_checked_file_is_unchecked_and_lets_the_batch_be_priced() {
    let mut f = fixture(10);
    let mut unreadable = Entry::new("notes.txt".into(), Err("unsupported".into()), Default::default());
    // checked by hand before it was read, or by an older queue
    unreadable.selected = true;
    f.imports.choice = Choice::Bulk;
    f.imports.entries = vec![texture("a.png", 16), unreadable];
    f.frame();
    assert!(!f.imports.entries[1].selected, "nothing to upload: it cannot stay checked");
    assert!(f.imports.entries[0].selected);
    assert!(
        f.imports.total(&f.prices).is_some(),
        "the unreadable file does not hold the batch back"
    );
}
