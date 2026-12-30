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

/// #7166: what a photo lacks, both things named, in the smallest window: it
/// takes a second row and stays inside.
#[test]
fn a_message_wider_than_the_window_takes_more_rows() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let p = theme.palette();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 560.0));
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
    for _ in 0..3 {
        frame("AF-S");
    }
    for language in ["en", "fr", "ja"] {
        let long = aurora_i18n::text_in(language, "picture-order-without-ray-tracing-film");
        frame(long);
        let output = frame(long);
        assert!(rows(&output, long) <= 2, "{language}");
        let line = ctx.memory(|m| m.area_rect(Id::unique("vf_message"))).expect("message shown");
        assert!(screen.contains_rect(line), "{language}: {line:?}");
        assert!((line.center().x - screen.center().x).abs() < 1.0, "{language}: {line:?}");
    }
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
    vf.unsay(refusal, None, 20.0);
    assert!(vf.message.is_none());
    vf.busy("Saving", 20.0);
    assert_eq!(until(&vf).map(|(text, _)| text), Some("Saving".to_owned()));
    // a line said since is neither held nor removed
    vf.say("Photo saved", false, 21.0);
    vf.hold(refusal, 21.1);
    vf.unsay(refusal, None, 21.2);
    assert_eq!(until(&vf), Some(("Photo saved".to_owned(), 23.6)));
}

/// A frame slower than the hold's margin (0.3 s) does not drop a held
/// refusal: held with the pass's own clock before the line is drawn, it is
/// still shown at that time. Held with the last pass's clock, it would go.
#[test]
fn a_held_line_survives_a_slow_frame() {
    let refusal = "The \u{201c}Save as\u{201d} window is already open";
    let mut vf = Viewfinder::default();
    vf.say(refusal, false, 10.0);
    vf.hold(refusal, 12.5);
    // the next pass comes 0.5 s later: held with its own time first
    vf.hold(refusal, 13.0);
    assert_eq!(vf.line(13.0).map(|(text, _, _)| text.as_str()), Some(refusal));
    // held only with the last pass's time, the line would have gone
    let mut late = Viewfinder::default();
    late.say(refusal, false, 10.0);
    late.hold(refusal, 12.5);
    assert!(late.line(13.0).is_none());
    assert!(late.message.is_none());
}

/// An uncertain upload's warning covered by a refusal comes back once the
/// refusal ends, with its whole time; a line already over does not. An
/// import's outcome waits for the refusal's end.
#[test]
fn a_refusal_gives_back_the_line_it_covered() {
    let (warning, refusal, other) = ("Check before retrying", "A file window is open", "Still reading");
    let line = |vf: &Viewfinder| vf.message.clone();
    let mut vf = Viewfinder::default();
    vf.say(warning, true, 10.0);
    vf.say_refusal(refusal, 11.0);
    vf.say_refusal(refusal, 11.5);
    vf.say_refusal(other, 12.0);
    vf.unsay(refusal, None, 13.0);
    assert_eq!(line(&vf).map(|l| l.0), Some(other.to_owned()), "the other refusal is still said");
    vf.unsay(other, None, 14.0);
    assert_eq!(line(&vf), Some((warning.to_owned(), true, 16.6)));
    vf.busy("Uploading", 15.0);
    assert_eq!(line(&vf).map(|l| l.0), Some(warning.to_owned()), "read before the progress");
    // its time over before the refusal: read already, it does not come back
    vf.say_refusal(refusal, 17.0);
    vf.unsay(refusal, None, 18.0);
    assert_eq!(line(&vf), None);
    // an outcome under a refusal, then with none said
    vf.say_refusal(refusal, 20.0);
    vf.say_outcome("LUT imported", false, 21.0);
    assert_eq!(line(&vf).map(|l| l.0), Some(refusal.to_owned()));
    vf.unsay(refusal, None, 22.0);
    assert_eq!(line(&vf), Some(("LUT imported".to_owned(), false, 24.6)));
    vf.say_outcome("LUT not imported", true, 23.0);
    assert_eq!(line(&vf), Some(("LUT not imported".to_owned(), true, 25.6)));
    // a line said over the refusal stays, and what was covered is forgotten
    vf.say_refusal(refusal, 24.0);
    vf.say("Photo saved", false, 25.0);
    vf.unsay(refusal, None, 25.1);
    assert_eq!(line(&vf), Some(("Photo saved".to_owned(), false, 27.6)));
    // the one said last ending first: the other still holds, then what they
    // covered comes back
    vf.say_refusal(other, 26.0);
    vf.say_refusal(refusal, 26.5);
    vf.unsay(refusal, Some(other), 27.0);
    assert_eq!(line(&vf).map(|l| l.0), Some(other.to_owned()));
    vf.unsay(other, None, 28.0);
    assert_eq!(line(&vf), Some(("Photo saved".to_owned(), false, 30.6)));
}

/// A notice shown for a time of its own comes back too, as long as that time
/// is not over; a progress does not, and still replaces such a notice at once.
#[test]
fn a_refusal_gives_back_a_notice_but_no_progress() {
    let (notice, refusal) = ("Quality lowered", "A file window is open");
    let line = |vf: &Viewfinder| vf.message.clone().map(|l| l.0);
    let mut vf = Viewfinder::default();
    vf.note(notice, 10.0, 4.0);
    vf.say_refusal(refusal, 13.0);
    vf.unsay(refusal, None, 15.0);
    assert_eq!(line(&vf), Some(notice.to_owned()));
    vf.note(notice, 20.0, 4.0);
    vf.say_refusal(refusal, 24.5);
    vf.unsay(refusal, None, 25.0);
    assert_eq!(line(&vf), None, "read already");
    vf.note(notice, 30.0, 4.0);
    vf.busy("Saving", 30.1);
    assert_eq!(line(&vf), Some("Saving".to_owned()));
    vf.say_refusal(refusal, 30.2);
    vf.unsay(refusal, None, 31.0);
    assert_eq!(line(&vf), None, "written again by itself while it lasts");
    // a notice that comes while the refusal is said waits under it, and the
    // refusal is still held
    vf.say_refusal(refusal, 40.0);
    vf.note(notice, 40.5, 4.0);
    assert_eq!(line(&vf), Some(refusal.to_owned()));
    vf.hold(refusal, 50.0);
    assert_eq!(line(&vf), Some(refusal.to_owned()));
    vf.unsay(refusal, None, 50.1);
    assert_eq!(line(&vf), Some(notice.to_owned()));
}

/// What a photo lacks (#7166) is read before the progress of its saving, and
/// does not put away a refusal.
#[test]
fn what_a_photo_lacks_stays_over_its_saving() {
    let line = |vf: &Viewfinder| vf.message.as_ref().map(|(text, error, until)| (text.clone(), *error, *until));
    let mut vf = Viewfinder::default();
    vf.busy("Drawing", 9.9);
    vf.say_lacking("Taken without ray tracing", 10.0, 5.0);
    vf.busy("Saving", 14.9);
    assert_eq!(line(&vf), Some(("Taken without ray tracing".to_owned(), false, 15.0)));
    vf.busy("Saving", 15.0);
    assert_eq!(line(&vf).map(|l| l.0), Some("Saving".to_owned()));
    // a photo that failed is said at once
    vf.say_lacking("Taken without ray tracing", 20.0, 5.0);
    vf.say("Not saved", true, 20.1);
    assert_eq!(line(&vf).map(|l| l.0), Some("Not saved".to_owned()));
    // after a refusal, not over it
    vf.say_refusal("A window is open", 30.0);
    vf.say_lacking("Taken without ray tracing", 30.5, 5.0);
    assert_eq!(line(&vf), Some(("A window is open".to_owned(), false, 32.6)));
    vf.unsay("A window is open", None, 31.0);
    assert_eq!(line(&vf).map(|l| l.0), Some("Taken without ray tracing".to_owned()));
}

/// #7166: it is shown for its own time after a refusal too, whichever of the
/// two came first; an outcome after it, for an outcome's.
#[test]
fn what_a_photo_lacks_keeps_its_time_under_a_refusal() {
    let (lacks, refusal) = ("Taken without ray tracing", "A window is open");
    let line = |vf: &Viewfinder| vf.message.clone();
    let mut vf = Viewfinder::default();
    // said under the refusal
    vf.say_refusal(refusal, 30.0);
    vf.say_lacking(lacks, 30.5, 5.0);
    vf.unsay(refusal, None, 31.0);
    assert_eq!(line(&vf), Some((lacks.to_owned(), false, 36.0)));
    vf.busy("Saving", 35.9);
    assert_eq!(line(&vf).map(|l| l.0), Some(lacks.to_owned()), "read before the progress");
    // covered by it
    vf.say_lacking(lacks, 40.0, 5.0);
    vf.say_refusal(refusal, 41.0);
    vf.unsay(refusal, None, 42.0);
    assert_eq!(line(&vf), Some((lacks.to_owned(), false, 47.0)));
    vf.say_refusal(refusal, 43.0);
    vf.say_outcome("LUT imported", false, 43.5);
    vf.unsay(refusal, None, 44.0);
    assert_eq!(line(&vf), Some(("LUT imported".to_owned(), false, 46.6)));
}

/// What comes over the picture from elsewhere (the region restart's
/// countdown) stands under the self-timer, whose height follows the text size.
#[test]
fn the_room_at_the_top_clears_the_self_timer_at_every_text_size() {
    for size in [crate::settings::FONT_SCALE_MIN, 1.0, crate::settings::FONT_SCALE_MAX] {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, size);
        let p = theme.palette();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
        let vf = Viewfinder {
            countdown: Some(10.0),
            ..Default::default()
        };
        let mut room = 0.0;
        // (an area is measured on its first frame, placed on the next)
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                vf.countdown(ui.ctx(), &p, screen, 0.0);
                room = top_room(ui.ctx());
            }));
        }
        let timer = ctx
            .memory(|m| m.area_rect(Id::unique("vf_countdown")))
            .expect("the self-timer shows");
        let under = room - timer.bottom();
        assert!((4.0..=16.0).contains(&under), "text {size}: {under} under the self-timer");
    }
}
