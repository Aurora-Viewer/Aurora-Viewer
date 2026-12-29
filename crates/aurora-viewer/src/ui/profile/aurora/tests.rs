// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpanelprofile.cpp, newview/llpanelprofile.h
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;
use aurora_net::profile::flags;

/// The texts of one frame of the window's body `width` wide, top to bottom
/// then left to right.
fn body_texts(world: &World, w: &mut Window, width: f32) -> Vec<String> {
    body_texts_with(world, w, width, true)
}

/// `body_texts`, with the friendship rights bar shown or hidden.
fn body_texts_with(world: &World, w: &mut Window, width: f32, friend_rights: bool) -> Vec<String> {
    let shapes = body_shapes(world, w, width, friend_rights);
    fn collect(shape: &egui::Shape, out: &mut Vec<(f32, f32, String)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.pos.y.round(), t.pos.x, t.galley.text().to_owned())),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    shapes.iter().for_each(|s| collect(&s.shape, &mut texts));
    // a row's texts sit within a few points of each other
    texts.sort_by(|a, b| {
        ((a.0 / 6.0).round(), a.1)
            .partial_cmp(&((b.0 / 6.0).round(), b.1))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    texts.into_iter().map(|(_, _, t)| t).collect()
}

/// The shapes of the second frame of the window's body `width` wide.
fn body_shapes(world: &World, w: &mut Window, width: f32, friend_rights: bool) -> Vec<egui::epaint::ClippedShape> {
    let p = crate::theme::Theme::default().palette();
    let ctx = egui::Context::default();
    let mut emoji = Emoji::load();
    let browser = crate::media::browser_settings(std::path::Path::new("."), "fr", &Default::default());
    let web = WebContext {
        paths: None,
        browser: &browser,
        cookie: None,
        profile_base: None,
    };
    let (pics, images, banners) = (HashMap::new(), HashMap::new(), HashMap::new());
    let (mut want_names, mut wanted_pics, mut wanted_images) = (HashSet::new(), HashSet::new(), HashSet::new());
    let (mut actions, mut pick_picture) = (Vec::new(), None);
    let mut shapes = Vec::new();
    // the texts follow the server's, as `ProfileUi::show` makes them
    if let Some(pr) = world.profiles.get(&w.id) {
        w.about.sync(&pr.sl_about);
        if let Some(n) = &pr.notes {
            w.notes.sync(n);
        }
    }
    // a second frame: the first one measures
    for _ in 0..2 {
        let mut env = Env {
            p: &p,
            emoji: &mut emoji,
            pics: &pics,
            images: &images,
            banners: &banners,
            world,
            want_names: &mut want_names,
            web: &web,
            wanted_pics: &mut wanted_pics,
            wanted_images: &mut wanted_images,
            actions: &mut actions,
            pick_picture: &mut pick_picture,
            friend_rights,
        };
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 1400.0))),
                ..Default::default()
            },
            |ui| body(ui, &mut env, w),
        );
        output.textures_delta.clear();
        shapes = output.shapes;
    }
    shapes
}

/// `want` appears in `texts` in this order.
fn assert_in_order(texts: &[String], want: &[&str]) {
    let mut at = 0;
    for w in want {
        let found = texts[at..].iter().position(|t| t.contains(w));
        assert!(found.is_some(), "{w:?} after the previous one in {texts:?}");
        at += found.unwrap_or(0) + 1;
    }
}

fn friend_world() -> (World, Uuid) {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let id = Uuid::from_u128(0xF00D);
    world.social.friends.push(Friend {
        id,
        online: true,
        rights_given: rights::ONLINE_STATUS | rights::MAP_LOCATION,
        rights_has: rights::ONLINE_STATUS | rights::MAP_LOCATION | rights::MODIFY_OBJECTS,
    });
    world.profiles.insert(AvatarProfile {
        id,
        sl_about: "Musicienne du dimanche".into(),
        born: Some((aurora_net::profile::days_from_civil(2019, 4, 2) * 86_400) as f64),
        customer_type: "Premium".into(),
        flags: flags::IDENTIFIED,
        groups: vec![aurora_net::ProfileGroup {
            id: Uuid::from_u128(0x6E),
            name: "Aurora Builders".into(),
            insignia: Uuid::nil(),
        }],
        notes: Some("Rencontrée à la plage".into()),
        ..Default::default()
    });
    (world, id)
}

#[test]
fn a_friends_profile_reads_in_the_order_of_the_mockup() {
    let (world, id) = friend_world();
    let mut w = Window::new(id);
    let texts = body_texts(&world, &mut w, 960.0);
    let tr = aurora_i18n::text;
    // the date in the order of the language the tests run in
    let birth = world
        .profiles
        .get(&id)
        .and_then(|pr| profiles::birth_line(pr, false, now()))
        .unwrap_or_default();
    // who it is, then the tabs along the banner's bottom; the buttons sit
    // on the line of the picture, beside who it is
    assert!(texts.iter().any(|t| t == tr("ui-profile-aurora-conversation")));
    assert_in_order(
        &texts,
        &[
            &birth,
            tr("ui-profile-aurora-friend"),
            tr("world-profiles-premium"),
            tr("ui-profile-aurora-view-in-people"),
            tr("ui-profile-aurora-tab-profile"),
            tr("ui-profile-aurora-tab-picks"),
            tr("ui-profile-aurora-tab-classifieds"),
            tr("ui-profile-aurora-tab-first-life"),
            tr("ui-profile-aurora-tab-web"),
            tr("common-notes"),
            &aurora_i18n::upper(tr("ui-profile-aurora-about")),
            "Musicienne du dimanche",
        ],
    );
    // the right column
    assert_in_order(
        &texts,
        &[
            tr("common-notes"),
            &aurora_i18n::upper(tr("ui-profile-aurora-infos")),
            tr("ui-profile-aurora-account"),
            tr("ui-profile-aurora-partner"),
            tr("ui-profile-aurora-permissions"),
            tr("ui-profile-aurora-key"),
            &aurora_i18n::upper(&aurora_i18n::tr!("ui-profile-aurora-groups", count = 1)),
            "Aurora Builders",
            &aurora_i18n::upper(tr("ui-profile-aurora-private-notes")),
            "Rencontrée à la plage",
        ],
    );
    assert!(texts.iter().all(|t| !t.contains(tr("ui-profile-aurora-add-friend"))));
    assert!(texts.iter().all(|t| t != tr("ui-profile-aurora-friendship")));
    // ending the friendship is in the "…" menu, giving a drop anywhere on
    // the window (#1089)
    assert!(texts.iter().all(|t| !t.contains(tr("ui-profile-aurora-remove-friend"))));
}

#[test]
fn a_friends_rights_can_be_hidden() {
    let (world, id) = friend_world();
    let tr = aurora_i18n::text;
    for width in [960.0, 380.0] {
        let mut w = Window::new(id);
        let texts = body_texts_with(&world, &mut w, width, false);
        assert!(texts.iter().all(|t| t != tr("ui-profile-aurora-permissions")), "{width}");
        assert!(
            texts.iter().any(|t| t.contains("Musicienne du dimanche")),
            "{width}: the cards stay"
        );
    }
    // a stranger's "Add friend" is not a right: it stays, on its line
    // of Info
    let mut stranger = world;
    stranger.social.friends.clear();
    let mut w = Window::new(id);
    let texts = body_texts_with(&stranger, &mut w, 960.0, false);
    assert_in_order(
        &texts,
        &[
            tr("ui-profile-aurora-partner"),
            tr("ui-profile-aurora-friendship"),
            tr("ui-profile-aurora-add-friend"),
            tr("ui-profile-aurora-key"),
        ],
    );
}

#[test]
fn the_compact_window_stacks_its_cards() {
    let (world, id) = friend_world();
    let mut w = Window::new(id);
    let texts = body_texts(&world, &mut w, 380.0);
    let tr = aurora_i18n::text;
    // the tabs in a drop-down list, About and Info without their heads
    assert!(
        texts
            .iter()
            .any(|t| t == &aurora_i18n::tr!("ui-profile-aurora-sections", count = 6))
    );
    assert!(texts.iter().all(|t| t != tr("ui-profile-aurora-tab-picks")));
    assert!(texts.iter().all(|t| *t != tr("ui-profile-aurora-about").to_uppercase()));
    assert!(texts.iter().all(|t| t != tr("ui-profile-aurora-view-in-people")));
    assert_in_order(
        &texts,
        &[
            tr("ui-profile-aurora-tab-profile"),
            "Musicienne du dimanche",
            tr("ui-profile-aurora-account"),
            tr("ui-profile-aurora-permissions"),
            "Aurora Builders",
            &tr("ui-profile-aurora-private-notes").to_uppercase(),
        ],
    );
}

#[test]
fn our_own_profile_in_edit_mode() {
    let (mut world, id) = friend_world();
    world.agent_id = id;
    world.social.friends.clear();
    let mut w = Window::new(id);
    let texts = body_texts(&world, &mut w, 960.0);
    let tr = aurora_i18n::text;
    assert!(texts.iter().any(|t| t == tr("ui-profile-aurora-edit")));
    // our own notes are there too (LLPanelProfile always has
    // panel_profile_notes, #1737); rights and friendship are not
    assert!(texts.iter().any(|t| t == tr("common-notes")));
    assert!(
        texts
            .iter()
            .all(|t| t != tr("ui-profile-aurora-permissions") && t != tr("ui-profile-aurora-friendship"))
    );
    w.editing = true;
    w.about.text.push_str(" !");
    let texts = body_texts(&world, &mut w, 960.0);
    assert_in_order(
        &texts,
        &[
            tr("ui-profile-aurora-view-as-others"),
            tr("ui-profile-aurora-done"),
            &tr("ui-profile-aurora-visibility").to_uppercase(),
            tr("common-show-in-search"),
            &aurora_i18n::tr!("ui-profile-aurora-unsaved", parts = tr("ui-profile-aurora-part-bio")),
        ],
    );
}

fn facts(friend: bool, common: usize, blocked: bool) -> Facts {
    Facts {
        friend,
        common,
        blocked,
        ..Facts::default()
    }
}

#[test]
fn a_friends_badges_follow_the_mockup() {
    let p = crate::theme::Theme::default().palette();
    let f = Facts {
        account: Some(("Premium", false)),
        sets: vec![("Famille".into(), p.rose)],
        ..facts(true, 1, false)
    };
    assert_eq!(
        badges(&f, false),
        [
            Badge::Friend,
            Badge::Common(1),
            Badge::Account("Premium", false),
            Badge::Set("Famille".into(), p.rose),
            Badge::People,
        ]
    );
}

#[test]
fn a_blocked_stranger_and_our_own_profile() {
    // compact: the link to People moves to "…"
    assert_eq!(badges(&facts(false, 2, true), true), [Badge::Common(2), Badge::Blocked]);
    assert_eq!(badges(&facts(false, 0, false), false), [Badge::People]);
    // ourselves: no groups "in common", no link to ourselves in People
    let own = Facts {
        own: true,
        common: 2,
        account: Some(("Premium", false)),
        ..Facts::default()
    };
    assert_eq!(badges(&own, false), [Badge::Account("Premium", false)]);
}

#[test]
fn the_header_buttons() {
    use Act::*;
    let full = [Conversation, Call, OfferTeleport, Pay, Block, More];
    assert_eq!(header_acts(false, false, true, false), full);
    assert_eq!(
        header_acts(false, false, false, false),
        full,
        "the add button replaces the rights bar"
    );
    assert_eq!(header_acts(false, false, true, true), full);
    assert_eq!(
        header_acts(false, false, false, true),
        [Conversation, AddFriend, OfferTeleport, Pay, Block, More],
        "a stranger's compact row offers the friendship"
    );
    assert_eq!(header_acts(true, false, false, false), [Edit]);
    assert_eq!(header_acts(true, true, false, true), [ViewAsOthers, Done]);
}

#[test]
fn a_click_on_a_right_we_grant() {
    let all = rights::ONLINE_STATUS | rights::MAP_LOCATION | rights::MODIFY_OBJECTS;
    // hiding our online status hides where we are too
    assert_eq!(
        right_change(rights::ONLINE_STATUS | rights::MAP_LOCATION, rights::ONLINE_STATUS),
        RightChange::Send(0)
    );
    // showing where we are shows that we are online
    assert_eq!(
        right_change(0, rights::MAP_LOCATION),
        RightChange::Send(rights::ONLINE_STATUS | rights::MAP_LOCATION)
    );
    // our objects: asked first, either way
    assert_eq!(
        right_change(rights::ONLINE_STATUS, rights::MODIFY_OBJECTS),
        RightChange::Ask {
            rights: rights::ONLINE_STATUS | rights::MODIFY_OBJECTS,
            grant: true
        }
    );
    assert_eq!(
        right_change(all, rights::MODIFY_OBJECTS),
        RightChange::Ask {
            rights: rights::ONLINE_STATUS | rights::MAP_LOCATION,
            grant: false
        }
    );
}

#[test]
fn the_notes_tab_is_on_every_profile() {
    assert_eq!(tabs_of(), [TAB_SL, TAB_PICKS, TAB_CLASSIFIEDS, TAB_RL, TAB_FEED, TAB_NOTES]);
}

#[test]
fn the_unsaved_bar_names_what_is_edited() {
    let mut w = Window::new(Uuid::from_u128(7));
    w.about = Edit::with("Bonjour");
    assert!(unsaved_parts(&w).is_empty());
    assert!(!has_unsaved(&w));
    w.about.text.push('!');
    w.notes = Edit::with("a");
    w.notes.text = "b".into();
    assert_eq!(
        unsaved_parts(&w),
        [
            aurora_i18n::tr!("ui-profile-aurora-part-bio"),
            aurora_i18n::tr!("ui-profile-aurora-part-notes")
        ]
    );
    assert!(has_unsaved(&w));
    // Cancel puts the server's texts back
    revert(&mut w);
    assert!(!has_unsaved(&w));
    assert_eq!(w.about.text, "Bonjour");
}

#[test]
fn the_banner_is_a_few_soft_pixels_of_the_picture() {
    // 8 x 4: red on the left half, blue on the right
    let mut rgba = Vec::new();
    for _ in 0..4 {
        for x in 0..8 {
            rgba.extend_from_slice(if x < 4 { &[200, 40, 40, 255] } else { &[40, 40, 200, 255] });
        }
    }
    let img = banner_image(8, 4, &rgba);
    assert_eq!(img.size, [12, 6], "twelve pixels wide, the picture's proportions");
    let left = img.pixels[0].to_srgba_unmultiplied();
    let right = img.pixels[11].to_srgba_unmultiplied();
    assert!(left[0] > 200 && left[2] < 40, "a little more saturated: {left:?}");
    assert!(right[2] > 200 && right[0] < 40, "{right:?}");
    assert_eq!(left[3], 230, "slightly see-through");
    // a broken buffer gives a dark banner, not a panic
    let img = banner_image(8, 4, &[]);
    assert_eq!(img.size, [12, 6]);
}

struct PhotoFixture {
    ctx: egui::Context,
    world: World,
    profiles: super::super::ProfileUi,
    images: HashMap<Uuid, egui::TextureHandle>,
    pics: HashMap<Uuid, egui::TextureHandle>,
    emoji: Emoji,
    id: Uuid,
    classic: bool,
    time: f64,
}

impl PhotoFixture {
    fn new(classic: bool, compact: bool) -> Self {
        let (mut world, id) = friend_world();
        let ctx = egui::Context::default();
        let main = Uuid::from_u128(7001);
        let first = Uuid::from_u128(7002);
        let texture = |name| ctx.load_texture(name, egui::ColorImage::filled([128, 64], Color32::GRAY), Default::default());
        let (main_texture, first_texture) = (texture("main photo"), texture("first life photo"));
        world.profiles.insert(aurora_net::AvatarProfile {
            id,
            sl_image: main,
            fl_image: first,
            fl_about: "First life biography".into(),
            ..Default::default()
        });
        let mut profiles = super::super::ProfileUi::default();
        let mut window = Window::new(id);
        window.tab = TAB_RL;
        profiles.windows.push(window);
        if compact {
            profiles.demo(&ctx, id, "compact:4");
        }
        Self {
            ctx,
            world,
            profiles,
            images: HashMap::from([(main, main_texture.clone()), (first, first_texture)]),
            pics: HashMap::from([(id, main_texture)]),
            emoji: Emoji::load(),
            id,
            classic,
            time: 0.0,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let (output, actions) = self.frame_actions(events);
        assert!(actions.is_empty(), "previewing a picture never changes the profile");
        output
    }

    fn frame_actions(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Vec<ProfileAction>) {
        self.time += 1.0 / 60.0;
        let browser = crate::media::browser_settings(std::path::Path::new("."), "en", &Default::default());
        let web = WebContext {
            paths: None,
            browser: &browser,
            cookie: None,
            profile_base: None,
        };
        let mut actions = Vec::new();
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |host| {
                actions = self.profiles.show(
                    host.ctx(),
                    &crate::theme::Theme::default().palette(),
                    &mut self.emoji,
                    &self.pics,
                    &self.images,
                    &mut self.world,
                    &mut HashSet::new(),
                    &web,
                    self.classic,
                    true,
                );
            },
        );
        output.textures_delta.clear();
        (output, actions)
    }

    fn settle(&mut self) -> egui::FullOutput {
        for _ in 0..7 {
            self.frame(Vec::new());
        }
        self.frame(Vec::new())
    }

    fn click(&mut self, point: Pos2) {
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
        }
    }

    fn image_rect(&self) -> Rect {
        self.ctx
            .data(|data| data.get_temp(egui::Id::unique(("profile_photo_preview", self.id))))
            .expect("preview image")
    }
}

fn photo_shape(output: &egui::FullOutput, find: impl Fn(&egui::Shape) -> Option<Rect>) -> Rect {
    fn visit(shape: &egui::Shape, find: &impl Fn(&egui::Shape) -> Option<Rect>) -> Option<Rect> {
        find(shape).or_else(|| match shape {
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| visit(shape, find)),
            _ => None,
        })
    }
    output
        .shapes
        .iter()
        .find_map(|shape| visit(&shape.shape, &find))
        .expect("visible photo control")
}

#[test]
fn both_profile_styles_keep_the_draft_through_retry_and_only_save_on_another_click() {
    use aurora_net::{NetCommand, PickInfo};
    use std::time::{Duration, Instant};
    let label = |output: &egui::FullOutput, target: &str| {
        photo_shape(output, |shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == target => Some(Rect::from_min_size(text.pos, text.galley.size())),
            _ => None,
        })
        .center()
    };
    let click = |f: &mut PhotoFixture, point| {
        let mut actions = Vec::new();
        for pressed in [true, false] {
            actions.extend(
                f.frame_actions(vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ])
                .1,
            );
        }
        actions
    };
    for classic in [false, true] {
        let mut f = PhotoFixture::new(classic, false);
        f.world.agent_id = f.id;
        let id = Uuid::from_u128(351);
        let pick = PickInfo {
            id,
            creator: f.id,
            pos_global: glam::DVec3::new(100.0, 120.0, 25.0),
            ..Default::default()
        };
        f.world.profiles.pick_saved(f.id, pick.clone());
        let w = &mut f.profiles.windows[0];
        w.tab = TAB_PICKS;
        w.editing = true;
        w.pick_sel = Some(id);
        w.asked.insert(id);
        w.follow_pick(&pick);
        w.pick_edit.as_mut().unwrap().0.desc = "My newer description".into();
        w.confirm_close = true;
        f.world.profiles.pick_read(f.id, id, Instant::now() - Duration::from_secs(5));
        let out = f.settle();
        label(&out, aurora_i18n::tr!("ui-profile-pick-location-pending"));
        let save = label(&out, aurora_i18n::tr!("common-save"));
        assert!(click(&mut f, save).is_empty());
        assert!(f.profiles.windows[0].confirm_close);
        let retry = label(&out, aurora_i18n::tr!("script-retry"));
        assert!(
            matches!(&click(&mut f, retry)[..], [ProfileAction::Net(NetCommand::PickInfoRequest { creator, pick })] if *creator == f.id && *pick == id)
        );
        let parcel = Uuid::from_u128(352);
        f.profiles.windows[0].asked.insert(parcel);
        f.world.profiles.pick_received(f.id, PickInfo { parcel, ..pick }, Instant::now());
        let out = f.settle(); // a reply draws the confirmed location but sends nothing
        assert!(f.profiles.windows[0].confirm_close);
        let save = label(&out, aurora_i18n::tr!("common-save"));
        assert!(
            matches!(&click(&mut f, save)[..], [ProfileAction::Net(NetCommand::PickUpdate(p))] if p.parcel == parcel && p.desc == "My newer description")
        );
        assert!(f.profiles.windows.is_empty());
    }
}

/// The server's list comes back without the pick being edited, and the next
/// one's details are not here yet: the draft, the delete question and the
/// image picker of the first pick go with it, in both styles, instead of
/// staying up over the second. The same with another tab shown.
#[test]
fn a_pick_that_leaves_the_list_takes_its_draft_question_and_picker_along() {
    use aurora_net::profile::PickInfo;
    let (first, second) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let one = vec![(second, "Workshop".to_owned())];
    for classic in [false, true] {
        for (left, tab) in [(one.clone(), TAB_PICKS), (Vec::new(), TAB_PICKS), (one.clone(), TAB_NOTES)] {
            let mut f = PhotoFixture::new(classic, false);
            f.world.agent_id = f.id;
            let pick = PickInfo {
                id: first,
                creator: f.id,
                parcel: Uuid::from_u128(3),
                name: "Beach".into(),
                ..Default::default()
            };
            f.world
                .profiles
                .merge_picks(f.id, vec![(first, "Beach".into()), (second, "Workshop".into())]);
            f.world.profiles.picks.insert(first, pick.clone());
            f.world.profiles.parcels.insert(pick.parcel, Default::default());
            let w = &mut f.profiles.windows[0];
            w.tab = TAB_PICKS;
            w.editing = true;
            w.pick_sel = Some(first);
            w.follow_pick(&pick);
            w.pick_edit.as_mut().unwrap().0.name = "Sunny beach".into();
            w.confirm_delete = Some(first);
            f.profiles.open_picker(super::super::PictureSlot::Pick(f.id), pick.snapshot);
            f.frame_actions(Vec::new());
            let w = &f.profiles.windows[0];
            assert!(w.confirm_delete == Some(first) && w.pick_edit.as_ref().is_some_and(|(e, _)| e.name == "Sunny beach"));
            assert!(f.profiles.picker.open, "still listed: nothing changes");

            let next = left.first().map(|(id, _)| *id);
            f.world.profiles.merge_picks(f.id, left);
            f.profiles.windows[0].tab = tab;
            f.frame_actions(Vec::new());
            let w = &f.profiles.windows[0];
            assert_eq!(w.pick_sel, next, "classic {classic}");
            assert!(w.pick_edit.is_none(), "classic {classic}: the draft of the pick that left");
            assert!(w.confirm_delete.is_none(), "classic {classic}: a question about the pick that left");
            assert!(!f.profiles.picker.open, "classic {classic}: a picker for the pick that left");
        }
    }
}

#[test]
fn an_inventory_texture_dropped_on_our_profile_picture_changes_it_at_once() {
    let mut f = PhotoFixture::new(false, false);
    f.world.agent_id = f.id;
    f.settle();
    let rect: Rect = f
        .ctx
        .data(|data| data.get_temp(egui::Id::unique(("aurora-profile-photo", f.id))))
        .expect("our profile picture");
    let texture = Uuid::from_u128(7101);
    let snapshot = Uuid::from_u128(7102);
    let notecard = Uuid::from_u128(7103);
    let folder = Uuid::from_u128(7104);
    let asset = Uuid::from_u128(71011);
    f.world.inventory.items.insert(
        texture,
        aurora_net::inventory::InvItem {
            id: texture,
            asset_id: asset,
            asset_type: 0,
            owner_mask: 0,
            everyone_mask: 0,
            ..Default::default()
        },
    );
    f.world.inventory.items.insert(
        snapshot,
        aurora_net::inventory::InvItem {
            id: snapshot,
            asset_id: Uuid::from_u128(71021),
            asset_type: 15,
            ..Default::default()
        },
    );
    f.world.inventory.items.insert(
        notecard,
        aurora_net::inventory::InvItem {
            id: notecard,
            asset_id: Uuid::from_u128(71031),
            asset_type: 7,
            ..Default::default()
        },
    );
    f.world.inventory.folders.insert(
        folder,
        crate::world::inventory::Folder {
            info: Default::default(),
            children: Vec::new(),
            items: Vec::new(),
            state: crate::world::inventory::FetchState::Unknown,
            library: false,
        },
    );

    // a texture or a snapshot: one `Save` of the new picture, at once; the
    // texture has no rights at all, as the reference's PERM_NONE DND filter
    for (payload, expected) in [(texture, asset), (snapshot, Uuid::from_u128(71021))] {
        egui::DragAndDrop::set_payload(&f.ctx, crate::ui::inventory::InvDrag(payload));
        f.frame_actions(vec![egui::Event::PointerMoved(rect.center())]);
        let (_, actions) = f.frame_actions(vec![
            egui::Event::PointerMoved(rect.center()),
            egui::Event::PointerButton {
                pos: rect.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            },
        ]);
        assert!(
            matches!(&actions[..], [ProfileAction::Save { target, data }] if *target == f.id && data["sl_image_id"].as_uuid() == expected),
            "{payload}: {} actions",
            actions.len()
        );
    }

    // a folder or another asset promises nothing and sends nothing
    for payload in [folder, notecard] {
        egui::DragAndDrop::set_payload(&f.ctx, crate::ui::inventory::InvDrag(payload));
        f.frame_actions(vec![egui::Event::PointerMoved(rect.center())]);
        let (_, actions) = f.frame_actions(vec![
            egui::Event::PointerMoved(rect.center()),
            egui::Event::PointerButton {
                pos: rect.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            },
        ]);
        assert!(actions.is_empty(), "{payload}: {} actions", actions.len());
    }
}

#[test]
fn our_profile_picture_still_takes_the_drop_when_the_payload_is_cleared_before_the_release() {
    // The inventory defers a release to a later pass and clears the payload
    // itself. The picture remembers the press it saw, so the drop lands when
    // the button comes up even if the payload is already gone.
    let mut f = PhotoFixture::new(false, false);
    f.world.agent_id = f.id;
    f.settle();
    let rect: Rect = f
        .ctx
        .data(|data| data.get_temp(egui::Id::unique(("aurora-profile-photo", f.id))))
        .expect("our profile picture");
    let texture = Uuid::from_u128(7201);
    let asset = Uuid::from_u128(72011);
    f.world.inventory.items.insert(
        texture,
        aurora_net::inventory::InvItem {
            id: texture,
            asset_id: asset,
            asset_type: 0,
            ..Default::default()
        },
    );
    // a press, then the texture held over the picture
    f.frame_actions(vec![
        egui::Event::PointerMoved(rect.center()),
        egui::Event::PointerButton {
            pos: rect.center(),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        },
    ]);
    egui::DragAndDrop::set_payload(&f.ctx, crate::ui::inventory::InvDrag(texture));
    f.frame_actions(vec![egui::Event::PointerMoved(rect.center())]);
    // the payload goes before the profile sees the release
    egui::DragAndDrop::clear_payload(&f.ctx);
    let (_, actions) = f.frame_actions(vec![
        egui::Event::PointerMoved(rect.center()),
        egui::Event::PointerButton {
            pos: rect.center(),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        },
    ]);
    assert!(
        matches!(&actions[..], [ProfileAction::Save { target, data }] if *target == f.id && data["sl_image_id"].as_uuid() == asset),
        "{} actions",
        actions.len()
    );
}

#[test]
fn profile_photo_click_opens_the_right_asset_in_both_profile_styles_and_compact_layout() {
    for (classic, compact) in [(false, false), (false, true), (true, false)] {
        for first_life in [false, true] {
            let mut f = PhotoFixture::new(classic, compact);
            f.profiles.windows[0].tab = if first_life { TAB_RL } else { TAB_SL };
            let output = f.settle();
            let asset = Uuid::from_u128(if first_life { 7002 } else { 7001 });
            let texture = f.images[&asset].id();
            let rect = photo_shape(&output, |shape| match shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture => Some(mesh.calc_bounds()),
                egui::Shape::Rect(rect) if rect.brush.as_ref().is_some_and(|brush| brush.fill_texture_id == texture) => Some(rect.rect),
                _ => None,
            });
            f.click(rect.center());
            let photo = f.profiles.windows[0].photo.as_ref().expect("photo opens on click");
            assert_eq!(matches!(photo.slot, PictureSlot::FirstLife), first_life);
            assert_eq!(photo.asset, asset);
            f.settle();
            assert!((f.image_rect().aspect_ratio() - 2.0).abs() < 0.01);
        }
    }
}

#[test]
fn changing_or_removing_a_profile_photo_drops_old_pixels_and_retains_display_options() {
    let mut f = PhotoFixture::new(false, false);
    f.profiles.windows[0].open_photo(PictureSlot::FirstLife, Uuid::from_u128(7002));
    let view = &mut f.profiles.windows[0].photo.as_mut().expect("preview").view;
    view.display.ratio = 6;
    view.dimensions = Some((1024, 512));
    view.image = Some(f.images[&Uuid::from_u128(7002)].clone());
    let mut scene = crate::scene::Scene::new(std::env::temp_dir(), f.world.avatar_lib.clone());
    let replacement = Uuid::from_u128(7003);
    f.world.profiles.insert(aurora_net::AvatarProfile {
        id: f.id,
        fl_image: replacement,
        ..Default::default()
    });
    f.profiles.prepare_photos(&f.ctx, &mut scene, &f.world);
    let photo = f.profiles.windows[0].photo.as_ref().expect("replacement preview");
    assert_eq!(photo.asset, replacement);
    assert_eq!(photo.view.display.ratio, 6);
    assert!(photo.view.dimensions.is_none());
    assert!(photo.view.image.is_none());
    assert!(f.profiles.wanted_images.contains(&replacement));
    f.world.profiles.insert(aurora_net::AvatarProfile {
        id: f.id,
        ..Default::default()
    });
    f.profiles.prepare_photos(&f.ctx, &mut scene, &f.world);
    assert!(f.profiles.windows[0].photo.is_none());
}

#[test]
fn profile_photo_controls_change_ratio_and_use_full_dimensions_for_native_pixels() {
    let mut f = PhotoFixture::new(false, false);
    f.profiles.windows[0].open_photo(PictureSlot::FirstLife, Uuid::from_u128(7002));
    let full = f.ctx.load_texture(
        "full photo",
        egui::ColorImage::filled([1024, 512], Color32::GRAY),
        Default::default(),
    );
    let view = &mut f.profiles.windows[0].photo.as_mut().expect("preview").view;
    view.image = Some(full);
    view.dimensions = Some((1024, 512));
    let output = f.settle();
    let text = |output: &egui::FullOutput, label: &str| {
        photo_shape(output, |shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                assert_eq!(
                    text.galley.rows.len(),
                    1,
                    "each preview control, including image dimensions, stays in one piece"
                );
                Some(Rect::from_min_size(text.pos, text.galley.size()))
            }
            _ => None,
        })
    };
    text(
        &output,
        &aurora_i18n::tr!("resource-preview-dimensions", width = "1024", height = "512"),
    );
    f.click(text(&output, aurora_i18n::tr!("resource-preview-original-ratio")).center());
    let output = f.settle();
    f.click(text(&output, "16:9").center());
    let output = f.settle();
    assert!((f.image_rect().aspect_ratio() - 16.0 / 9.0).abs() < 0.01);
    f.click(text(&output, aurora_i18n::tr!("resource-preview-actual")).center());
    f.settle();
    assert_eq!(f.image_rect().size(), Vec2::new(1024.0, 512.0));
    f.ctx.set_pixels_per_point(2.0);
    f.settle();
    assert_eq!(f.image_rect().size(), Vec2::new(512.0, 256.0));
    assert!(
        egui::DragAndDrop::payload::<crate::ui::inventory::InvDrag>(&f.ctx).is_none(),
        "photos are not inventory cargo"
    );
}

#[test]
fn invite_to_group_works_in_both_profile_styles_and_is_hidden_on_own_profile() {
    let find_shape = |output: &egui::FullOutput, find: &dyn Fn(&egui::Shape) -> Option<Rect>| -> Option<Rect> {
        fn visit(shape: &egui::Shape, find: &dyn Fn(&egui::Shape) -> Option<Rect>) -> Option<Rect> {
            find(shape).or_else(|| match shape {
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| visit(s, find)),
                _ => None,
            })
        }
        output.shapes.iter().find_map(|s| visit(&s.shape, find))
    };
    let text_rect = |output: &egui::FullOutput, target: &str| {
        find_shape(output, &|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == target => Some(text.galley.rect.translate(text.pos.to_vec2())),
            _ => None,
        })
    };
    let click = |f: &mut PhotoFixture, point: Pos2| {
        let mut actions = Vec::new();
        for pressed in [true, false] {
            actions.extend(
                f.frame_actions(vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ])
                .1,
            );
        }
        actions
    };
    for (classic, compact) in [(false, false), (false, true), (true, false)] {
        let mut f = PhotoFixture::new(classic, compact);
        f.profiles.windows[0].tab = TAB_SL;
        let out = f.settle();
        let target = if classic {
            if let Some(t) = crate::ui::icons::global("users-plus") {
                let tex = t.id();
                find_shape(&out, &|shape| match shape {
                    egui::Shape::Mesh(m) if m.texture_id == tex => Some(m.calc_bounds()),
                    _ => None,
                })
                .expect("classic invite button")
            } else {
                text_rect(&out, "users-plus").expect("classic invite fallback icon")
            }
        } else {
            let label = text_rect(&out, aurora_i18n::tr!("ui-profile-aurora-invite")).expect("aurora invite link");
            // its leading users-plus icon is clickable too
            let icon_point = Pos2::new(label.left() - 9.0, label.center().y);
            let icon_actions = click(&mut f, icon_point);
            assert!(
                matches!(&icon_actions[..], [ProfileAction::InviteToGroup(id)] if *id == f.id),
                "classic {classic}, compact {compact}: icon click ({})",
                icon_actions.len()
            );
            f.time += 1.0;
            label
        };
        let actions = click(&mut f, target.center());
        assert!(
            matches!(&actions[..], [ProfileAction::InviteToGroup(id)] if *id == f.id),
            "classic {classic}, compact {compact}"
        );

        // own profile: no Invite link or button
        f.world.agent_id = f.id;
        f.world.social.friends.clear();
        let out = f.settle();
        if classic {
            assert!(text_rect(&out, "users-plus").is_none());
            if let Some(t) = crate::ui::icons::global("users-plus") {
                let tex = t.id();
                assert!(
                    find_shape(&out, &|shape| match shape {
                        egui::Shape::Mesh(m) if m.texture_id == tex => Some(m.calc_bounds()),
                        _ => None,
                    })
                    .is_none()
                );
            }
        } else {
            assert!(text_rect(&out, aurora_i18n::tr!("ui-profile-aurora-invite")).is_none());
        }
    }
}

/// The buttons of a frame, as a screen reader gets them: label and rect.
fn frame_buttons(output: &egui::FullOutput) -> Vec<(Option<String>, Rect)> {
    let Some(update) = &output.platform_output.accesskit_update else {
        return Vec::new();
    };
    update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::Button)
        .filter_map(|(_, n)| {
            let b = n.bounds()?;
            let rect = Rect::from_min_max(Pos2::new(b.x0 as f32, b.y0 as f32), Pos2::new(b.x1 as f32, b.y1 as f32));
            Some((n.label().map(str::to_owned), rect))
        })
        .collect()
}

/// Where `target` is written in a frame, its popups included.
fn text_at(output: &egui::FullOutput, target: &str) -> Option<Rect> {
    fn visit(shape: &egui::Shape, target: &str) -> Option<Rect> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == target => Some(t.galley.rect.translate(t.pos.to_vec2())),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| visit(s, target)),
            _ => None,
        }
    }
    output.shapes.iter().find_map(|s| visit(&s.shape, target))
}

/// The texts of a frame, its popups included.
fn frame_texts(output: &egui::FullOutput) -> Vec<String> {
    fn visit(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| visit(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    output.shapes.iter().for_each(|s| visit(&s.shape, &mut out));
    out
}

/// The press, then the release, of a click at `point`.
fn click_at(point: Pos2) -> [Vec<egui::Event>; 2] {
    [true, false].map(|pressed| {
        vec![
            egui::Event::PointerMoved(point),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]
    })
}

/// The button that opens the profile's menu: "…" (named for a screen
/// reader) in the Aurora window, the ☰ just right of Block in the classic one.
fn menu_button(output: &egui::FullOutput, classic: bool) -> Option<Rect> {
    let buttons = frame_buttons(output);
    if !classic {
        let more = aurora_i18n::tr!("ui-profile-more");
        return buttons.iter().find(|(l, _)| l.as_deref() == Some(more)).map(|(_, r)| *r);
    }
    let block = aurora_i18n::tr!("common-block");
    let (_, b) = buttons.iter().find(|(l, _)| l.as_deref() == Some(block))?;
    buttons
        .iter()
        .map(|(_, r)| *r)
        .filter(|r| r.left() >= b.right() && (r.center().y - b.center().y).abs() < 6.0)
        .min_by(|x, y| x.left().total_cmp(&y.left()))
}

#[test]
fn invite_to_group_is_in_both_profile_menus_and_not_on_our_own_profile() {
    let invite = aurora_i18n::tr!("ui-context-invite-to-group");
    for (classic, compact) in [(false, false), (false, true), (true, false)] {
        let case = format!("classic {classic}, compact {compact}");
        let mut f = PhotoFixture::new(classic, compact);
        f.ctx.enable_accesskit();
        f.profiles.windows[0].tab = TAB_SL;
        let out = f.settle();
        let button = menu_button(&out, classic).unwrap_or_else(|| panic!("{case}: the menu button"));
        assert!(text_at(&out, invite).is_none(), "{case}: only in the menu");
        f.click(button.center());
        let out = f.settle();
        let entry = text_at(&out, invite).unwrap_or_else(|| panic!("{case}: Invite to group in {:?}", frame_texts(&out)));
        let mut actions = Vec::new();
        for events in click_at(entry.center()) {
            actions.extend(f.frame_actions(events).1);
        }
        assert!(
            matches!(&actions[..], [ProfileAction::InviteToGroup(id)] if *id == f.id),
            "{case}: {} actions",
            actions.len()
        );

        // our own profile has no such menu
        f.world.agent_id = f.id;
        f.world.social.friends.clear();
        let out = f.settle();
        assert!(menu_button(&out, classic).is_none(), "{case}: a menu on our own profile");
        assert!(text_at(&out, invite).is_none(), "{case}");
    }
}

/// Draws `draw` alone: clicks the frame's only button (the menu's), then
/// the entry `entry` if the menu has it. Returns the menu's texts and what
/// the entry's click did.
fn menu_alone(draw: &mut dyn FnMut(&mut egui::Ui, &mut Vec<ProfileAction>), entry: &str) -> (Vec<String>, Vec<ProfileAction>) {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut time = 0.0;
    let mut frame = |events: Vec<egui::Event>| {
        time += 1.0 / 60.0;
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 900.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            // a discarded pass draws again: keep the last one's
            |ui| {
                actions.clear();
                draw(ui, &mut actions);
            },
        );
        out.textures_delta.clear();
        (out, actions)
    };
    let (out, _) = frame(Vec::new());
    let buttons = frame_buttons(&out);
    assert_eq!(buttons.len(), 1, "only the menu's button");
    for events in click_at(buttons[0].1.center()) {
        assert!(frame(events).1.is_empty(), "opening the menu does nothing");
    }
    let (out, _) = frame(Vec::new());
    let texts = frame_texts(&out);
    let mut actions = Vec::new();
    if let Some(at) = text_at(&out, entry) {
        for events in click_at(at.center()) {
            actions.extend(frame(events).1);
        }
    }
    (texts, actions)
}

#[test]
fn the_profile_menus_never_invite_ourselves() {
    let invite = aurora_i18n::tr!("ui-context-invite-to-group");
    let copy = aurora_i18n::tr!("ui-profile-copy-uri");
    let (mut world, id) = friend_world();
    let p = crate::theme::Theme::default().palette();
    let mut emoji = Emoji::load();
    let browser = crate::media::browser_settings(std::path::Path::new("."), "en", &Default::default());
    let web = WebContext {
        paths: None,
        browser: &browser,
        cookie: None,
        profile_base: None,
    };
    let (pics, images, banners) = (HashMap::new(), HashMap::new(), HashMap::new());
    let w = Window::new(id);
    for own in [false, true] {
        if own {
            world.agent_id = id;
        }
        // the classic window's ☰
        let (texts, actions) = menu_alone(
            &mut |ui, actions| super::super::overflow_menu(ui, &p, &world, w.scope, id, false, actions),
            invite,
        );
        // the Aurora window's "…"
        let f = super::facts(&world, &id, own, None);
        let (aurora_texts, aurora_actions) = menu_alone(
            &mut |ui, actions| {
                let resp = ui.add(egui::Button::new("…"));
                let (mut want_names, mut wanted_pics, mut wanted_images) = (HashSet::new(), HashSet::new(), HashSet::new());
                let mut pick_picture = None;
                let mut env = Env {
                    p: &p,
                    emoji: &mut emoji,
                    pics: &pics,
                    images: &images,
                    banners: &banners,
                    world: &world,
                    want_names: &mut want_names,
                    web: &web,
                    wanted_pics: &mut wanted_pics,
                    wanted_images: &mut wanted_images,
                    actions,
                    pick_picture: &mut pick_picture,
                    friend_rights: true,
                };
                more_menu(&resp, &mut env, &w, &f, false);
            },
            invite,
        );
        for (style, texts, actions) in [("classic", texts, actions), ("aurora", aurora_texts, aurora_actions)] {
            assert!(texts.iter().any(|t| t == copy), "{style}, own {own}: the menu is open: {texts:?}");
            if own {
                assert!(!texts.iter().any(|t| t == invite), "{style}: {texts:?}");
                assert!(actions.is_empty(), "{style}: {} actions", actions.len());
            } else {
                assert!(
                    matches!(&actions[..], [ProfileAction::InviteToGroup(i)] if *i == id),
                    "{style}: {} actions",
                    actions.len()
                );
            }
        }
    }
}

/// Our classic profile on its Classifieds tab, one classified published.
fn classic_classifieds() -> (PhotoFixture, Uuid) {
    let mut f = PhotoFixture::new(true, false);
    f.world.agent_id = f.id;
    f.world.balance = Some(1000);
    let id = Uuid::from_u128(8101);
    f.world.profiles.classified_lists.insert(f.id, vec![(id, "Workshop".into())]);
    f.world.profiles.classifieds.insert(
        id,
        aurora_net::ClassifiedInfo {
            id,
            creator: f.id,
            name: "Workshop".into(),
            desc: "Prims and links".into(),
            price: 75,
            ..Default::default()
        },
    );
    let w = &mut f.profiles.windows[0];
    w.tab = super::super::TAB_CLASSIFIEDS;
    w.classifieds_asked = true;
    w.classified_sel = Some(id);
    (f, id)
}

/// What the profile sends about classifieds over these frames.
fn classified_commands(f: &mut PhotoFixture, frames: impl IntoIterator<Item = Vec<egui::Event>>) -> Vec<aurora_net::NetCommand> {
    use aurora_net::NetCommand;
    let mut sent = Vec::new();
    for events in frames {
        for action in f.frame_actions(events).1 {
            if let ProfileAction::Net(c @ (NetCommand::ClassifiedUpdate(_) | NetCommand::ClassifiedDelete(_))) = action {
                sent.push(c);
            }
        }
    }
    sent
}

/// The window once laid out.
fn classified_frame(f: &mut PhotoFixture) -> egui::FullOutput {
    assert!(classified_commands(f, vec![Vec::new(); 7]).is_empty(), "nothing is sent on its own");
    f.frame_actions(Vec::new()).0
}

/// Clicks a text of the window; gives what is sent.
fn classified_click(f: &mut PhotoFixture, text: &str) -> Vec<aurora_net::NetCommand> {
    let out = classified_frame(f);
    let at = text_at(&out, text).unwrap_or_else(|| panic!("no {text:?} in {:?}", frame_texts(&out)));
    classified_commands(f, click_at(at.center()))
}

#[test]
fn a_classic_classified_is_published_once_its_price_is_confirmed() {
    use aurora_net::NetCommand;
    let new = aurora_i18n::tr!("ui-profile-new-2");
    let publish = aurora_i18n::tr!("ui-profile-aurora-publish-ellipsis");
    let (mut f, id) = classic_classifieds();
    assert!(classified_click(&mut f, new).is_empty());
    let w = &mut f.profiles.windows[0];
    let (e, _) = w.classified_edit.as_mut().expect("the new classified's form");
    assert!(e.id.is_nil() && e.mature, "Moderate content first, like Firestorm");
    e.name = "Open studio".into();
    let out = classified_frame(&mut f);
    assert!(text_at(&out, "Workshop").is_some() && text_at(&out, "Open studio").is_some());
    assert!(
        text_at(&out, aurora_i18n::tr!("common-edit")).is_none(),
        "the form takes the place of the view"
    );

    // not enough for the fee: said, no price is asked
    f.world.balance = Some(49);
    assert!(classified_click(&mut f, publish).is_empty());
    let out = classified_frame(&mut f);
    assert!(text_at(&out, aurora_i18n::tr!("ui-profile-aurora-classified-no-funds")).is_some());
    assert!(f.profiles.windows[0].publish.is_none());

    // the price is asked, and leaving it sends nothing
    f.world.balance = Some(1000);
    assert!(classified_click(&mut f, publish).is_empty());
    assert!(classified_click(&mut f, aurora_i18n::tr!("common-cancel")).is_empty());
    let w = &f.profiles.windows[0];
    assert!(w.publish.is_none() && w.classified_edit.is_some(), "back to the form");

    assert!(classified_click(&mut f, publish).is_empty());
    let sent = classified_click(&mut f, aurora_i18n::tr!("ui-profile-aurora-publish-button"));
    let [NetCommand::ClassifiedUpdate(c)] = &sent[..] else {
        panic!("one classified published: {sent:?}");
    };
    assert!(c.id != id && !c.id.is_nil() && c.name == "Open studio" && c.price == 50);
    let w = &f.profiles.windows[0];
    assert!(w.publish.is_none() && w.classified_edit.is_none() && w.classified_sel == Some(c.id));
}

#[test]
fn a_classic_classified_is_edited_saved_and_left() {
    use aurora_net::NetCommand;
    let (edit, save) = (aurora_i18n::tr!("common-edit"), aurora_i18n::tr!("common-save"));
    let (mut f, id) = classic_classifieds();
    assert!(classified_click(&mut f, edit).is_empty());
    assert!(classified_click(&mut f, save).is_empty(), "nothing to save yet");
    let desc = |f: &mut PhotoFixture, text: &str| {
        f.profiles.windows[0].classified_edit.as_mut().expect("the form").0.desc = text.into();
    };
    desc(&mut f, "Dropped");
    assert!(classified_click(&mut f, aurora_i18n::tr!("common-cancel")).is_empty());
    assert!(f.profiles.windows[0].classified_edit.is_none());

    assert!(classified_click(&mut f, edit).is_empty());
    desc(&mut f, "Every Saturday");
    let sent = classified_click(&mut f, save);
    assert!(
        matches!(&sent[..], [NetCommand::ClassifiedUpdate(c)]
            if c.id == id && c.desc == "Every Saturday" && c.name == "Workshop" && c.price == 75),
        "saved at what it cost: {sent:?}"
    );
    let w = &f.profiles.windows[0];
    assert!(w.classified_edit.is_none() && w.publish.is_none(), "no price for a published one");
}

#[test]
fn a_classic_classified_hides_our_place_under_showloc() {
    let new = aurora_i18n::tr!("ui-profile-new-2");
    let here = aurora_i18n::tr!("ui-profile-set-location");
    let (mut f, _) = classic_classifieds();
    f.world.rlva.configure(true);
    f.world.rlva_console_input("@showloc=n");
    assert!(classified_click(&mut f, new).is_empty());
    assert!(f.profiles.windows[0].classified_edit.is_none(), "New is greyed");
    classified_click(&mut f, aurora_i18n::tr!("common-edit"));
    classified_click(&mut f, here);
    let place = |f: &PhotoFixture| f.profiles.windows[0].classified_edit.as_ref().unwrap().0.location.clone();
    assert_eq!(place(&f), None, "the place of the classified stays");
    f.world.rlva_console_input("@showloc=y");
    classified_click(&mut f, here);
    assert!(place(&f).is_some());
    classified_click(&mut f, aurora_i18n::tr!("common-cancel"));
    classified_click(&mut f, new);
    assert!(f.profiles.windows[0].classified_edit.is_some());
}

/// "My position here" under @showloc would empty the place of a published
/// classified, and Save would send it so.
#[test]
fn an_aurora_classified_keeps_its_place_under_showloc() {
    let here = aurora_i18n::tr!("ui-profile-aurora-here");
    let (mut f, id) = classic_classifieds();
    f.classic = false;
    f.world.profiles.classifieds.get_mut(&id).unwrap().sim_name = "Harbour".into();
    let base = super::super::classifieds::edit_of(&f.world.profiles.classifieds[&id]);
    let w = &mut f.profiles.windows[0];
    w.classified_edit = Some((base.clone(), base));
    w.editing = true;
    let place = |f: &PhotoFixture| {
        let e = &f.profiles.windows[0].classified_edit.as_ref().unwrap().0;
        (e.sim_name.clone(), e.location.clone())
    };
    f.world.rlva.configure(true);
    f.world.rlva_console_input("@showloc=n");
    classified_click(&mut f, here);
    assert_eq!(place(&f), ("Harbour".into(), None), "the place of the classified stays");
    f.world.rlva_console_input("@showloc=y");
    classified_click(&mut f, here);
    assert!(place(&f).1.is_some(), "the button works again");
}

#[test]
fn a_new_classic_classified_is_deleted_without_a_word_to_the_server() {
    let (mut f, id) = classic_classifieds();
    classified_click(&mut f, aurora_i18n::tr!("ui-profile-new-2"));
    f.profiles.windows[0].confirm_delete = Some(Uuid::nil());
    assert!(classified_click(&mut f, aurora_i18n::tr!("common-yes")).is_empty());
    assert!(f.profiles.windows[0].classified_edit.is_none());
    // a published one is deleted there, with the edit of it
    let w = &mut f.profiles.windows[0];
    w.classified_sel = Some(id);
    classified_click(&mut f, aurora_i18n::tr!("common-edit"));
    f.profiles.windows[0].confirm_delete = Some(id);
    let sent = classified_click(&mut f, aurora_i18n::tr!("common-yes"));
    assert!(matches!(&sent[..], [aurora_net::NetCommand::ClassifiedDelete(d)] if *d == id));
    assert!(f.profiles.windows[0].classified_edit.is_none());
}

#[test]
fn closing_over_an_unpublished_classic_classified_says_it_is_lost() {
    let lost = aurora_i18n::tr!("ui-profile-classified-unpublished");
    let ok = aurora_i18n::tr!("common-ok");
    let (mut f, _) = classic_classifieds();
    classified_click(&mut f, aurora_i18n::tr!("ui-profile-new-2"));
    f.profiles.windows[0].confirm_close = true;
    assert!(text_at(&classified_frame(&mut f), lost).is_some());
    // the About text typed as well is asked about next, not closed over
    f.profiles.windows[0].about.text = "A new line".into();
    assert!(classified_click(&mut f, ok).is_empty());
    let out = classified_frame(&mut f);
    assert!(text_at(&out, lost).is_none());
    assert!(text_at(&out, aurora_i18n::tr!("ui-profile-there-are-unsaved-changes")).is_some());
    // Cancel there keeps both, the new classified included
    assert!(classified_click(&mut f, aurora_i18n::tr!("common-cancel")).is_empty());
    assert!(text_at(&classified_frame(&mut f), lost).is_none());
    let w = &mut f.profiles.windows[0];
    assert!(w.open && !w.confirm_close && !w.lose_classified && w.about.text == "A new line");
    assert!(super::super::classifieds::unpublished(w), "the new classified is gone");
    // closing again says it again, and Save keeps the About text alone
    w.confirm_close = true;
    assert!(classified_click(&mut f, ok).is_empty());
    let w = &mut f.profiles.windows[0];
    let mut actions = Vec::new();
    w.answer_close(super::super::CloseChoice::Save, Some(1000), &mut actions);
    assert!(!w.open && matches!(&actions[..], [ProfileAction::Save { .. }]));
}

/// OK closes when nothing else is unsaved; with another edit, the second
/// click of a double click does not answer the bar that comes next.
#[test]
fn ok_to_losing_a_classic_classified_answers_that_question_alone() {
    let ok = aurora_i18n::tr!("common-ok");
    let (mut f, _) = classic_classifieds();
    classified_click(&mut f, aurora_i18n::tr!("ui-profile-new-2"));
    f.profiles.windows[0].confirm_close = true;
    assert!(classified_click(&mut f, ok).is_empty());
    assert!(f.profiles.windows.is_empty(), "nothing else is unsaved");

    let (mut f, _) = classic_classifieds();
    classified_click(&mut f, aurora_i18n::tr!("ui-profile-new-2"));
    let w = &mut f.profiles.windows[0];
    w.confirm_close = true;
    w.about.text = "A new line".into();
    let at = text_at(&classified_frame(&mut f), ok).expect("OK in the question").center();
    let clicks = click_at(at).into_iter().chain([Vec::new(), Vec::new()]).chain(click_at(at));
    assert!(classified_commands(&mut f, clicks).is_empty());
    let w = f.profiles.windows.first().expect("the second click answered the bar");
    assert!(w.confirm_close && w.lose_classified && w.about.text == "A new line");
}

/// Saving with the window follows the rule of the form's Save: a title that
/// is refused is not sent, whatever the tab, and the form says why.
#[test]
fn a_classified_without_a_title_is_not_saved_on_closing() {
    use aurora_net::NetCommand;
    let blank = aurora_i18n::tr!("ui-profile-aurora-classified-blank-name");
    for classic in [true, false] {
        let (mut f, id) = classic_classifieds();
        f.classic = classic;
        let base = super::super::classifieds::edit_of(&f.world.profiles.classifieds[&id]);
        let w = &mut f.profiles.windows[0];
        w.classified_edit = Some((
            super::super::ClassifiedEdit {
                name: String::new(),
                ..base.clone()
            },
            base,
        ));
        w.editing = true;
        w.tab = TAB_SL;
        w.confirm_close = true;
        let mut actions = Vec::new();
        w.answer_close(super::super::CloseChoice::Save, Some(1000), &mut actions);
        assert!(actions.is_empty(), "classic {classic}: {} sent", actions.len());
        assert!(w.open && !w.confirm_close && has_unsaved(w) && w.tab == TAB_CLASSIFIEDS);
        assert!(text_at(&classified_frame(&mut f), blank).is_some(), "classic {classic}: said");

        let w = &mut f.profiles.windows[0];
        w.classified_edit.as_mut().expect("the form").0.name = "Studio".into();
        w.answer_close(super::super::CloseChoice::Save, Some(1000), &mut actions);
        assert!(!w.open);
        assert!(matches!(&actions[..], [ProfileAction::Net(NetCommand::ClassifiedUpdate(c))]
            if c.id == id && c.name == "Studio"));
    }
}

/// A price field emptied stays empty: its 50 written back would join the
/// digits typed next, and the fee is not given back.
#[test]
fn the_price_of_a_new_classified_is_the_one_typed() {
    use aurora_net::NetCommand;
    use egui::{Event, Key};
    let key = |key| {
        [true, false].map(|pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        })
    };
    let publish = aurora_i18n::tr!("ui-profile-aurora-publish-button");
    let (mut f, _) = classic_classifieds();
    classified_click(&mut f, aurora_i18n::tr!("ui-profile-new-2"));
    f.profiles.windows[0].classified_edit.as_mut().expect("the form").0.name = "Open studio".into();
    classified_click(&mut f, aurora_i18n::tr!("ui-profile-aurora-publish-ellipsis"));
    let price = |f: &PhotoFixture| f.profiles.windows[0].publish.as_ref().expect("the price asked").price.clone();
    assert_eq!(price(&f), "50");
    // the field has the focus, its text selected (`widgets::modal_keys`)
    classified_frame(&mut f);
    classified_commands(&mut f, vec![key(Key::Backspace).to_vec()]);
    classified_frame(&mut f);
    assert_eq!(price(&f), "");
    assert!(classified_click(&mut f, publish).is_empty(), "no price, nothing paid");
    assert!(f.profiles.windows[0].publish.as_ref().is_some_and(|p| p.error.is_some()));
    // (the click took the focus)
    let out = classified_frame(&mut f);
    let label = text_at(&out, aurora_i18n::tr!("ui-inventory-properties-price-l")).expect("the price's label");
    classified_commands(&mut f, click_at(Pos2::new(label.right() + 30.0, label.center().y)));
    for digit in ["1", "2", "0"] {
        classified_commands(&mut f, vec![vec![Event::Text(digit.into())]]);
    }
    assert_eq!(price(&f), "120");
    let sent = classified_click(&mut f, publish);
    assert!(matches!(&sent[..], [NetCommand::ClassifiedUpdate(c)] if c.price == 120), "{sent:?}");

    // the strip of the Aurora window
    let (mut f, _) = classic_classifieds();
    f.classic = false;
    let w = &mut f.profiles.windows[0];
    w.classified_edit = Some((Default::default(), Default::default()));
    w.classified_sel = Some(Uuid::nil());
    w.publish = Some(super::super::Publish {
        price: String::new(),
        error: None,
    });
    let out = classified_frame(&mut f);
    assert!(text_at(&out, publish).is_some(), "the strip is shown");
    assert_eq!(price(&f), "");
}

/// The picture picker closes with the edit it was opened from: its next
/// choice would go to the classified edited after it.
#[test]
fn the_picture_picker_leaves_with_its_classified() {
    use super::super::PictureSlot;
    let (mut f, id) = classic_classifieds();
    let window = f.id;
    classified_click(&mut f, aurora_i18n::tr!("common-edit"));
    let open = |f: &mut PhotoFixture, id| {
        f.profiles.picker.open("Snapshot", Uuid::nil());
        f.profiles.picker_slot = Some(PictureSlot::Classified(window, id));
        classified_frame(f);
        f.profiles.picker.open
    };
    assert!(open(&mut f, id), "it stays with the edit");
    assert!(!open(&mut f, Uuid::from_u128(8102)), "another classified is edited");
    assert!(open(&mut f, id));
    f.profiles.windows[0].classified_edit = None;
    classified_frame(&mut f);
    assert!(!f.profiles.picker.open, "the edit ended");
}

/// The 100 classifieds are counted before one more is written.
#[test]
fn new_waits_for_the_list_of_classifieds() {
    let new = aurora_i18n::tr!("ui-profile-new-2");
    let (mut f, id) = classic_classifieds();
    let editing = |f: &mut PhotoFixture, list: Option<Vec<(Uuid, String)>>| {
        match list {
            Some(list) => f.world.profiles.classified_lists.insert(f.id, list),
            None => f.world.profiles.classified_lists.remove(&f.id),
        };
        classified_click(f, new);
        f.profiles.windows[0].classified_edit.is_some()
    };
    assert!(!editing(&mut f, None), "not received yet");
    assert!(!editing(&mut f, Some(vec![(id, "Workshop".into()); 100])), "100 already");
    assert!(editing(&mut f, Some(Vec::new())), "none yet");
}

/// #6729: the status line ("Online · <region>") ran under the Conversation
/// button. At every width of the window, nothing of who it is is drawn past
/// the left edge of the header's buttons: the birth date and the status go
/// on two lines, then are cut with "…".
#[test]
fn who_it_is_never_runs_under_the_header_buttons() {
    let (mut world, id) = friend_world();
    let mut demo = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        demo.apply(event);
    }
    let handle = demo.main_region.expect("demo region");
    let mut region = demo.regions.remove(&handle).expect("demo region");
    region.name = "Forgotten Gardens of the Very Long Region Name".into();
    world.regions.insert(handle, region);
    world.coarse.insert(handle, vec![(id, glam::Vec3::splat(12.0))]);
    let status = Status::Online.label();
    let conversation = aurora_i18n::tr!("ui-profile-aurora-conversation");
    let birth_start: String = world
        .profiles
        .get(&id)
        .and_then(|pr| profiles::birth_line(pr, false, now()))
        .expect("a birth line")
        .chars()
        .take(4)
        .collect();
    let mut two_lines = false;
    for width in (640..=1200).step_by(40) {
        let mut w = Window::new(id);
        let shapes = body_shapes(&world, &mut w, width as f32, true);
        // each text's rect as drawn, cut by its clip rect
        fn visit(shape: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()).intersect(clip))),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| visit(s, clip, out)),
                _ => {}
            }
        }
        let mut texts = Vec::new();
        shapes.iter().for_each(|s| visit(&s.shape, s.clip_rect, &mut texts));
        let button = texts
            .iter()
            .find(|(t, _)| t == conversation)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("the Conversation button at {width}"));
        let (_, line) = texts
            .iter()
            .find(|(t, _)| t.starts_with(status) || t.ends_with('…') && t.chars().next() == status.chars().next())
            .unwrap_or_else(|| panic!("the status line at {width}: {texts:?}"));
        // the button's own icon sits before its name
        assert!(
            line.right() < button.left() - 20.0,
            "the status line {line:?} runs under the Conversation button {button:?} at {width}"
        );
        let birth = texts.iter().find(|(t, _)| t.starts_with(birth_start.as_str())).map(|(_, r)| *r);
        two_lines |= birth.is_some_and(|b| b.top() + 4.0 < line.top());
    }
    // a narrow window puts the status under the birth date
    assert!(two_lines, "the status never went under the birth date");
}

#[test]
fn birth_and_status_share_a_line_only_while_both_fit() {
    // both whole, with the gap between them
    assert!(meta_fits_one_line(100.0, 150.0, 100.0 + META_GAP + 150.0));
    assert!(!meta_fits_one_line(100.0, 150.0, 100.0 + META_GAP + 149.0));
    // one of them missing: the other has the line to itself
    assert!(meta_fits_one_line(0.0, 900.0, 200.0));
    assert!(meta_fits_one_line(900.0, 0.0, 200.0));
}
