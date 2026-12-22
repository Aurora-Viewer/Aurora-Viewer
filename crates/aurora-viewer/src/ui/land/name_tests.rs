//! Parcel-name commits through the actual Aurora and classic windows, and
//! what drawing a pane must never send.

use super::*;
use crate::world::land::powers;
use aurora_net::land::{LandCommand, OS_LEASE_PENDING};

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
        self.open = false;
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
        .environment(Some(10), |local_id| LandCommand::EnvironmentReset { local_id });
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
    assert_eq!(harness.land.last_music_url, Some((7, "http://radio.example/a".into())));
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
