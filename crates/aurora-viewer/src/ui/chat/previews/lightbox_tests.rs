// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;
use crate::ui::chat::previews::{Action, Entry, Previews, card, picture};
use std::time::Duration;

fn shown(ctx: &Context) -> Shown {
    Shown::new(
        ctx,
        "lightbox-test",
        lp::Picture {
            frames: vec![(egui::ColorImage::filled([4, 3], egui::Color32::GRAY), Duration::ZERO)],
            size: [640, 480],
            blurred: egui::ColorImage::filled([1, 1], egui::Color32::GRAY),
        },
    )
}

#[test]
fn disabling_adult_previews_closes_open_adult_images() {
    let ctx = Context::default();
    let p = crate::ui::skin::Skin::load(&ctx, "aurora", 1.0).theme.palette();
    let mut previews = Previews::default();
    let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
    for (url, remains_open) in [
        ("https://media.redgifs.com/missing-test-image.jpg", false),
        ("https://i.imgur.com/missing-test-image.jpg", true),
    ] {
        let enabled = lp::Settings {
            adult_previews: true,
            ..lp::Settings::default()
        };
        previews.configure(&enabled, true);
        previews.lightbox = Some(Lightbox::new(&ctx, url.to_owned(), shown(&ctx)));
        previews.image_window = Some(Lightbox::new(&ctx, url.to_owned(), shown(&ctx)));
        previews.configure(&enabled, false);
        let _ = run_ui(&ctx, input(vec![]), |ui| {
            previews.lightbox(ui.ctx(), &p, Some(area));
            previews.player_window(ui.ctx(), &p);
        });
        assert_eq!(previews.enlarged(), remains_open);
        assert_eq!(previews.image_window_open(), remains_open);
    }
}

#[test]
fn revoking_adult_access_discards_queued_and_stale_media_and_requires_show_again() {
    let ctx = Context::default();
    let mut previews = Previews::default();
    let adult = "https://media.redgifs.com/missing-test-image.jpg";
    let ordinary = "https://i.imgur.com/missing-test-image.jpg";
    let enabled = lp::Settings {
        adult_previews: true,
        ..lp::Settings::default()
    };
    previews.configure(&enabled, true);
    previews.adult_asked.insert(1);
    previews.asked.insert(2);
    previews.revealed.extend([1, 2]);
    previews.request(adult, &lp::Target::Picture, false, 0);
    previews.request(ordinary, &lp::Target::Picture, true, 0);
    let previous_generation = *previews.adult_generation.borrow();
    previews.configure(&enabled, false);
    assert!(previews.adult_asked.is_empty() && previews.asked.contains(&2));
    assert!(!previews.revealed.contains(&1) && previews.revealed.contains(&2));
    assert!(!previews.cache.contains_key(adult) && previews.cache.contains_key(ordinary));
    assert!(previews.queue.iter().all(|(url, _, _)| url != adult));

    // The old request's answer must not populate the new request after re-enabling.
    previews.configure(&enabled, true);
    previews.request(adult, &lp::Target::Picture, false, 0);
    previews.in_flight = super::super::MAX_IN_FLIGHT;
    previews
        .tx
        .send((adult.to_owned(), Some(previous_generation), Err(lp::Failure::Unavailable)))
        .unwrap();
    previews.demo = true;
    previews.update(&ctx);
    assert!(matches!(previews.cache.get(adult).map(|entry| &entry.entry), Some(Entry::Queued)));
}

#[test]
fn fitted_picture_keeps_its_ratio_on_resize_and_zoom_keeps_the_anchor() {
    let canvas = Rect::from_min_size(Pos2::new(20.0, 30.0), Vec2::new(600.0, 300.0));
    let source = Vec2::new(640.0, 480.0);
    let mut view = View::fitted();
    assert_eq!(view.rect(source, canvas).size(), Vec2::new(400.0, 300.0));
    let anchor = Vec2::new(100.0, -50.0);
    let original = (anchor - view.offset) / view.zoom;
    view.zoom_at(2.0, anchor);
    assert_eq!((anchor - view.offset) / view.zoom, original);
    view.offset += Vec2::new(300.0, 90.0);
    assert_eq!(view.rect(source, canvas).center(), canvas.center() + view.offset);
    view.zoom_at(1e6, anchor);
    assert_eq!(view.zoom, 16.0);
    view.zoom_at(1e-6, anchor);
    assert_eq!(view.zoom, 0.1);
    let resized = Rect::from_min_size(Pos2::ZERO, Vec2::new(240.0, 600.0));
    assert_eq!(View::fitted().rect(source, resized).size(), Vec2::new(240.0, 180.0));
}

#[test]
fn zooming_out_recenters_a_panned_image_and_drag_cannot_hide_it() {
    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 400.0));
    let source = Vec2::new(1120.0, 584.0);
    let mut view = View::fitted();
    view.zoom_at(6.0, Vec2::ZERO);
    view.offset = Vec2::splat(100_000.0);
    view.keep_in_canvas(source, canvas);
    assert!(view.rect(source, canvas).contains_rect(canvas));
    view.zoom_at(1.0 / 6.0, Vec2::new(100.0, 50.0));
    view.keep_in_canvas(source, canvas);
    let fitted = view.rect(source, canvas);
    assert_eq!(fitted.center(), canvas.center());
    assert!(canvas.expand(0.01).contains_rect(fitted));
}

#[test]
fn a_reddit_poster_click_opens_the_post_and_a_regular_picture_still_enlarges() {
    for opens_post in [false, true] {
        let ctx = Context::default();
        let p = crate::theme::Theme::default().palette();
        let image = shown(&ctx);
        let frame = |events| {
            let mut result = None;
            let _ = run_ui(&ctx, input(events), |ui| {
                let out = picture(ui, &p, &image, "https://www.reddit.com/comments/demo01/", 240.0, false, opens_post);
                result = Some((out.resp.rect.center(), out.action));
            });
            result.unwrap()
        };
        let (target, _) = frame(vec![]);
        frame(vec![egui::Event::PointerMoved(target)]);
        frame(vec![pointer(target, true)]);
        let (_, action) = frame(vec![pointer(target, false)]);
        assert!(matches!(
            (opens_post, action),
            (true, Some(Action::Open)) | (false, Some(Action::Enlarge))
        ));
    }
}

#[test]
fn reddit_photo_dispatches_its_original_permalink_to_the_system_browser() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let url = "https://www.reddit.com/r/pics/comments/1u58ant/photo_of_my_friends_cousins_door/";
    let mut pv = Previews {
        demo: true,
        ..Previews::default()
    };
    pv.cache.insert(
        url.to_owned(),
        crate::ui::chat::previews::Cached {
            entry: Entry::Post(
                lp::PostInfo {
                    title: "A photo".into(),
                    channel: "r/pics".into(),
                    summary: String::new(),
                },
                Some(shown(&ctx)),
            ),
            used: 0,
        },
    );
    pv.revealed.insert(7);
    let target = lp::target(url).unwrap();
    let mut frame = |events| {
        let _ = run_ui(&ctx, input(events), |ui| card(ui, &p, &mut pv, 7, url, &target, lp::Start::Load));
    };
    let at = Pos2::new(90.0, 120.0);
    frame(vec![]);
    frame(vec![egui::Event::PointerMoved(at)]);
    frame(vec![pointer(at, true)]);
    frame(vec![pointer(at, false)]);
    assert!(matches!(&crate::ui::context::take_requests(&ctx)[..],
        [crate::ui::context::CtxAction::OpenUrlExternal(link)] if link == url));
    assert!(!pv.enlarged());
}

#[test]
fn zoomed_image_can_be_closed_from_the_fixed_corner_button() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let bounds = Rect::from_min_size(Pos2::new(50.0, 60.0), Vec2::new(600.0, 420.0));
    let mut pv = Previews::default();
    let mut image = Lightbox::new(&ctx, "https://i.redd.it/example.png".into(), shown(&ctx));
    image.view.zoom = 8.0;
    image.view.offset = Vec2::splat(10_000.0);
    pv.lightbox = Some(image);
    let target = Pos2::new(bounds.right() - 22.0, bounds.top() + 18.0);
    let mut frame = |events| {
        let _ = run_pass(&ctx, input(events), |ctx| pv.lightbox(ctx, &p, Some(bounds)));
    };
    frame(vec![]);
    frame(vec![egui::Event::PointerMoved(target)]);
    frame(vec![pointer(target, true)]);
    frame(vec![pointer(target, false)]);
    assert!(!pv.enlarged());
}

fn input(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))),
        events,
        ..Default::default()
    }
}

// These headless frames deliberately discard uploads; egui requires the
// renderer's texture delta to be acknowledged even without a GPU backend.
fn run_ui(ctx: &Context, input: egui::RawInput, draw: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut output = ctx.run_ui(input, draw);
    output.textures_delta.clear();
    output
}

fn run_pass(ctx: &Context, input: egui::RawInput, draw: impl FnMut(&Context)) -> egui::FullOutput {
    let mut output = ctx.run_pass(input, draw);
    output.textures_delta.clear();
    output
}

fn pointer(at: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn card_click_enlarges_locally_and_group_reveal_stays_a_separate_click() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let url = "https://i.imgur.com/test.png";
    let mut pv = Previews {
        demo: true,
        demo_zoom: None,
        ..Default::default()
    };
    pv.cache.insert(
        url.to_owned(),
        crate::ui::chat::previews::Cached {
            entry: Entry::Picture(shown(&ctx)),
            used: 0,
        },
    );
    let at = Pos2::new(90.0, 120.0);
    let mut frame = |events| {
        run_ui(&ctx, input(events), |ui| {
            card(ui, &p, &mut pv, 7, url, &lp::Target::Picture, lp::Start::Load);
        })
    };
    let _ = frame(vec![]);
    let _ = frame(vec![egui::Event::PointerMoved(at), pointer(at, true)]);
    let out = frame(vec![pointer(at, false)]);
    assert!(
        out.platform_output
            .commands
            .iter()
            .all(|command| !matches!(command, egui::OutputCommand::OpenUrl(_)))
    );
    assert!(pv.enlarged());
    assert!(crate::ui::context::take_requests(&ctx).is_empty());
    pv.close_lightbox(&ctx);
    let browser_at = Pos2::new(209.0, 21.0);
    let mut frame = |events| {
        run_ui(&ctx, input(events), |ui| {
            card(ui, &p, &mut pv, 7, url, &lp::Target::Picture, lp::Start::Load);
        })
    };
    let _ = frame(vec![egui::Event::PointerMoved(browser_at)]);
    let _ = frame(vec![pointer(browser_at, true)]);
    let _ = frame(vec![pointer(browser_at, false)]);
    assert!(
        crate::ui::context::take_requests(&ctx)
            .iter()
            .any(|action| matches!(action, crate::ui::context::CtxAction::OpenUrl(link) if link == url))
    );
    assert!(!pv.enlarged());
    pv.place = lp::Place::Group;
    let mut frame = |events| {
        let _ = run_ui(&ctx, input(events), |ui| {
            card(ui, &p, &mut pv, 7, url, &lp::Target::Picture, lp::Start::Load);
        });
    };
    frame(vec![]);
    frame(vec![pointer(at, true)]);
    frame(vec![pointer(at, false)]);
    assert!(pv.revealed.contains(&7));
    assert!(!pv.enlarged());
    let mut frame = |events| {
        let _ = run_ui(&ctx, input(events), |ui| {
            card(ui, &p, &mut pv, 7, url, &lp::Target::Picture, lp::Start::Load);
        });
    };
    frame(vec![pointer(at, true)]);
    frame(vec![pointer(at, false)]);
    assert!(pv.enlarged());
}

#[test]
fn image_layer_receives_wheel_and_drag_and_closing_restores_focus() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let bounds = Rect::from_min_size(Pos2::new(50.0, 60.0), Vec2::new(600.0, 420.0));
    let previous = Id::unique("chat-editor");
    ctx.memory_mut(|m| m.request_focus(previous));
    let mut pv = Previews {
        demo_zoom: None,
        ..Default::default()
    };
    pv.lightbox = Some(Lightbox::new(&ctx, "https://i.imgur.com/test.png".to_owned(), shown(&ctx)));
    let mut frame = |events| {
        let _ = run_pass(&ctx, input(events), |ctx| {
            pv.lightbox_keys(ctx);
            pv.lightbox(ctx, &p, Some(bounds));
        });
    };
    frame(vec![]);
    let at = bounds.center();
    frame(vec![egui::Event::PointerMoved(at)]);
    frame(vec![egui::Event::MouseWheel {
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, 100.0),
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(pv.lightbox.as_ref().unwrap().view.zoom > 1.0);
    let before = pv.lightbox.as_ref().unwrap().view.offset;
    let mut frame = |events| {
        let _ = run_pass(&ctx, input(events), |ctx| pv.lightbox(ctx, &p, Some(bounds)));
    };
    frame(vec![pointer(at, true)]);
    frame(vec![egui::Event::PointerMoved(at + Vec2::new(35.0, 20.0))]);
    frame(vec![pointer(at + Vec2::new(35.0, 20.0), false)]);
    assert!((pv.lightbox.as_ref().unwrap().view.offset - before).length() > 10.0);
    let mut escaped = false;
    let _ = run_pass(
        &ctx,
        input(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]),
        |ctx| {
            pv.lightbox_keys(ctx);
            escaped = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            assert_eq!(ctx.memory(|m| m.focused()), Some(previous));
        },
    );
    assert!(!pv.enlarged());
    assert!(!escaped);
}

#[test]
fn closing_drops_pending_detail_and_hidden_windows_dismiss_the_image() {
    let ctx = Context::default();
    let mut pv = Previews {
        demo_zoom: None,
        ..Default::default()
    };
    let mut view = Lightbox::new(&ctx, String::new(), shown(&ctx));
    let (tx, rx) = mpsc::channel();
    view.pending = Some(rx);
    pv.lightbox = Some(view);
    pv.lightbox(&ctx, &crate::theme::Theme::default().palette(), None);
    assert!(!pv.enlarged());
    assert!(tx.send(Err(lp::Failure::Unavailable)).is_err());
}

#[test]
fn escape_is_the_enlarged_picture_s_only_in_the_window_it_is_shown_in() {
    let ctx = Context::default();
    let owner = Id::unique("conversations");
    let outside = Some(crate::outside::viewport(owner));
    let other = Some(crate::outside::viewport(Id::unique("inventory")));
    let mut pv = Previews {
        demo_zoom: None,
        ..Default::default()
    };
    // no picture: the key is never taken
    assert!(!pv.takes_escape(&ctx, None));
    pv.lightbox = Some(Lightbox::new(&ctx, String::new(), shown(&ctx)));
    // Conversations inside the viewer's window
    assert!(pv.takes_escape(&ctx, None));
    assert!(!pv.takes_escape(&ctx, other));
    // Conversations in its window outside: Escape in the viewer's own
    // window keeps its use there
    crate::outside::want(&ctx, owner, true);
    crate::outside::set_native(&ctx, owner, true);
    assert!(pv.takes_escape(&ctx, outside));
    assert!(!pv.takes_escape(&ctx, None));
    assert!(!pv.takes_escape(&ctx, other));
    // asked outside, its window not there yet: still drawn inside
    crate::outside::set_native(&ctx, owner, false);
    assert!(pv.takes_escape(&ctx, None));
}

#[test]
fn close_accelerator_dismisses_the_image_before_its_conversation() {
    let ctx = Context::default();
    let owner = Id::unique("conversations");
    let p = crate::theme::Theme::default().palette();
    let mut pv = Previews {
        demo_zoom: None,
        ..Default::default()
    };
    pv.lightbox = Some(Lightbox::new(&ctx, String::new(), shown(&ctx)));
    let _ = run_pass(&ctx, input(vec![]), |ctx| {
        crate::ui::widgets::Floater::new("conversations", "Chat", Pos2::ZERO, Vec2::new(500.0, 350.0)).show(ctx, &p, &mut true, |_| {});
        crate::ui::close_key::shown(ctx, owner);
    });
    let _ = run_pass(
        &ctx,
        input(vec![egui::Event::Key {
            key: egui::Key::W,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]),
        |ctx| {
            crate::ui::close_key::begin(ctx);
            pv.lightbox_keys(ctx);
            assert!(!crate::ui::close_key::take(ctx, owner));
            assert!(!pv.enlarged());
        },
    );
}

#[test]
fn hosted_video_rearms_after_autoplay_is_enabled() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let url = "https://vimeo.com/123456789";
    let (target, start) = lp::decide(&lp::Settings::default(), lp::Place::Im, lp::Sender::Resident, url).unwrap();
    let lp::Target::Clip(clip) = &target else {
        panic!("a hosted video should resolve to a clip");
    };
    let mut pv = Previews::default();
    pv.settings.autoplay_video = false;
    pv.cache.insert(
        url.into(),
        crate::ui::chat::previews::Cached {
            entry: Entry::Video {
                title: "Hosted video".into(),
                channel: String::new(),
                thumbnail: None,
                aspect: 16.0 / 9.0,
                clip: Some(clip.clone()),
            },
            used: 0,
        },
    );
    let mut rect = Rect::NOTHING;
    let _ = run_ui(&ctx, input(vec![]), |ui| {
        card(ui, &p, &mut pv, 7, url, &target, start);
        rect = ui.min_rect();
    });
    assert!(!pv.playing());
    let play = Pos2::new(rect.center().x, rect.top() + 50.0);
    for pressed in [true, false] {
        let _ = run_ui(&ctx, input(vec![egui::Event::PointerMoved(play), pointer(play, pressed)]), |ui| {
            card(ui, &p, &mut pv, 7, url, &target, start);
        });
    }
    assert!(pv.playing.as_ref().is_some_and(|v| !v.muted));
    pv.playing = None;
    pv.settings.autoplay_video = true;
    let _ = run_ui(&ctx, input(vec![]), |ui| card(ui, &p, &mut pv, 7, url, &target, start));
    assert!(pv.playing.as_ref().is_some_and(|v| !v.muted && v.automatic));
    pv.playing = None;
    let _ = run_ui(&ctx, input(vec![]), |ui| card(ui, &p, &mut pv, 8, url, &target, lp::Start::Ask));
    assert!(!pv.playing());
    let _ = run_ui(&ctx, input(vec![]), |ui| card(ui, &p, &mut pv, 8, url, &target, start));
    assert!(pv.playing.as_ref().is_some_and(|v| !v.muted && v.automatic && !v.window));
}

#[test]
fn autoplay_keeps_its_card_size_between_the_start_and_stop_scroll_boundaries() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let url = "https://i.imgur.com/example.mp4";
    let (target, start) = lp::decide(&lp::Settings::default(), lp::Place::Im, lp::Sender::Resident, url).unwrap();
    let lp::Target::Clip(clip) = &target else {
        panic!("a direct video should resolve to a clip");
    };
    let mut pv = Previews {
        web: Some(crate::ui::chat::previews::WebEnv {
            paths: None,
            browser: aurora_media::BrowserSettings::default(),
            volume: 1.0,
        }),
        ..Default::default()
    };
    pv.cache.insert(
        url.into(),
        crate::ui::chat::previews::Cached {
            entry: Entry::Video {
                title: "Direct video".into(),
                channel: String::new(),
                thumbnail: None,
                aspect: 16.0 / 9.0,
                clip: Some(clip.clone()),
            },
            used: 0,
        },
    );
    let draw = |pv: &mut Previews, shown_height: f32| {
        let mut size = Vec2::ZERO;
        let _ = run_ui(&ctx, input(vec![]), |ui| {
            let viewport = Rect::from_min_size(ui.cursor().min, Vec2::new(800.0, shown_height));
            ui.set_clip_rect(ui.clip_rect().intersect(viewport));
            card(ui, &p, pv, 7, url, &target, start);
            size = ui.min_rect().size();
            pv.player_window(ui.ctx(), &p);
        });
        size
    };
    let poster = draw(&mut pv, 70.0);
    assert!(!pv.playing());
    let _ = draw(&mut pv, 130.0);
    assert!(pv.playing());
    for _ in 0..5 {
        assert_eq!(draw(&mut pv, 70.0), poster);
        assert!(pv.playing(), "a partially visible video should not lose its player");
    }
    for _ in 0..5 {
        draw(&mut pv, 8.0);
    }
    assert!(!pv.playing());
    draw(&mut pv, 70.0);
    assert!(!pv.playing(), "the video should wait until most of it is visible again");
    draw(&mut pv, 130.0);
    assert!(pv.playing());
}

#[test]
fn video_hover_actions_copy_the_original_url_and_use_the_browser_confirmation_path() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let url = "https://youtu.be/jNQXAC9IVRw?t=5";
    let (target, _) = lp::decide(&lp::Settings::default(), lp::Place::Im, lp::Sender::Resident, url).expect("a supported video");
    let mut pv = Previews {
        demo_zoom: None,
        ..Default::default()
    };
    pv.settings.autoplay_video = false;
    pv.cache.insert(
        url.into(),
        crate::ui::chat::previews::Cached {
            entry: Entry::Video {
                title: "Demo video".into(),
                channel: "Demo channel".into(),
                thumbnail: None,
                aspect: 16.0 / 9.0,
                clip: None,
            },
            used: 0,
        },
    );
    let mut rect = Rect::NOTHING;
    let _ = run_ui(&ctx, input(vec![]), |ui| {
        card(ui, &p, &mut pv, 7, url, &target, lp::Start::Load);
        rect = ui.min_rect();
    });
    let mut frame = |events| {
        run_ui(&ctx, input(events), |ui| {
            card(ui, &p, &mut pv, 7, url, &target, lp::Start::Load);
        })
    };
    let open = Pos2::new(rect.right() - 18.0, rect.bottom() - 26.0);
    let copy = open - Vec2::new(28.0, 0.0);
    for _ in 0..20 {
        let _ = frame(vec![egui::Event::PointerMoved(copy)]);
    }
    let _ = frame(vec![pointer(copy, true)]);
    let output = frame(vec![pointer(copy, false)]);
    assert!(
        output
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(command, egui::OutputCommand::CopyText(text) if text == url))
    );
    let _ = frame(vec![egui::Event::PointerMoved(open), pointer(open, true)]);
    let _ = frame(vec![pointer(open, false)]);
    assert!(
        crate::ui::context::take_requests(&ctx)
            .iter()
            .any(|action| matches!(action, crate::ui::context::CtxAction::OpenUrl(link) if link == url))
    );
    assert!(pv.playing.is_none(), "URL actions do not start a video");
}

#[test]
fn hover_link_action_copies_the_url_without_enlarging_or_copying_pixels() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let url = "https://i.imgur.com/test.png";
    let mut pv = Previews {
        demo_zoom: None,
        ..Default::default()
    };
    pv.cache.insert(
        url.into(),
        crate::ui::chat::previews::Cached {
            entry: Entry::Picture(shown(&ctx)),
            used: 0,
        },
    );
    let mut frame = |events| {
        run_ui(&ctx, input(events), |ui| {
            card(ui, &p, &mut pv, 7, url, &lp::Target::Picture, lp::Start::Load);
        })
    };
    let at = Pos2::new(179.0, 21.0);
    let _ = frame(vec![egui::Event::PointerMoved(at)]);
    let _ = frame(vec![pointer(at, true)]);
    let out = frame(vec![pointer(at, false)]);
    assert!(
        out.platform_output
            .commands
            .iter()
            .any(|command| matches!(command, egui::OutputCommand::CopyText(text) if text == url))
    );
    assert!(crate::ui::chat::previews::clipboard::take(&ctx).is_none());
    assert!(crate::ui::context::take_requests(&ctx).is_empty());
    assert!(!pv.enlarged() && !pv.image_window_open());
}

#[test]
fn hover_actions_copy_pixels_and_open_an_independent_image_window() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let url = "https://i.imgur.com/test.png";
    let image = shown(&ctx);
    let expected = image.copy.clone();
    let mut pv = Previews {
        demo: true,
        demo_zoom: None,
        ..Default::default()
    };
    pv.cache.insert(
        url.into(),
        crate::ui::chat::previews::Cached {
            entry: Entry::Picture(image),
            used: 0,
        },
    );
    let mut frame = |events| {
        let _ = run_ui(&ctx, input(events), |ui| {
            card(ui, &p, &mut pv, 7, url, &lp::Target::Picture, lp::Start::Load)
        });
    };
    frame(vec![]);
    let copy = Pos2::new(269.0, 21.0);
    frame(vec![egui::Event::PointerMoved(copy)]);
    frame(vec![pointer(copy, true)]);
    frame(vec![pointer(copy, false)]);
    let copied = crate::ui::chat::previews::clipboard::take(&ctx).expect("Copy queues the picture, not its link");
    assert_eq!(copied.size, expected.size);
    assert_eq!(copied.pixels, expected.pixels);
    assert!(!pv.enlarged());
    assert!(!pv.image_window_open());
    let window = Pos2::new(239.0, 21.0);
    let mut frame = |events| {
        let _ = run_ui(&ctx, input(events), |ui| {
            card(ui, &p, &mut pv, 7, url, &lp::Target::Picture, lp::Start::Load)
        });
    };
    frame(vec![egui::Event::PointerMoved(window)]);
    frame(vec![pointer(window, true)]);
    frame(vec![pointer(window, false)]);
    assert!(pv.image_window_open());
    assert!(!pv.enlarged(), "The new icon must not darken the conversation");
    let _ = run_pass(&ctx, input(vec![]), |ctx| {
        pv.lightbox(ctx, &p, None); // the chat was closed
        pv.player_window(ctx, &p);
    });
    assert!(pv.image_window_open(), "Closing the chat must keep the detached image");
    let id = Id::unique("link_preview_image");
    assert!(egui::AreaState::load(&ctx, id).is_some());
    assert!(
        ctx.memory(|m| m.areas().parent_layer(egui::LayerId::new(egui::Order::Middle, id)))
            .is_none()
    );
}

/// Conversations in its window outside the viewer's (#5034): drawn in that
/// window's pass, as `chat::show` now draws it, the enlarged picture shows
/// there and takes that window's click and Escape, though the
/// "conversations" layer it joins inside does not exist there.
#[test]
fn an_enlarged_picture_outside_is_drawn_and_closed_in_that_window() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let ctx = Context::default();
    ctx.set_embed_viewports(false);
    let p = crate::theme::Theme::default().palette();
    let outside = egui::ViewportId::from_hash_of("test outside conversations");
    let bounds = Rect::from_min_size(Pos2::new(10.0, 40.0), Vec2::new(480.0, 300.0));
    // the shapes the window outside drew, and its events at the next pass
    let drawn = Rc::new(RefCell::new(0usize));
    let events: Rc<RefCell<Vec<egui::Event>>> = Rc::default();
    let (for_pass, events_for_pass) = (drawn.clone(), events.clone());
    Context::set_immediate_viewport_renderer(move |ctx, viewport| {
        let egui::ImmediateViewport {
            ids, mut viewport_ui_cb, ..
        } = viewport;
        let info = egui::ViewportInfo {
            parent: Some(ids.parent),
            ..Default::default()
        };
        let input = egui::RawInput {
            viewport_id: ids.this,
            viewports: std::iter::once((ids.this, info)).collect(),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(520.0, 400.0))),
            events: std::mem::take(&mut *events_for_pass.borrow_mut()),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| viewport_ui_cb(ui));
        out.textures_delta.clear();
        *for_pass.borrow_mut() = out.shapes.len();
    });
    let mut pv = Previews {
        demo_zoom: None,
        ..Default::default()
    };
    pv.lightbox = Some(Lightbox::new(&ctx, "https://i.imgur.com/test.png".to_owned(), shown(&ctx)));
    let frame = |pv: &mut Previews| {
        let _ = run_pass(&ctx, input(vec![]), |ctx| {
            ctx.show_viewport_immediate(outside, egui::ViewportBuilder::default(), |ui, _| {
                // the window's body, as Conversations draws it outside
                ui.label("the conversation");
                pv.lightbox_keys(ui.ctx());
                pv.lightbox(ui.ctx(), &p, Some(bounds));
            });
        });
    };
    frame(&mut pv);
    frame(&mut pv);
    assert!(*drawn.borrow() > 3, "the picture is drawn in the window outside");
    // a click on the dim margin, beside the picture of this wide window:
    // its layer must take the window's pointer
    let margin = Pos2::new(bounds.left() + 20.0, bounds.center().y);
    for event in [egui::Event::PointerMoved(margin), pointer(margin, true), pointer(margin, false)] {
        events.borrow_mut().push(event);
        frame(&mut pv);
    }
    assert!(!pv.enlarged(), "a click on the margin outside closes it");
    pv.lightbox = Some(Lightbox::new(&ctx, "https://i.imgur.com/test.png".to_owned(), shown(&ctx)));
    frame(&mut pv);
    events.borrow_mut().push(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    frame(&mut pv);
    assert!(!pv.enlarged(), "Escape in the window outside closes it");
    // Ctrl+W there: the window takes the key before its body runs
    // (`Floater::show_outside`) and hears it as its close key at the next
    // frame. The picture must take it first, in the viewer's pass, and close
    // in the window's; the window stays open.
    let owner = egui::Id::unique("conversations");
    pv.lightbox = Some(Lightbox::new(&ctx, "https://i.imgur.com/test.png".to_owned(), shown(&ctx)));
    frame(&mut pv);
    events.borrow_mut().push(egui::Event::Key {
        key: egui::Key::W,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    });
    let mut window_closed = false;
    for _ in 0..2 {
        let _ = run_pass(&ctx, input(vec![]), |ctx| {
            crate::ui::close_key::begin(ctx);
            pv.lightbox_close_key_outside(ctx);
            window_closed |= crate::ui::close_key::take(ctx, owner);
            ctx.show_viewport_immediate(outside, egui::ViewportBuilder::default(), |ui, _| {
                crate::ui::close_key::pressed_outside(ui.ctx(), owner);
                ui.label("the conversation");
                pv.lightbox_keys(ui.ctx());
                pv.lightbox(ui.ctx(), &p, Some(bounds));
            });
        });
    }
    assert!(!pv.enlarged(), "Ctrl+W in the window outside closes the picture");
    assert!(!window_closed, "and leaves the Conversations window open");
}

/// Escape closes the picture's own window as its cross does: it opens inside
/// the next time.
#[test]
fn the_picture_s_window_closed_by_escape_opens_inside_the_next_time() {
    let ctx = Context::default();
    let p = crate::theme::Theme::default().palette();
    let id = Id::unique("link_preview_image");
    let mut view = Lightbox::new(&ctx, "https://i.imgur.com/test.png".into(), shown(&ctx));
    let mut frame = |events| {
        let mut closed = false;
        let _ = run_pass(&ctx, input(events), |ctx| closed |= view.window(ctx, &p));
        closed
    };
    for _ in 0..3 {
        assert!(!frame(vec![]));
    }
    crate::outside::want(&ctx, id, true);
    crate::outside::set_native(&ctx, id, true);
    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    assert!(frame(vec![escape]));
    assert!(!crate::outside::wanted(&ctx, id));
}
