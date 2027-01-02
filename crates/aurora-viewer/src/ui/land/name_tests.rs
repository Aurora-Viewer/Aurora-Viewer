// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llfloaterland.cpp, llinventory/llparcel.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llpanelexperiencepicker.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Parcel-name commits through the actual Aurora and classic windows, and
//! what drawing a pane must never send.

use super::*;
use crate::world::land::powers;
use aurora_net::land::{AL_ACCESS, AL_BAN, LandCommand, OS_LEASE_PENDING};

const ORIGINAL: &str = "Original parcel";
const RENAMED: &str = "New parcel";

pub(super) struct Harness {
    ctx: egui::Context,
    palette: Palette,
    pub(super) land: LandUi,
    pub(super) world: World,
    time: f64,
    classic: bool,
    open: bool,
    /// The saved music streams.
    streams: Vec<String>,
}
impl Harness {
    pub(super) fn new(classic: bool) -> Self {
        let ctx = egui::Context::default();
        // the icon-only buttons ("View as") are found by their names
        ctx.enable_accesskit();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
        // the icon table is the process's: another test filling it between
        // two frames would move the controls under a click. Filled before
        // the first frame, the layout stays the same (the other tests only
        // put the same icons back)
        let _icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        world.main_region = Some(10);
        world.land.select_at(10, glam::vec3(128.0, 128.0, 0.0), (256.0, 256.0));
        world.land.sel.as_mut().unwrap().parcel = Some(Arc::new(ParcelInfo {
            local_id: 7,
            name: "Original parcel".into(),
            owner_id: world.agent_id,
            status: aurora_net::land::OS_LEASED,
            area: 4096,
            region_allow_access_override: true,
            ..Default::default()
        }));
        let mut harness = Self {
            ctx,
            palette: theme.palette(),
            land: LandUi::default(),
            world,
            time: 0.0,
            classic,
            open: true,
            streams: Vec::new(),
        };
        for _ in 0..3 {
            harness.frame(vec![]);
        }
        harness.world.land.take_commands();
        harness
    }
    pub(super) fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += 0.1;
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1000.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |_| {
                self.land.show(
                    &self.ctx,
                    &self.palette,
                    &mut self.world,
                    &HashMap::new(),
                    &HashMap::new(),
                    None,
                    &mut self.streams,
                    true,
                    self.classic,
                    &mut self.open,
                );
            },
        );
        output.textures_delta.clear();
        output
    }
    fn label_rect(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(egui::Rect::from_min_size(t.pos, t.galley.size())),
            egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|s| Self::label_rect(s, label)),
            _ => None,
        }
    }
    /// The button of that name, for the screen readers: an icon-only one
    /// draws no text.
    fn button_rect(output: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
        let update = output.platform_output.accesskit_update.as_ref()?;
        update.nodes.iter().find_map(|(_, n)| {
            let b = n
                .bounds()
                .filter(|_| n.role() == egui::accesskit::Role::Button && n.label() == Some(label))?;
            Some(egui::Rect::from_min_max(
                egui::pos2(b.x0 as f32, b.y0 as f32),
                egui::pos2(b.x1 as f32, b.y1 as f32),
            ))
        })
    }
    /// Whether that text or that button is drawn.
    pub(super) fn draws(output: &egui::FullOutput, label: &str) -> bool {
        output.shapes.iter().any(|s| Self::label_rect(&s.shape, label).is_some()) || Self::button_rect(output, label).is_some()
    }
    pub(super) fn click(&mut self, label: &str) {
        let output = self.frame(vec![]);
        let pos = output
            .shapes
            .iter()
            .rev()
            .find_map(|s| Self::label_rect(&s.shape, label))
            .or_else(|| Self::button_rect(&output, label))
            .expect(label)
            .center();
        self.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        self.frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }
    fn type_name(&mut self) {
        self.click("Original parcel");
        let modifiers = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        self.frame(vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        self.frame(vec![egui::Event::Text("New parcel".into())]);
        assert_eq!(self.land.name.text, "New parcel");
    }
}

impl Harness {
    pub(super) fn parcel(&mut self) -> &mut ParcelInfo {
        Arc::make_mut(self.world.land.sel.as_mut().expect("selection").parcel.as_mut().expect("parcel"))
    }

    fn close(&mut self) {
        self.set_open(false);
    }

    pub(super) fn set_open(&mut self, open: bool) {
        self.open = open;
        self.frame(vec![]);
    }

    fn group_owned(&mut self) {
        let group = Uuid::from_u128(9);
        let parcel = self.parcel();
        parcel.owner_id = group;
        parcel.group_id = group;
        parcel.is_group_owned = true;
        self.world.groups.groups = vec![GroupMembership {
            id: group,
            name: "Parcel group".into(),
            insignia: Uuid::nil(),
            powers: powers::LAND_CHANGE_IDENTITY,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        }];
    }

    fn assert_discarded(&mut self) {
        assert!(
            !self
                .world
                .land
                .take_commands()
                .iter()
                .any(|command| matches!(command, aurora_net::NetCommand::Land(LandCommand::Update { .. })))
        );
        assert_eq!(self.land.name.text, ORIGINAL);
        assert_eq!(self.land.name.base, ORIGINAL);
        assert!(self.land.name.editing.is_none());
    }
}

#[test]
fn parcel_rename_rechecks_ownership_when_leaving_the_header() {
    let mut harness = Harness::new(false);
    harness.type_name();
    harness.parcel().owner_id = Uuid::from_u128(99);
    harness.click(aurora_i18n::tr!("ui-land-overview-manage-tab"));
    assert_eq!(harness.land.page, Page::Manage);
    assert_eq!(harness.parcel().name, ORIGINAL);
    harness.assert_discarded();
}

#[derive(Clone, Copy)]
enum PermissionLoss {
    Ownership,
    GroupPower,
    Lease,
}

impl PermissionLoss {
    fn apply(self, harness: &mut Harness) {
        match self {
            Self::Ownership => harness.parcel().owner_id = Uuid::from_u128(99),
            Self::GroupPower => harness.world.groups.groups[0].powers = 0,
            Self::Lease => harness.parcel().status = OS_LEASE_PENDING,
        }
    }
}

#[test]
fn parcel_rename_discards_a_pending_close_after_identity_rights_are_lost() {
    for classic in [false, true] {
        for loss in [PermissionLoss::Ownership, PermissionLoss::GroupPower, PermissionLoss::Lease] {
            let mut harness = Harness::new(classic);
            if matches!(loss, PermissionLoss::GroupPower) {
                harness.group_owned();
            }
            harness.type_name();
            loss.apply(&mut harness);
            harness.close();
            harness.assert_discarded();
        }
    }
}

#[test]
fn parcel_rename_rechecks_identity_rights_after_a_field_commits() {
    for classic in [false, true] {
        for loss in [PermissionLoss::Ownership, PermissionLoss::GroupPower, PermissionLoss::Lease] {
            let mut harness = Harness::new(classic);
            if matches!(loss, PermissionLoss::GroupPower) {
                harness.group_owned();
            }
            harness.type_name();
            let pending = harness.land.name.take_pending();
            loss.apply(&mut harness);
            harness.land.apply_name(&mut harness.world, pending);
            assert_eq!(harness.parcel().name, ORIGINAL);
            harness.assert_discarded();
        }
    }
}

#[test]
fn parcel_rename_with_enter_keeps_current_identity_rights_in_both_layouts() {
    for classic in [false, true] {
        let mut harness = Harness::new(classic);
        harness.type_name();
        harness.frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(harness.parcel().name, RENAMED);
    }
}

#[test]
fn parcel_rename_page_and_visitor_transitions_keep_valid_edits() {
    for visitor in [false, true] {
        let mut harness = Harness::new(false);
        harness.type_name();
        harness.click(if visitor {
            aurora_i18n::tr!("ui-land-overview-visitor")
        } else {
            aurora_i18n::tr!("ui-land-overview-manage-tab")
        });
        assert_eq!(harness.parcel().name, RENAMED);
    }
}

#[test]
fn parcel_rename_closing_keeps_valid_edits_in_both_layouts() {
    for classic in [false, true] {
        let mut harness = Harness::new(classic);
        harness.type_name();
        harness.close();
        assert!(harness.world.land.take_commands().iter().any(|command| matches!(
            command,
            aurora_net::NetCommand::Land(LandCommand::Update { update, .. }) if update.name == RENAMED
        )));
    }
}

/// #5700: a media size set by script above the fields' 1024 (the server
/// takes 2048) is neither sent nor staged by drawing the media fields.
#[test]
fn a_scripted_media_size_is_kept_by_both_layouts() {
    for classic in [false, true] {
        let mut harness = Harness::new(classic);
        let p = harness.parcel();
        p.media.mime = "text/html".into();
        p.media.width = 2048;
        p.media.height = 2048;
        if classic {
            harness.land.tab = Tab::Media;
        } else {
            harness.land.page = Page::Manage;
            harness.land.manage_sec = manage::Section::Media;
        }
        for _ in 0..4 {
            harness.frame(vec![]);
        }
        assert!(harness.land.stage.is_empty(), "nothing staged");
        assert!(
            !harness
                .world
                .land
                .take_commands()
                .iter()
                .any(|c| matches!(c, aurora_net::NetCommand::Land(LandCommand::Update { .. }))),
            "nothing sent"
        );
    }
}

/// "View as" shows the page as someone else; a purchase would still be
/// ours: no Buy pass on our own land selling passes, previewed as a visitor.
#[test]
fn a_preview_offers_no_purchase() {
    let mut harness = Harness::new(false);
    harness.parcel().flags |= aurora_net::parcel_flags::USE_PASS_LIST | aurora_net::parcel_flags::FOR_SALE;
    harness.parcel().sale_price = 10;
    harness.land.view_as = Some(aurora::Preview::Visitor);
    let output = harness.frame(vec![]);
    for label in [aurora_i18n::tr!("ui-land-foot-buy-pass"), aurora_i18n::tr!("ui-land-foot-buy-land")] {
        assert!(
            !output.shapes.iter().any(|s| Harness::label_rect(&s.shape, label).is_some()),
            "{label} while previewing"
        );
    }
}

/// A dialog of Manage confirmed on another page would go out unreviewed:
/// a new page closes it.
#[test]
fn a_new_page_closes_the_dialogs() {
    let mut harness = Harness::new(false);
    harness.land.page = Page::Manage;
    harness.frame(vec![]);
    harness.land.dialog = Some(Dialog::MediaUrl("https://example.org".into()));
    harness.frame(vec![]);
    assert!(harness.land.dialog.is_some(), "open on Manage");
    harness.click(aurora_i18n::tr!("ui-land-overview-tab"));
    assert!(harness.land.dialog.is_none());
}

impl Harness {
    /// Stage a description on Manage, as its field would.
    fn stage_description(&mut self) {
        self.land.page = Page::Manage;
        self.frame(vec![]);
        let real = self.world.land.sel.as_ref().and_then(|s| s.parcel.clone()).expect("parcel");
        self.land.stage.follow(Some((10, 7)));
        self.land.stage.update(&real, |u| u.desc = "Quiet".into());
        self.frame(vec![]);
    }

    fn updates(&mut self) -> usize {
        self.world
            .land
            .take_commands()
            .iter()
            .filter(|c| matches!(c, aurora_net::NetCommand::Land(LandCommand::Update { .. })))
            .count()
    }
}

/// Closed from the top bar or a menu with changes not saved: the review
/// asks first, as for the title bar's close. The viewer's own close
/// (RLVa) does not ask, and the changes wait.
#[test]
fn closing_with_changes_asks_first_whatever_closes_it() {
    let mut harness = Harness::new(false);
    harness.stage_description();
    harness.close();
    assert!(harness.open, "kept open for the review");
    assert!(harness.land.review && harness.land.closing);
    assert_eq!(harness.updates(), 0);
    harness.land.review = false;
    harness.land.closing = false;
    harness.land.force_close(&mut harness.world, false);
    harness.close();
    assert!(!harness.open);
    assert!(!harness.land.review);
    assert_eq!(harness.updates(), 0);
}

/// Its toolbar button or menu entry pressed with changes not saved leaves a
/// window outside there, with the question, and after Cancel; Discard and
/// Save close it, and it opens inside the next time.
#[test]
fn closed_outside_with_changes_it_asks_there_and_opens_inside_the_next_time() {
    let window = egui::Id::unique(window_id(false));
    for (answer, stays) in [
        (aurora_i18n::tr!("common-cancel"), true),
        (aurora_i18n::tr!("ui-land-m-discard-close"), false),
        (aurora_i18n::tr!("common-save"), false),
    ] {
        let mut harness = Harness::new(false);
        harness.stage_description();
        crate::outside::want(&harness.ctx, window, true);
        crate::outside::set_native(&harness.ctx, window, true);
        crate::outside::set_front_for_test(&harness.ctx, Some(window));
        widgets::toggle_floater(&harness.ctx, window_id(false), &mut harness.open);
        assert!(!harness.open, "the button closes it");
        harness.frame(vec![]);
        assert!(harness.open && harness.land.closing, "it asks first");
        assert!(crate::outside::wanted(&harness.ctx, window), "it asks where it is");
        harness.click(answer);
        assert!(!harness.land.review, "answered: {answer}");
        assert_eq!(harness.open, stays, "{answer}");
        assert_eq!(crate::outside::wanted(&harness.ctx, window), stays, "{answer}");
    }
}

/// A day change the region refuses is staged again, and the bottom bar
/// does not call it saved; one for a parcel outside the agent's region is
/// not sent.
#[test]
fn a_refused_day_change_stays_to_save() {
    let mut harness = Harness::new(false);
    harness.land.page = Page::Manage;
    harness.frame(vec![]);
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.set_day((24.0, 0.0), (6.0, 0.0));
    harness.land.save_now = true;
    harness.frame(vec![]);
    assert!(harness.land.stage.day.is_none(), "sent");
    assert!(harness.land.undo.is_some());
    harness.world.land.sel.as_mut().expect("sel").env = crate::world::land::EnvState::Failed("no".into());
    harness.frame(vec![]);
    assert_eq!(harness.land.stage.day, Some(((24.0, 0.0), (6.0, 0.0))));
    assert!(harness.land.undo.is_none(), "nothing else was saved");
    // after a crossing the same parcel id is another region's
    harness.world.main_region = Some(11);
    harness.land.save_now = true;
    harness.frame(vec![]);
    assert!(harness.land.stage.day.is_some(), "kept, with the reason");
    assert!(harness.land.save_refused);
}

/// A new environment source (the region's, or a setting applied) drops
/// the day change staged for the old one.
#[test]
fn a_new_environment_source_drops_the_staged_day() {
    let mut harness = Harness::new(false);
    harness.land.page = Page::Manage;
    harness.frame(vec![]);
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.set_day((24.0, 0.0), (6.0, 0.0));
    harness.frame(vec![]);
    harness
        .world
        .land
        .environment(Some(10), |handle, local_id| LandCommand::EnvironmentReset { handle, local_id });
    harness.frame(vec![]);
    assert!(harness.land.stage.day.is_none());
}

/// FIRE-29157's check (a stream the region answers with another URL
/// leaves the saved streams) watches a music URL only once Save sent it.
#[test]
fn a_staged_stream_is_watched_only_once_saved() {
    let mut harness = Harness::new(false);
    harness.land.page = Page::Manage;
    harness.frame(vec![]);
    let real = harness.world.land.sel.as_ref().and_then(|s| s.parcel.clone()).expect("parcel");
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.update(&real, |u| u.music_url = "http://radio.example/a".into());
    harness.land.discard_now = true;
    harness.frame(vec![]);
    assert!(harness.land.last_music_url.is_none());
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.update(&real, |u| u.music_url = "http://radio.example/a".into());
    harness.land.save_now = true;
    harness.frame(vec![]);
    assert_eq!(harness.land.last_music_url, Some(((10, 7), "http://radio.example/a".into())));
}

/// The viewer's own close (RLVa) keeps a name being typed on Manage: it is
/// staged with the other changes, not sent nor lost.
#[test]
fn a_forced_close_stages_the_name_typed() {
    let mut harness = Harness::new(false);
    harness.land.page = Page::Manage;
    harness.frame(vec![]);
    harness.land.name.text = RENAMED.into();
    harness.land.force_close(&mut harness.world, false);
    harness.close();
    assert_eq!(harness.updates(), 0);
    assert!(harness.land.stage.has(crate::world::land_stage::field::NAME, 0));
}

/// An undo the region check refuses stays, with the reason.
#[test]
fn a_refused_undo_stays() {
    let mut harness = Harness::new(false);
    harness.land.page = Page::Manage;
    harness.frame(vec![]);
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.set_day((24.0, 0.0), (6.0, 0.0));
    harness.land.save_now = true;
    harness.frame(vec![]);
    // the region takes the day change
    harness.world.land.sel.as_mut().expect("sel").env = crate::world::land::EnvState::Ready(crate::world::land::EnvSummary::default());
    harness.frame(vec![]);
    harness.world.main_region = Some(11);
    harness.land.undo_now = true;
    harness.frame(vec![]);
    assert!(harness.land.undo.is_some());
    assert!(harness.land.save_refused);
    // the Undo button stays beside the reason
    let undo = aurora_i18n::tr!("ui-land-m-undo");
    let out = harness.frame(vec![]);
    assert!(Harness::button_rect(&out, undo).is_some());
    // back in the parcel's region, it goes
    harness.world.main_region = Some(10);
    harness.world.land.take_commands();
    harness.land.undo_now = true;
    harness.frame(vec![]);
    assert!(harness.land.undo.is_none());
    assert!(!harness.land.save_refused);
    assert!(
        harness
            .world
            .land
            .take_commands()
            .iter()
            .any(|c| matches!(c, aurora_net::NetCommand::Land(LandCommand::EnvironmentUpdate { .. })))
    );
}

/// A change sent at once from the header leaves the stage: "Save" does
/// not put the staged name back over it.
#[test]
fn a_name_sent_from_the_header_leaves_the_stage() {
    let mut harness = Harness::new(false);
    harness.land.page = Page::Manage;
    harness.frame(vec![]);
    let real = harness.world.land.sel.as_ref().and_then(|s| s.parcel.clone()).expect("parcel");
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.update(&real, |u| u.name = "Staged".into());
    harness.land.page = Page::Overview;
    harness.frame(vec![]);
    harness.land.name.text = RENAMED.into();
    harness.land.commit_name(&mut harness.world);
    assert_eq!(harness.updates(), 1);
    assert!(!harness.land.stage.has(crate::world::land_stage::field::NAME, 0));
}

/// After a Save with a day change, the bottom bar waits for the region's
/// answer: no "Saved" and no Undo before it.
#[test]
fn a_day_change_is_saved_only_once_the_region_answers() {
    let mut harness = Harness::new(false);
    harness.land.page = Page::Manage;
    harness.frame(vec![]);
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.set_day((24.0, 0.0), (6.0, 0.0));
    harness.land.save_now = true;
    harness.frame(vec![]);
    let undo = aurora_i18n::tr!("ui-land-m-undo");
    let out = harness.frame(vec![]);
    assert!(Harness::button_rect(&out, undo).is_none(), "no Undo before the answer");
    harness.world.land.sel.as_mut().expect("sel").env = crate::world::land::EnvState::Ready(crate::world::land::EnvSummary::default());
    harness.frame(vec![]);
    let out = harness.frame(vec![]);
    assert!(Harness::button_rect(&out, undo).is_some());
}

/// The rejected-stream watch waits for a ParcelProperties answer: an
/// unrelated reply (dwell, lists) does not end it.
#[test]
fn the_stream_watch_waits_for_the_parcel_answer() {
    let mut harness = Harness::new(false);
    harness.land.page = Page::Manage;
    harness.frame(vec![]);
    let real = harness.world.land.sel.as_ref().and_then(|s| s.parcel.clone()).expect("parcel");
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.update(&real, |u| u.music_url = "http://radio.example/a".into());
    harness.land.save_now = true;
    harness.frame(vec![]);
    harness.land.page = Page::Manage;
    harness.land.manage_sec = manage::Section::Media;
    harness.world.land.sel.as_mut().expect("sel").revision += 1;
    harness.frame(vec![]);
    assert!(harness.land.last_music_url.is_some(), "still watched");
    harness.world.land.sel.as_mut().expect("sel").properties += 1;
    harness.frame(vec![]);
    assert!(harness.land.last_music_url.is_none());
}

/// Another region has a parcel of the same number: its music is no answer.
#[test]
fn a_parcel_of_the_same_number_elsewhere_rejects_no_stream() {
    let a = "http://radio.example/a";
    let mut harness = Harness::new(false);
    harness.streams = vec![a.into()];
    harness.land.page = Page::Manage;
    harness.land.manage_sec = manage::Section::Media;
    harness.frame(vec![]);
    let sel = harness.world.land.sel.as_ref().expect("sel");
    let rev = sel.properties;
    harness.land.last_music_url = Some(((sel.handle + 1, 7), a.into()));
    harness.land.last_music_rev = rev;
    harness.world.land.sel.as_mut().expect("sel").properties += 1;
    harness.frame(vec![]);
    assert_eq!(harness.streams, vec![a.to_owned()]);
    assert!(harness.land.last_music_url.is_some(), "its own answer is still awaited");
}

/// The rejected-stream check compares the region's answer, not the stage:
/// a stream B staged after A was saved does not make A look rejected.
#[test]
fn a_stream_staged_after_save_does_not_reject_the_saved_one() {
    let a = "http://radio.example/a";
    let mut harness = Harness::new(false);
    harness.streams = vec![a.into()];
    harness.land.page = Page::Manage;
    harness.land.manage_sec = manage::Section::Media;
    harness.frame(vec![]);
    let real = harness.world.land.sel.as_ref().and_then(|s| s.parcel.clone()).expect("parcel");
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.update(&real, |u| u.music_url = a.into());
    harness.land.save_now = true;
    harness.frame(vec![]);
    harness.land.stage.follow(Some((10, 7)));
    harness.land.stage.update(&real, |u| u.music_url = "http://radio.example/b".into());
    // the region takes A
    let sel = harness.world.land.sel.as_mut().expect("sel");
    Arc::make_mut(sel.parcel.as_mut().expect("parcel")).music_url = a.into();
    sel.properties += 1;
    harness.frame(vec![]);
    assert!(harness.land.last_music_url.is_none(), "answered");
    assert_eq!(harness.streams, vec![a.to_owned()]);
}

/// A friend: id, display name and account name.
type NamedFriend = (u128, &'static str, &'static str);
const VESPER: NamedFriend = (5, "Vesper", "Quill");
const ORION: NamedFriend = (6, "Orion", "Basalt");

impl Harness {
    /// People with these friends, in a wide or a compact window.
    fn on_people(compact: bool, friends: &[NamedFriend]) -> Self {
        let mut harness = Self::new(false);
        for &(id, name, account) in friends {
            let id = Uuid::from_u128(id);
            harness.world.social.friends.push(crate::world::social::Friend {
                id,
                online: false,
                rights_given: 0,
                rights_has: 0,
            });
            let name = aurora_net::AvatarNameData {
                id,
                username: format!("{}.account", account.to_lowercase()),
                display_name: name.into(),
                legacy_first: account.into(),
                legacy_last: "Account".into(),
                ..Default::default()
            };
            harness.world.social.avatar_names.on_display_names(&[name], &[], None);
        }
        if compact {
            widgets::place_floater(&harness.ctx, window_id(false), egui::pos2(100.0, 80.0), aurora::MIN_SIZE);
        }
        harness.land.page = Page::People;
        for _ in 0..3 {
            harness.frame(vec![]);
        }
        harness.world.land.take_commands();
        harness
    }

    /// How many times that text is drawn.
    fn drawn(&mut self, label: &str) -> usize {
        fn count(shape: &egui::Shape, label: &str) -> usize {
            match shape {
                egui::Shape::Text(t) => usize::from(t.galley.text() == label),
                egui::Shape::Vec(shapes) => shapes.iter().map(|s| count(s, label)).sum(),
                _ => 0,
            }
        }
        self.frame(vec![]).shapes.iter().map(|s| count(&s.shape, label)).sum()
    }

    /// The banned and the allowed: (id, expiry).
    fn lists(&self) -> [Vec<(u128, i32)>; 2] {
        let sel = self.world.land.sel.as_ref().expect("selection");
        [&sel.bans, &sel.access].map(|l| l.iter().map(|e| (e.id.as_u128(), e.time)).collect())
    }

    /// The lists sent (`AL_*`), sorted.
    fn lists_sent(&mut self) -> Vec<u32> {
        let mut sent: Vec<u32> = self
            .world
            .land
            .take_commands()
            .iter()
            .filter_map(|c| match c {
                aurora_net::NetCommand::Land(LandCommand::AccessListUpdate { flags, .. }) => Some(*flags),
                _ => None,
            })
            .collect();
        sent.sort_unstable();
        sent
    }

    /// The resident picker chose these for a list of the parcel shown.
    fn pick(&mut self, kind: u32, ids: &[Uuid]) {
        people::picked(&mut self.land, &mut self.world, kind, Some((10, 7)), ids, 1000, self.time);
    }
}

/// A resident is chosen without a name typed, as from the Add buttons of
/// LLPanelLandAccess: "Choose" opens the resident picker, and who its
/// Friends tab gives joins the list, with the page's Undo.
#[test]
fn a_friend_is_chosen_for_the_allowed_list() {
    for compact in [false, true] {
        let mut harness = Harness::on_people(compact, &[VESPER]);
        harness.land.people_list = AL_ACCESS;
        harness.frame(vec![]);
        assert!(
            harness.drawn(aurora_i18n::tr!("common-choose")) > 0,
            "no button (compact: {compact})"
        );
        harness.click(aurora_i18n::tr!("common-choose"));
        assert!(harness.land.picker.open, "compact: {compact}");
        harness.click(aurora_i18n::tr!("common-friends"));
        harness.click("Vesper (Quill Account)");
        harness.click(aurora_i18n::tr!("ui-avatar-picker-select"));
        assert!(!harness.land.picker.open);
        assert_eq!(harness.lists(), [vec![], vec![(5, 0)]]);
        assert_eq!(harness.lists_sent(), [AL_ACCESS]);
        harness.click(aurora_i18n::tr!("ui-land-m-undo"));
        assert_eq!(harness.lists(), [vec![], vec![]], "taken back");
    }
}

/// Both lists have the button, whichever a compact window shows.
#[test]
fn both_lists_offer_the_resident_picker() {
    let choose = aurora_i18n::tr!("common-choose");
    assert_eq!(Harness::on_people(false, &[]).drawn(choose), 2);
    for list in [AL_BAN, AL_ACCESS] {
        let mut harness = Harness::on_people(true, &[]);
        harness.land.people_list = list;
        harness.frame(vec![]);
        assert_eq!(harness.drawn(choose), 1, "{list}");
    }
}

/// Several residents chosen for the bans take the duration picked on the
/// page (no question after) and one Undo; who was allowed leaves that list.
#[test]
fn residents_chosen_for_the_bans_take_the_duration_of_the_page() {
    let mut harness = Harness::on_people(false, &[]);
    harness.land.ban_pick = 1;
    harness.world.land.sel.as_mut().expect("selection").access = [6, 8]
        .map(|n| aurora_net::land::AccessEntry {
            id: Uuid::from_u128(n),
            time: 0,
            flags: 0,
        })
        .to_vec();
    harness.pick(AL_BAN, &[5, 6].map(Uuid::from_u128));
    assert_eq!(harness.lists(), [vec![(5, 4600), (6, 4600)], vec![(8, 0)]]);
    assert!(harness.land.dialog.is_none(), "the duration is on the page");
    let mut both = [AL_ACCESS, AL_BAN];
    both.sort_unstable();
    assert_eq!(harness.lists_sent(), both);
    harness.click(aurora_i18n::tr!("ui-land-m-undo"));
    assert_eq!(harness.lists(), [vec![], vec![(8, 0), (6, 0)]]);
}

/// The picker stays open while another parcel is selected: what it chooses
/// never goes to that one.
#[test]
fn a_resident_chosen_for_another_parcel_is_dropped() {
    let mut harness = Harness::on_people(false, &[]);
    people::open_picker(&mut harness.land, &harness.world, AL_ACCESS);
    let Some(PickFor::People { kind, parcel }) = harness.land.pick_for else {
        panic!("the picker is not for a list of People");
    };
    assert_eq!((kind, parcel), (AL_ACCESS, Some((10, 7))));
    harness.parcel().local_id = 8;
    let id = [Uuid::from_u128(5)];
    people::picked(&mut harness.land, &mut harness.world, kind, parcel, &id, 1000, harness.time);
    assert_eq!(harness.lists(), [vec![], vec![]]);
    assert!(harness.lists_sent().is_empty());
    assert!(harness.land.list_undo.is_none());
}

/// The parcel's owner is never on a list (LLParcel::addToAccessList): the
/// bottom bar does not say they are, alone or among others.
#[test]
fn the_owner_chosen_is_neither_added_nor_announced() {
    let mut harness = Harness::on_people(false, &[VESPER]);
    let owner = harness.world.agent_id;
    for kind in [AL_BAN, AL_ACCESS] {
        harness.pick(kind, &[owner]);
        assert!(harness.land.list_undo.is_none(), "{kind}");
        assert!(harness.lists_sent().is_empty(), "{kind}");
    }
    harness.pick(AL_BAN, &[owner, Uuid::from_u128(5)]);
    let undo = harness.land.list_undo.as_ref().expect("undo");
    assert_eq!(undo.words, aurora_i18n::tr!("ui-land-p-did-ban", name = "Vesper"));
    assert_eq!(harness.lists(), [vec![(5, 0)], vec![]]);
}

/// A friend is suggested by a part of their name or user name as soon as
/// it is typed, wherever they are; a friend named otherwise is not.
#[test]
fn a_friend_is_suggested_as_the_name_is_typed() {
    for (typed, vesper) in [("vesp", 1), ("QUI", 1), ("zz", 0)] {
        let mut harness = Harness::on_people(false, &[VESPER, ORION]);
        harness.land.allow_query = typed.into();
        harness.frame(vec![]);
        assert_eq!(harness.drawn("Vesper"), vesper, "{typed}");
        assert_eq!(harness.drawn("Orion"), 0, "{typed}");
    }
}

/// The field and the picker share one name search: a name left in the field
/// does not replace what the picker looks for, and the field searches again
/// once the picker is closed.
#[test]
fn a_name_left_in_the_field_leaves_the_picker_its_search() {
    let mut harness = Harness::on_people(false, &[]);
    let searched = |h: &Harness| h.world.land.avatar_search.as_ref().map(|(q, _)| q.clone());
    harness.land.allow_query = "vesper".into();
    harness.land.people_typed = (AL_ACCESS, harness.time);
    for _ in 0..8 {
        harness.frame(vec![]);
    }
    assert_eq!(searched(&harness).as_deref(), Some("vesper"), "the field's search");
    people::open_picker(&mut harness.land, &harness.world, AL_ACCESS);
    harness.world.land.search_avatars("orion");
    for _ in 0..8 {
        harness.frame(vec![]);
    }
    assert_eq!(searched(&harness).as_deref(), Some("orion"), "the picker's");
    assert_eq!(
        harness.drawn(aurora_i18n::tr!("ui-land-p-searching")),
        0,
        "the field is not searching"
    );
    harness.land.picker.open = false;
    harness.frame(vec![]);
    assert_eq!(searched(&harness).as_deref(), Some("vesper"), "the field's again");
}

/// A friend is found by the display name and the user name even when the
/// names shown leave one out (Preferences), as the grid's name search finds
/// both: the row shows what the setting says.
#[test]
fn a_friend_is_suggested_by_a_name_not_shown() {
    for typed in ["quill acc", "quill.a", "vesp"] {
        let mut harness = Harness::on_people(false, &[VESPER, ORION]);
        harness.world.social.avatar_names.options.show_usernames = false;
        harness.land.allow_query = typed.into();
        harness.frame(vec![]);
        assert_eq!(harness.drawn("Vesper"), 1, "{typed}");
        assert_eq!(harness.drawn("Quill Account"), 0, "{typed}");
        assert_eq!(harness.drawn("Orion"), 0, "{typed}");
    }
    let mut harness = Harness::on_people(false, &[VESPER, ORION]);
    harness.world.social.avatar_names.options.use_display_names = false;
    harness.land.allow_query = "vesp".into();
    harness.frame(vec![]);
    assert_eq!((harness.drawn("Quill Account"), harness.drawn("Vesper")), (1, 0));
}

/// LLPanelExperiencePicker::onList and onBtnProfile, in the Aurora and the
/// Legacy window: "View profile" waits for a result, opens its profile,
/// leaves the picker open and adds nothing.
#[test]
fn the_experience_picker_shows_a_result_s_profile() {
    let view = aurora_i18n::tr!("common-view-profile");
    let id = Uuid::from_u128(0x77);
    for classic in [false, true] {
        let mut harness = Harness::new(classic);
        experiences::open_picker(&mut harness.land, &mut harness.world, aurora_net::land::AL_ALLOW_EXPERIENCE);
        let found = aurora_net::land::FoundExperience {
            id,
            name: "Lantern hunt".into(),
            owner: Uuid::nil(),
            maturity: 13,
            properties: 0,
        };
        harness.world.land.experience_search = Some(("hunt".into(), Some(Some(vec![found]))));
        for _ in 0..3 {
            harness.frame(vec![]);
        }

        harness.click(view);
        assert_eq!(harness.world.experiences.profile, None, "no result selected (classic: {classic})");

        harness.click("Lantern hunt");
        harness.click(view);
        assert_eq!(harness.world.experiences.profile, Some(id), "classic: {classic}");
        assert!(harness.land.dialog.is_some(), "the picker stays open");
        let sel = harness.world.land.sel.as_ref().expect("selection");
        assert!(sel.allowed_experiences.is_empty(), "nothing is added");
        assert!(harness.lists_sent().is_empty(), "nothing is sent");

        // a rating that hides the selected result leaves the buttons
        // nothing to act on
        harness.world.experiences.profile = None;
        let rate = |harness: &mut Harness, maturity: u8, rating: u8| {
            if let Some((_, Some(Some(found)))) = harness.world.land.experience_search.as_mut() {
                found[0].maturity = maturity;
            }
            match harness.land.dialog.as_mut() {
                Some(Dialog::ExperiencePicker(f)) => f.maturity = rating,
                _ => panic!("the picker is open"),
            }
        };
        rate(&mut harness, 42, 13);
        harness.click(view);
        harness.click(aurora_i18n::tr!("ui-avatar-picker-select"));
        assert_eq!(harness.world.experiences.profile, None, "classic: {classic}");
        assert!(harness.land.dialog.is_some(), "nothing is chosen (classic: {classic})");
        rate(&mut harness, 42, 42);

        harness.click(aurora_i18n::tr!("ui-avatar-picker-select"));
        assert!(harness.land.dialog.is_none());
        let sel = harness.world.land.sel.as_ref().expect("selection");
        assert_eq!(sel.allowed_experiences, [id]);
    }
}

/// LLPanelExperiencePicker::filterContent: each result carries its rating,
/// in the Aurora and the Legacy window.
#[test]
fn the_experience_picker_shows_the_ratings() {
    for classic in [false, true] {
        let mut harness = Harness::new(classic);
        experiences::open_picker(&mut harness.land, &mut harness.world, aurora_net::land::AL_ALLOW_EXPERIENCE);
        for _ in 0..3 {
            harness.frame(vec![]);
        }
        let before = ["G", "M", "A"].map(|letter| harness.drawn(letter));
        let found = [(1, 13), (2, 21), (3, 42), (4, 42)].map(|(id, maturity)| aurora_net::land::FoundExperience {
            id: Uuid::from_u128(id),
            name: format!("Experience {id}"),
            owner: Uuid::nil(),
            maturity,
            properties: 0,
        });
        harness.world.land.experience_search = Some(("experience".into(), Some(Some(found.to_vec()))));
        harness.frame(vec![]);
        let after = ["G", "M", "A"].map(|letter| harness.drawn(letter));
        let badges: Vec<usize> = after.iter().zip(before).map(|(a, b)| a - b).collect();
        assert_eq!(badges, [1, 1, 2], "classic: {classic}");
    }
}
