use super::*;

#[test]
fn the_bars_rules_go_both_ways() {
    for gain in [0.0, 0.35, 0.5, 1.0] {
        assert!((bar_gain(gain_position(gain)) - gain).abs() < 0.026, "{gain}");
    }
    assert_eq!(bar_gain(1.5), 1.0, "past the end: as loud as the file, never louder");
    assert_eq!(gain_position(2.0), 1.0);
    assert_eq!(gain_position(0.5), 0.5);
}

#[test]
fn typed_numbers_and_clock() {
    assert_eq!(typed_number("150"), Some(150.0));
    assert_eq!(typed_number(" 1,25 s"), Some(1.25));
    assert_eq!(typed_number("2.5 %"), Some(2.5));
    assert_eq!(typed_number("s"), None);
    assert_eq!(typed_number(""), None);
    assert_eq!(clock(3.24), "0:03.2");
    assert_eq!(clock(75.0), "1:15.0");
    assert_eq!(clock(59.97), "1:00.0");
    assert_eq!(clock(-1.0), "0:00.0");
}

#[test]
fn pieces_cover_the_part_kept_without_gaps() {
    let whole = sound::Options::default();
    assert_eq!(piece_bounds(whole, samples(3.2)), vec![(0.0, 3.2)]);
    let cut = sound::Options {
        start: 0.2,
        end: Some(3.0),
        segment: Some(1.0),
        ..Default::default()
    };
    let bounds = piece_bounds(cut, samples(3.2));
    assert_eq!(bounds.len(), 3);
    assert_eq!(bounds[0].0, 0.2);
    assert!((bounds[2].1 - 3.0).abs() < 1e-6);
    for pair in bounds.windows(2) {
        assert_eq!(pair[0].1, pair[1].0);
    }
    let source = Sound {
        source_channels: 1,
        source_bits: Some(16),
        mono: vec![0.1; (sound::RATE as f32 * 3.2) as usize],
    };
    assert_eq!(cut.pieces(&source).expect("pieces"), bounds.len(), "the same count as the upload");
    let exact = sound::Options {
        segment: Some(1.0),
        end: Some(3.0),
        ..Default::default()
    };
    assert_eq!(piece_bounds(exact, samples(3.2)).len(), 3, "an exact multiple makes no empty piece");
}

struct Harness {
    ctx: egui::Context,
    theme: crate::theme::Theme,
    source: Sound,
    id: Uuid,
}

impl Harness {
    fn new(mono: Vec<f32>) -> Self {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        Self {
            ctx,
            theme,
            source: Sound {
                source_channels: 2,
                source_bits: Some(16),
                mono,
            },
            id: Uuid::from_u128(50),
        }
    }

    fn editor(&self) -> sound::Editor {
        let mut editor = sound::Editor::new(Some(&Source::Sound(Arc::new(self.source.clone()))));
        for _ in 0..3 {
            drop(self.frame(&mut editor, Vec::new()));
        }
        editor
    }

    /// One frame of the cards (left) and the preview card (right).
    fn frame(&self, editor: &mut sound::Editor, events: Vec<egui::Event>) -> (egui::FullOutput, Vec<Action>) {
        let mut actions = Vec::new();
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                let p = self.theme.palette();
                let cards = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(500.0, 900.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(cards), |ui| {
                    show(ui, &p, self.id, "Creak", &self.source, editor, 30, &mut actions);
                });
                let column = egui::Rect::from_min_size(egui::pos2(520.0, 0.0), Vec2::new(430.0, 900.0));
                preview(ui, &p, self.id, &self.source, editor, column, &mut actions);
            },
        );
        output.textures_delta.clear();
        (output, actions)
    }

    fn rect(&self, key: impl std::hash::Hash + std::fmt::Debug + 'static) -> egui::Rect {
        self.ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(key)))
            .expect("laid out")
    }

    fn click(&self, editor: &mut sound::Editor, pos: egui::Pos2) -> Vec<Action> {
        let mut actions = Vec::new();
        for pressed in [true, false] {
            actions.extend(self.frame(editor, press(pos, pressed)).1);
        }
        actions
    }

    /// The point of the stage's wave at `fraction` of the sound.
    fn wave_at(&self, fraction: f32) -> egui::Pos2 {
        let wave = self.rect(("sound_waveform", self.id));
        egui::pos2(
            wave.left() + PAD_X + (wave.width() - PAD_X * 2.0) * fraction,
            wave.center().y + 30.0,
        )
    }
}

fn press(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn text_at(output: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == wanted => Some(text.pos + text.galley.size() * 0.5),
        _ => None,
    })
}

#[test]
fn the_trim_handles_set_the_part_kept() {
    let h = Harness::new(vec![0.5; 44100 * 2]);
    let mut editor = h.editor();
    let wave = h.rect(("sound_waveform", h.id));
    let handle = h.rect(("sound_trim_handle_rect", h.id, true));
    assert!(wave.contains(handle.center()), "the start handle is on the stage");
    // drag the start handle a quarter of the way in
    let target = egui::pos2(h.wave_at(0.25).x, handle.center().y);
    let mut actions = h.frame(&mut editor, press(handle.center(), true)).1;
    actions.extend(h.frame(&mut editor, vec![egui::Event::PointerMoved(target)]).1);
    actions.extend(h.frame(&mut editor, press(target, false)).1);
    assert!((editor.options.start - 0.5).abs() < 0.02, "{}", editor.options.start);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::Play(entry, false) if *entry == h.id)),
        "a new part kept stops the preview"
    );
    // the end handle, dragged to three quarters
    let end = h.rect(("sound_trim_handle_rect", h.id, false));
    let target = egui::pos2(h.wave_at(0.75).x, end.center().y);
    drop(h.frame(&mut editor, press(end.center(), true)));
    drop(h.frame(&mut editor, vec![egui::Event::PointerMoved(target)]));
    drop(h.frame(&mut editor, press(target, false)));
    assert!(
        editor.options.end.is_some_and(|end| (end - 1.5).abs() < 0.02),
        "{:?}",
        editor.options.end
    );
    assert!((editor.options.start - 0.5).abs() < 0.02, "the start stays");
    assert_eq!(h.source.mono, vec![0.5; 44100 * 2], "the original PCM is intact");
}

/// The trim handles from the keyboard: each takes the focus, and Left and
/// Right move it by a tenth of a second within the same bounds as a drag.
#[test]
fn the_trim_handles_move_with_the_arrow_keys() {
    let h = Harness::new(vec![0.5; 44100 * 2]);
    let mut editor = h.editor();
    drop(h.frame(&mut editor, Vec::new()));
    let key = |key: egui::Key| {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    };
    let start = egui::Id::unique(("sound_trim_handle", h.id, true));
    h.ctx.memory_mut(|memory| memory.request_focus(start));
    drop(h.frame(&mut editor, Vec::new()));
    drop(h.frame(&mut editor, key(egui::Key::ArrowRight)));
    drop(h.frame(&mut editor, key(egui::Key::ArrowRight)));
    assert!((editor.options.start - 0.2).abs() < 0.001, "{}", editor.options.start);
    drop(h.frame(&mut editor, key(egui::Key::ArrowLeft)));
    drop(h.frame(&mut editor, key(egui::Key::ArrowLeft)));
    drop(h.frame(&mut editor, key(egui::Key::ArrowLeft)));
    assert_eq!(editor.options.start, 0.0, "never before the sound's start");
    let end = egui::Id::unique(("sound_trim_handle", h.id, false));
    h.ctx.memory_mut(|memory| memory.request_focus(end));
    drop(h.frame(&mut editor, Vec::new()));
    drop(h.frame(&mut editor, key(egui::Key::ArrowLeft)));
    assert!(
        editor.options.end.is_some_and(|end| (end - 1.9).abs() < 0.001),
        "{:?}",
        editor.options.end
    );
    drop(h.frame(&mut editor, key(egui::Key::ArrowRight)));
    assert_eq!(editor.options.end, None, "back at the end: the whole sound");
}

#[test]
fn volume_goes_down_but_never_above_the_file() {
    let h = Harness::new(vec![0.5; 44100]);
    let mut editor = h.editor();
    let volume = h.rect(("sound_volume_bar", h.id));
    // the bar runs from silent to 100 %: a click at its middle is 50 %
    let actions = h.click(&mut editor, volume.center());
    assert!((editor.options.gain - 0.5).abs() < 0.001, "{}", editor.options.gain);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::SoundGain(entry) if *entry == h.id))
    );
    // the number on the right turns into a field; 250 % is held at 100 %
    let field = egui::pos2(volume.right() + GAP + 18.0 + GAP + AFTER * 0.5, volume.center().y);
    let typed = |text: &str, editor: &mut sound::Editor| {
        drop(h.click(editor, field));
        drop(h.frame(editor, Vec::new()));
        let mut actions = h
            .frame(
                editor,
                vec![
                    egui::Event::Text(text.into()),
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .1;
        actions.extend(h.frame(editor, Vec::new()).1);
        actions
    };
    let actions = typed("250", &mut editor);
    assert_eq!(editor.options.gain, 1.0, "never louder than the file");
    assert!(
        actions.iter().any(|action| matches!(action, Action::SoundGain(_))),
        "a typed volume is heard"
    );
    drop(typed("40", &mut editor));
    assert!((editor.options.gain - 0.4).abs() < 0.001, "{}", editor.options.gain);
    assert!(editor.options.render(&h.source).is_ok(), "the backend takes it");
}

#[test]
fn equal_pieces_hold_their_count_within_the_grid_limit() {
    let kept = |seconds: f32| sound::Options {
        end: Some(seconds),
        ..Default::default()
    };
    // 10 s in 3: a third each, in whole samples, so the count holds
    assert!((equal_length(kept(10.0), samples(10.0), 3, 30.0) - 10.0 / 3.0).abs() < 1e-4);
    assert_eq!(piece_bounds_of(10.0, equal_length(kept(10.0), samples(10.0), 3, 30.0)), 3);
    // never longer than the grid plays, never shorter than the backend takes
    assert_eq!(equal_length(kept(100.0), samples(100.0), 1, 30.0), 30.0);
    assert_eq!(equal_length(kept(0.3), samples(0.3), 50, 30.0), SHORTEST_PIECE);
    // + always gives one more, where a length rounded to the hundredth
    // came back to the same count (20 s at 0.11 s: 182 pieces)
    let at = |count| piece_bounds_of(20.0, equal_length(kept(20.0), samples(20.0), count, 30.0));
    for count in [181, 182, 183, 184, 199, 200] {
        assert_eq!(at(count), count);
    }
    // 74 s needs 3 pieces at least; 30 s exactly fits in one
    assert_eq!(count_range(samples(74.0), 30.0).0, 3);
    assert_eq!(count_range(samples(30.0), 30.0).0, 1);
    assert_eq!(count_range(samples(1.0), 30.0), (1, 10));
}

fn piece_bounds_of(kept: f32, length: f32) -> usize {
    let options = sound::Options {
        end: Some(kept),
        segment: Some(length),
        ..Default::default()
    };
    piece_bounds(options, samples(kept)).len()
}

/// The rows and the strip list the pieces the upload makes: the same
/// sample ranges, where seconds rounded made one fewer (6 s at 0.12 s).
#[test]
fn the_pieces_shown_are_the_pieces_uploaded() {
    for (seconds, length) in [(6.0_f32, 0.12_f32), (6.0, 0.5), (20.0, 0.11), (3.2, 1.0)] {
        let source = Sound {
            source_channels: 1,
            source_bits: Some(16),
            mono: vec![0.1; (sound::RATE as f32 * seconds) as usize],
        };
        let options = sound::Options {
            segment: Some(length),
            ..Default::default()
        };
        let bounds = piece_bounds(options, source.mono.len());
        assert_eq!(bounds.len(), options.pieces(&source).expect("pieces"), "{seconds} s at {length} s");
        let last = sound::Options {
            piece: Some(bounds.len() - 1),
            ..options
        };
        let range = last.range(&source).expect("the last piece goes up");
        assert!((bounds[bounds.len() - 1].0 - range.start as f32 / sound::RATE as f32).abs() < 1e-5);
    }
}

#[test]
fn pieces_rows_and_strip_pick_what_the_preview_plays() {
    let h = Harness::new(vec![0.2; 44100 * 3]);
    let mut editor = h.editor();
    let split = h.rect(("sound_split", h.id)).center();
    drop(h.click(&mut editor, split));
    let near = |editor: &sound::Editor, seconds: f32| editor.options.segment.is_some_and(|length| (length - seconds).abs() < 1e-4);
    assert!(near(&editor, 1.5), "on: two equal pieces");
    let (output, _) = h.frame(&mut editor, Vec::new());
    assert!(text_at(&output, &aurora_i18n::tr!("import-pieces-count", count = 2)).is_some());
    // + adds a piece, the pieces staying equal
    let more = h.rect(("sound_piece_more", h.id)).center();
    drop(h.click(&mut editor, more));
    assert!(near(&editor, 1.0));
    // A set length: + lengthens by half a second
    let (output, _) = h.frame(&mut editor, Vec::new());
    let set_length = text_at(&output, aurora_i18n::tr!("import-pieces-set-length")).expect("mode");
    drop(h.click(&mut editor, set_length));
    drop(h.click(&mut editor, more));
    let seconds = editor.options.segment.expect("cut");
    assert!((seconds - 1.5).abs() < 1e-4, "{seconds}");
    drop(h.frame(&mut editor, Vec::new()));
    let second = h.rect(("sound_piece_row", h.id, 1usize));
    let actions = h.click(&mut editor, second.center());
    assert_eq!(editor.preview_piece, Some(1));
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::Play(entry, true) if *entry == h.id))
    );
    let (output, _) = h.frame(&mut editor, Vec::new());
    assert!(
        text_at(&output, aurora_i18n::tr!("import-sound-whole")).is_some(),
        "the strip has a Whole tab"
    );
    assert!(
        text_at(&output, &sound::piece_name("Creak", 1)).is_some(),
        "rows are named as uploaded"
    );
    // the preview plays only that piece; the upload keeps them all
    let piece = editor.preview_options(&h.source);
    assert!((piece.duration(&h.source) - seconds).abs() < 0.001);
    assert_eq!(editor.options.piece, None);
    // the strip's Whole tab goes back to the whole
    let whole = text_at(&output, aurora_i18n::tr!("import-sound-whole")).expect("whole tab");
    drop(h.click(&mut editor, whole));
    assert_eq!(editor.preview_piece, None);
}

#[test]
fn a_sound_longer_than_the_grid_plays_is_always_cut() {
    let h = Harness::new(vec![0.2; 44100 * 40]);
    let mut editor = h.editor();
    let twenty = |editor: &sound::Editor| editor.options.segment.is_some_and(|length| (length - 20.0).abs() < 1e-4);
    assert!(twenty(&editor), "40 s: two pieces of 20 s");
    // the switch is held on
    let split = h.rect(("sound_split", h.id)).center();
    drop(h.click(&mut editor, split));
    assert!(twenty(&editor));
    let (output, _) = h.frame(&mut editor, Vec::new());
    assert!(text_at(&output, &aurora_i18n::tr!("import-pieces-must", limit = 30)).is_some());
    // − cannot go below what the grid takes
    let more = h.rect(("sound_piece_more", h.id));
    let less = more.center() - Vec2::new(more.width() + 2.0 + 84.0 + 2.0, 0.0);
    drop(h.click(&mut editor, less));
    assert!(twenty(&editor));
}

#[test]
fn the_stage_listens_from_a_click_and_pause_keeps_the_place() {
    let h = Harness::new(vec![0.3; 44100 * 4]);
    let mut editor = h.editor();
    let actions = h.click(&mut editor, h.wave_at(0.5));
    assert!(
        editor.start_at.is_some_and(|start| (start - 2.0).abs() < 0.05),
        "{:?}",
        editor.start_at
    );
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::Play(entry, true) if *entry == h.id))
    );
    // the audition starts there; a second click seeks within it
    let clip = aurora_audio::SoundClip::from_pcm(&h.source.mono, 1, sound::RATE);
    let _ = editor.start(clip, 4.0);
    assert!(editor.position().is_some_and(|position| position >= 1.95));
    let actions = h.click(&mut editor, h.wave_at(0.25));
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::SeekSound(entry, position) if *entry == h.id && (*position - 1.0).abs() < 0.05)),
        "a second click seeks"
    );
    // the app applies that seek; pause then keeps the new place
    assert!(editor.seek(1.0).is_some());
    let play = h.rect(("sound_play_button", h.id)).center();
    let actions = h.click(&mut editor, play);
    assert!(actions.iter().any(|action| matches!(action, Action::Play(_, false))));
    assert!(
        editor.start_at.is_some_and(|start| (0.95..1.5).contains(&start)),
        "paused where the seek put it, not near 2 s: {:?}",
        editor.start_at
    );
}

/// A piece row's pause keeps the place, and the same row then goes on from
/// there; another row starts from its own beginning.
#[test]
fn a_piece_row_pauses_and_goes_on_from_the_same_place() {
    let h = Harness::new(vec![0.2; 44100 * 3]);
    let mut editor = h.editor();
    editor.options.segment = Some(1.0);
    drop(h.frame(&mut editor, Vec::new()));
    let second = h.rect(("sound_piece_row", h.id, 1usize)).center();
    drop(h.click(&mut editor, second));
    assert_eq!(editor.preview_piece, Some(1));
    let clip = aurora_audio::SoundClip::from_pcm(&vec![0.2; 44100], 1, sound::RATE);
    let _ = editor.start(clip, 1.0);
    assert!(editor.seek(0.5).is_some());
    let actions = h.click(&mut editor, second);
    assert!(actions.iter().any(|action| matches!(action, Action::Play(_, false))));
    let paused = editor.start_at.expect("the place kept");
    assert!((0.45..0.9).contains(&paused), "{paused}");
    editor.stop();
    let actions = h.click(&mut editor, second);
    assert!(actions.iter().any(|action| matches!(action, Action::Play(_, true))));
    assert_eq!(editor.start_at, Some(paused), "goes on from the pause");
    let first = h.rect(("sound_piece_row", h.id, 0usize)).center();
    drop(h.click(&mut editor, first));
    assert_eq!(
        (editor.preview_piece, editor.start_at),
        (Some(0), None),
        "another piece from its start"
    );
}

/// A one-sample file keeps its sample whatever the start handle does.
#[test]
fn a_one_sample_sound_keeps_its_sample() {
    let h = Harness::new(vec![0.5]);
    let mut editor = h.editor();
    drop(h.frame(&mut editor, Vec::new()));
    let handle = h.rect(("sound_trim_handle_rect", h.id, true));
    let wave = h.rect(("sound_waveform", h.id));
    let target = egui::pos2(wave.right(), handle.center().y);
    drop(h.frame(&mut editor, press(handle.center(), true)));
    drop(h.frame(&mut editor, vec![egui::Event::PointerMoved(target)]));
    drop(h.frame(&mut editor, press(target, false)));
    let rendered = editor.preview_options(&h.source).render(&h.source).expect("still playable");
    assert_eq!(rendered.mono.len(), 1);
}

/// Split is held on by the upload's own count of samples: two samples
/// over a 30 s grid already need pieces; exactly 30 s does not.
#[test]
fn split_is_needed_by_the_samples_the_upload_counts() {
    let limit = 30;
    let at_limit = limit as usize * sound::RATE as usize;
    assert!(!must_split(sound::Options::default(), at_limit, limit));
    assert!(must_split(sound::Options::default(), at_limit + 2, limit));
    let trimmed = sound::Options {
        end: Some(30.0),
        ..Default::default()
    };
    assert!(!must_split(trimmed, at_limit + 2, limit), "the part kept is what counts");
}

/// A long file's pieces are counted from its samples, never from a length
/// in seconds counted back: 17,199,002 samples at 30 s make 14 pieces, as
/// the upload makes, and the last one can be previewed.
#[test]
fn a_long_file_lists_every_piece_the_upload_makes() {
    let source = Sound {
        source_channels: 1,
        source_bits: Some(16),
        mono: vec![0.0; 17_199_002],
    };
    let options = sound::Options {
        segment: Some(30.0),
        ..Default::default()
    };
    let uploaded = options.pieces(&source).expect("pieces");
    assert_eq!(uploaded, 14);
    assert_eq!(piece_bounds(options, source.mono.len()).len(), uploaded);
    let (least, _) = count_range(options.kept_samples(source.mono.len()).expect("kept"), 30.0);
    let equal = sound::Options {
        segment: Some(equal_length(options, source.mono.len(), least, 30.0)),
        ..options
    };
    assert_eq!(equal.pieces(&source).expect("pieces"), least);
    assert!(equal.importable(&source, 30));
}

/// A piece that starts at the very end (a one-sample last piece) reads the
/// last bucket of the envelope, never past it.
#[test]
fn a_piece_at_the_very_end_reads_the_last_bucket() {
    let mut editor = sound::Editor::new(None);
    editor.peaks = vec![0.1, 0.2, 0.3, 0.5].into();
    assert_eq!(peak_in(&editor, 4.0, 4.0, 4.0), 0.5);
    assert_eq!(peak_in(&editor, 0.0, 4.0, 4.0), 0.5);
}

/// A typed value opened and left unchanged commits nothing; an edit does.
#[test]
fn an_unchanged_typed_value_commits_nothing() {
    let ctx = egui::Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::new(80.0, 24.0));
    let id = egui::Id::unique("typed");
    let frame = |events: Vec<egui::Event>| {
        let mut kept = None;
        crate::ui::login::test_output(ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| kept = typed_value(ui, &p, rect, id, "1.25 s", || "1.25".to_owned(), true, ""),
        ));
        kept
    };
    let click = |pressed| egui::Event::PointerButton {
        pos: rect.center(),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let enter = || egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let open = || {
        frame(Vec::new());
        frame(vec![egui::Event::PointerMoved(rect.center()), click(true)]);
        frame(vec![click(false)]);
        frame(Vec::new());
    };
    open();
    assert_eq!(frame(vec![enter()]), None, "opened and left as it was");
    frame(Vec::new());
    open();
    frame(vec![egui::Event::Key {
        key: egui::Key::End,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    frame(vec![egui::Event::Text("5".into())]);
    assert_eq!(frame(vec![enter()]), Some("1.255".to_owned()), "an edit is kept");
}
