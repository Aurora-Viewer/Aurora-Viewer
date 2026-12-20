use super::*;

/// The rows of the shown text `wanted` in this frame's shapes.
fn rows(output: &egui::FullOutput, wanted: &str) -> usize {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == wanted => Some(text.galley.rows.len()),
            _ => None,
        })
        .expect("message visible")
}

#[test]
fn a_long_message_after_a_short_one_stays_on_one_line() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let p = theme.palette();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let mut time = 0.0;
    let mut frame = |text: &str| {
        time += 0.1;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                ..Default::default()
            },
            |ui| message(ui.ctx(), &p, screen, text, false),
        );
        output.textures_delta.clear();
        output
    };
    // the area learns the short message's width first
    for _ in 0..3 {
        frame("AF-S");
    }
    let long = "Interface hidden · I or the button at the bottom right shows it again";
    frame(long);
    assert_eq!(rows(&frame(long), long), 1);
}

/// A line said during an upload (a refused file dialog, an error) is not
/// replaced by the upload's progress, written again every frame, until its
/// time is over.
#[test]
fn a_said_line_waits_over_the_progress() {
    let mut vf = Viewfinder::default();
    vf.busy("Uploading", 1.0);
    assert_eq!(vf.message.as_ref().map(|m| m.0.as_str()), Some("Uploading"));
    vf.say("A file dialog is already open", false, 1.1);
    vf.busy("Uploading", 1.2);
    vf.busy("Uploading", 3.0);
    assert_eq!(vf.message.as_ref().map(|m| m.0.as_str()), Some("A file dialog is already open"));
    // its time over, the progress comes back
    vf.busy("Uploading", 3.8);
    assert_eq!(vf.message.as_ref().map(|m| m.0.as_str()), Some("Uploading"));
}

/// A refusal naming an open file dialog (#5871) stays on the line while the
/// dialog is open and goes with it; a line said since is left alone.
#[test]
fn a_held_line_stays_until_it_is_unsaid() {
    let mut vf = Viewfinder::default();
    let refusal = "The \u{201c}Folder of the photos\u{201d} window is already open";
    vf.say(refusal, false, 10.0);
    let until = |vf: &Viewfinder| vf.message.as_ref().map(|(text, _, until)| (text.clone(), *until));
    assert_eq!(until(&vf), Some((refusal.to_owned(), 12.6)));
    // held each frame, well past its own 2.6 s
    for frame in 0..600 {
        vf.hold(refusal, 10.0 + f64::from(frame) / 60.0);
    }
    let (text, shown_until) = until(&vf).expect("still said");
    assert_eq!(text, refusal);
    assert!(shown_until > 19.9, "{shown_until}");
    // a progress line waits behind it
    vf.busy("Saving", 19.0);
    assert_eq!(until(&vf).map(|(text, _)| text), Some(refusal.to_owned()));
    // the dialog closed: the line goes at once, and a progress shows again
    vf.unsay(refusal, 20.0);
    assert!(vf.message.is_none());
    vf.busy("Saving", 20.0);
    assert_eq!(until(&vf).map(|(text, _)| text), Some("Saving".to_owned()));
    // a line said since is neither held nor removed
    vf.say("Photo saved", false, 21.0);
    vf.hold(refusal, 21.1);
    vf.unsay(refusal, 21.2);
    assert_eq!(until(&vf), Some(("Photo saved".to_owned(), 23.6)));
}
