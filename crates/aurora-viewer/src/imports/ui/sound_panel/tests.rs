use super::*;

#[test]
fn sound_preview_seek_and_crop_dispatch_separate_controls() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let source = Sound {
        source_channels: 1,
        source_bits: Some(16),
        mono: vec![0.5; 44100],
    };
    let id = Uuid::from_u128(50);
    let mut editor = sound::Editor::new(Some(&Source::Sound(Arc::new(source.clone()))));
    let frame = |editor: &mut sound::Editor, events| {
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 500.0))),
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(540.0);
                show(ui, &theme.palette(), id, "Sound", &source, editor, 30, &mut actions);
            },
        );
        output.textures_delta.clear();
        (output, actions)
    };
    for _ in 0..3 {
        drop(frame(&mut editor, Vec::new()));
    }
    let wave = ctx
        .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("sound_waveform", id))))
        .expect("waveform");
    let crop = wave.left_center() + Vec2::new(wave.width() * 0.25, 0.0);
    let click = |pos, pressed| {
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
    let mut actions = Vec::new();
    for pressed in [true, false] {
        actions.extend(frame(&mut editor, click(crop, pressed)).1);
    }
    assert!((editor.options.start - 0.25).abs() < 0.001);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::Play(entry, false) if *entry == id))
    );
    editor.options.gain = 0.4;
    let (output, _) = frame(&mut editor, Vec::new());
    let reset = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("common-reset") => Some(text.pos + text.galley.size() * 0.5),
            _ => None,
        })
        .expect("reset sound edit");
    actions.clear();
    for pressed in [true, false] {
        actions.extend(frame(&mut editor, click(reset, pressed)).1);
    }
    assert_eq!(editor.options, sound::Options::default());
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, Action::SoundGain(entry) if *entry == id))
    );
    assert_eq!(source.mono, vec![0.5; 44100], "the original PCM is intact");
    let (output, _) = frame(&mut editor, Vec::new());
    let split = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("import-sound-split") => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("split option");
    for pressed in [true, false] {
        drop(frame(&mut editor, click(split, pressed)));
    }
    assert_eq!(editor.options.segment, Some(1.0));
    editor.options.gain = 2.5;
    let (output, _) = frame(&mut editor, Vec::new());
    assert!(
        output.shapes.iter().any(
            |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("import-sound-clipping"))
        )
    );

    editor.options.start = 0.125;
    editor.options.end = Some(0.625);
    let options = editor.options;
    let preview = options.render(&source).expect("trimmed preview");
    editor.start(aurora_audio::SoundClip::from_pcm(&preview.mono, 1, sound::RATE), preview.duration());
    drop(frame(&mut editor, Vec::new()));
    let slider = ctx
        .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("sound_seek_slider", id))))
        .expect("seek slider");
    assert!(slider.top() >= wave.bottom(), "seek slider is below the waveform");
    assert_eq!(slider.x_range(), wave.x_range(), "the rail spans the waveform");

    let end = slider.center();
    let (_, pressed) = frame(&mut editor, click(slider.left_center() + Vec2::new(24.0, 0.0), true));
    let (drag_frame, dragged) = frame(&mut editor, vec![egui::Event::PointerMoved(end)]);
    let (_, released) = frame(&mut editor, click(end, false));
    assert!(pressed.is_empty() && dragged.is_empty(), "the audio keeps playing while dragging");
    assert!(matches!(&released[..], [Action::SeekSound(entry, position)]
        if *entry == id && (*position - 0.375).abs() < 0.01));
    assert_eq!(editor.options, options, "seeking preserves the edited selection");
    assert!(
        drag_frame.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::LineSegment { points, stroke }
            if stroke.color == theme.palette().ink && points.iter().all(|point| (point.x - end.x).abs() < 0.01))
        }),
        "the playhead is directly above the dragged thumb even after trimming"
    );
    assert!(
        drag_frame.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text)
            if text.galley.text().ends_with("/ 0.50 s") && text.pos.y >= slider.bottom())
        }),
        "the playback time is with the controls below the rail"
    );
}
