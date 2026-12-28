// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llfloaterland.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewerregion.cpp
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! What the estate's managers, the region's owner and the group's officers
//! may do in both About Land windows, as LLPanelLandGeneral::refresh has it
//! (#7025), through the actual controls.

use super::name_tests::Harness;
use super::*;
use crate::world::land::powers;
use aurora_net::parcel_flags as pf;
use aurora_net::region_flags as rf;

const ME: Uuid = Uuid::from_u128(1);
const ESTATE: Uuid = Uuid::from_u128(7);
const TENANT: Uuid = Uuid::from_u128(8);
const GROUP: Uuid = Uuid::from_u128(9);

/// The window on the sale of `owner`'s land, in a region of `region_owner`.
fn sale(classic: bool, owner: Uuid, region_owner: Uuid, manager: bool, flags: u32) -> Harness {
    let mut h = Harness::new(classic);
    let info = aurora_net::RegionInfo {
        handle: 10,
        name: "Region".into(),
        region_id: Uuid::nil(),
        water_height: 20.0,
        sim_access: 13,
        region_flags: flags,
        terrain_base: [Uuid::nil(); 4],
        terrain_detail: [Uuid::nil(); 4],
        terrain_start_height: [0.0; 4],
        terrain_height_range: [0.0; 4],
        size_x: 256,
        size_y: 256,
        is_main: true,
        owner: region_owner,
        is_estate_manager: manager,
        product_name: "Estate / Full Region".into(),
        billable_factor: 1.0,
    };
    h.world.apply(aurora_net::NetEvent::RegionHandshake(Arc::new(info)));
    assert!(h.world.regions.get(&10).is_some_and(|r| r.info.is_some()));
    let p = h.parcel();
    p.owner_id = owner;
    p.is_group_owned = owner == GROUP;
    if classic {
        h.land.tab = Tab::General;
    } else {
        h.land.page = Page::Manage;
        h.land.manage_sec = manage::Section::Ownership;
    }
    for _ in 0..3 {
        h.frame(vec![]);
    }
    h
}

fn member(h: &mut Harness, powers: u64) {
    h.world.groups.groups = vec![GroupMembership {
        id: GROUP,
        name: "Land group".into(),
        insignia: Uuid::nil(),
        powers,
        accept_notices: true,
        list_in_profile: true,
        contribution: 0,
    }];
}

/// The sale form opens, from "Sell land" (classic) or, the land being for
/// sale, "Edit" (Aurora).
fn sells(h: &mut Harness, classic: bool) -> bool {
    if classic {
        // drawn only for who may sell
        let output = h.frame(vec![]);
        if !Harness::draws(&output, aurora_i18n::tr!("common-sell-land")) {
            return false;
        }
        h.click(aurora_i18n::tr!("common-sell-land"));
    } else {
        h.parcel().flags |= pf::FOR_SALE;
        h.parcel().sale_price = 100;
        h.click(aurora_i18n::tr!("ui-land-m-edit-sale"));
    }
    matches!(h.land.dialog, Some(Dialog::Sell(_)))
}

/// "Abandon land" asks its question.
fn abandons(h: &mut Harness) -> bool {
    // the classic tab's last buttons are under the fold
    for _ in 0..12 {
        h.frame(vec![
            egui::Event::PointerMoved(egui::pos2(700.0, 400.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -400.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    h.click(aurora_i18n::tr!("common-abandon-land"));
    matches!(
        h.land.dialog,
        Some(Dialog::Confirm(dialogs::Confirm::Release))
            | Some(Dialog::Typed {
                action: dialogs::Confirm::Release,
                ..
            })
    )
}

#[test]
fn an_estate_manager_sells_the_estates_land_in_both_layouts() {
    for classic in [true, false] {
        assert!(sells(&mut sale(classic, ESTATE, ESTATE, true, 0), classic), "classic {classic}");
        // the estate's managers even where owners may not resell
        assert!(sells(&mut sale(classic, ESTATE, ESTATE, true, rf::BLOCK_LAND_RESELL), classic));
        assert!(!sells(&mut sale(classic, TENANT, ESTATE, true, 0), classic), "a tenant's land");
        assert!(!sells(&mut sale(classic, ESTATE, ESTATE, false, 0), classic), "no estate right");
        let mut auction = sale(classic, ESTATE, ESTATE, true, 0);
        auction.parcel().auction_id = 3;
        assert!(!sells(&mut auction, classic), "in an auction");
    }
}

/// What an estate manager changes in the Aurora window can be saved.
#[test]
fn an_estate_manager_saves_a_cancelled_sale() {
    let mut h = sale(false, ESTATE, ESTATE, true, 0);
    h.parcel().flags |= pf::FOR_SALE;
    h.parcel().sale_price = 100;
    let real = h.parcel().clone();
    h.land.stage.update(&real, |u| {
        u.flags &= !pf::FOR_SALE;
        u.sale_price = 0;
    });
    h.click(aurora_i18n::tr!("common-save"));
    assert!(h.land.review, "the review opens");
}

/// Rights lost while changes waited: Save stays out of reach.
#[test]
fn an_estate_manager_does_not_save_the_owners_settings() {
    let mut h = sale(false, ESTATE, ESTATE, true, 0);
    let real = h.parcel().clone();
    h.land.stage.update(&real, |u| u.desc = "Changed".into());
    h.click(aurora_i18n::tr!("common-save"));
    assert!(!h.land.review && !h.land.stage.is_empty());
}

/// The land put up for sale at 100 by the save, with its Undo.
fn just_sold() -> Harness {
    let mut h = sale(false, GROUP, GROUP, true, 0);
    // a power of their own, so that the page stays open without the sale
    h.parcel().group_id = GROUP;
    member(&mut h, powers::LAND_OPTIONS);
    let real = h.parcel().clone();
    h.land.stage.update(&real, |u| {
        u.flags |= pf::FOR_SALE;
        u.sale_price = 100;
    });
    h.land.save_now = true;
    h.frame(vec![]);
    assert!(h.land.undo.is_some() && h.parcel().sale_price == 100);
    h
}

/// Undo takes the sale back, but neither over another manager's terms nor
/// once the right to sell is lost.
#[test]
fn an_undo_needs_its_right_and_its_own_sale() {
    let undo = aurora_i18n::tr!("ui-land-m-undo");
    let for_sale = |h: &mut Harness| h.parcel().flags & pf::FOR_SALE != 0;
    let mut h = just_sold();
    h.click(undo);
    assert!(!for_sale(&mut h));
    let offered = |h: &mut Harness| {
        let output = h.frame(vec![]);
        Harness::draws(&output, undo)
    };
    assert!(!offered(&mut h), "sent once");
    // another manager's sale since then is theirs
    h.parcel().flags |= pf::FOR_SALE;
    h.parcel().sale_price = 250;
    assert!(!offered(&mut h));
    // the region did not take it: its next answer still has the sale, and
    // Undo is there again
    h.parcel().flags |= pf::FOR_SALE;
    h.parcel().sale_price = 100;
    h.click(undo);
    assert!(!for_sale(&mut h), "sent again");

    let mut h = just_sold();
    h.parcel().sale_price = 250;
    h.click(undo);
    assert!(for_sale(&mut h) && h.parcel().sale_price == 250);
    assert!(h.land.undo.is_some(), "the click did nothing");

    let mut h = just_sold();
    no_longer_manager(&mut h);
    h.click(undo);
    assert!(for_sale(&mut h) && h.land.undo.is_some());
}

/// A save of the description and the sale, the price changed by another
/// manager since: Undo takes back the description alone, and is offered again
/// for it when the region did not take it.
#[test]
fn an_undo_not_taken_is_offered_again_without_another_managers_sale() {
    let undo = aurora_i18n::tr!("ui-land-m-undo");
    let mut h = sale(false, ME, ME, false, 0);
    h.parcel().desc = "Before".into();
    let real = h.parcel().clone();
    h.land.stage.update(&real, |u| {
        u.desc = "After".into();
        u.flags |= pf::FOR_SALE;
        u.sale_price = 100;
    });
    h.land.save_now = true;
    h.frame(vec![]);
    assert!(h.parcel().desc == "After" && h.parcel().sale_price == 100);
    h.parcel().sale_price = 250;
    h.click(undo);
    assert!(h.parcel().desc == "Before" && h.parcel().sale_price == 250);
    // the region's next answer still has the description saved
    h.parcel().desc = "After".into();
    h.click(undo);
    assert!(h.parcel().desc == "Before" && h.parcel().sale_price == 250, "sent again");
}

/// About Land closed with its resident picker open, and another parcel
/// selected: "Choose" opens the picker at the first click.
#[test]
fn a_picker_closed_with_the_window_opens_again_for_another_parcel() {
    for classic in [true, false] {
        let mut h = sale(classic, ME, ESTATE, false, 0);
        let choose = |h: &mut Harness| {
            h.land.pick_for = Some(PickFor::Access);
            h.land.picker.open("land_avatar_picker", false);
            h.frame(vec![]);
            h.land.picker.open
        };
        assert!(choose(&mut h));
        let parcel = h.world.land.sel.as_ref().and_then(|s| s.parcel.clone());
        h.set_open(false);
        assert!(!h.land.picker.open, "classic {classic}");
        h.world.land.select_at(10, glam::vec3(128.0, 128.0, 0.0), (256.0, 256.0));
        h.world.land.sel.as_mut().unwrap().parcel = parcel;
        h.parcel().local_id += 1;
        h.set_open(true);
        assert!(choose(&mut h), "classic {classic}");
    }
}

fn no_longer_manager(h: &mut Harness) {
    let info = h.world.regions.get_mut(&10).and_then(|r| r.info.as_mut()).expect("region");
    Arc::make_mut(info).is_estate_manager = false;
}

/// A sale staged as an estate manager is not saved once they are not one,
/// even by who keeps another power on the land.
#[test]
fn a_staged_sale_needs_its_right_when_saved() {
    for (manager, opens) in [(true, true), (false, false)] {
        for review in [false, true] {
            // the estate's owner held through a group, to keep a power
            let mut h = sale(false, GROUP, GROUP, true, 0);
            h.parcel().group_id = GROUP;
            member(&mut h, powers::LAND_OPTIONS);
            let real = h.parcel().clone();
            h.land.stage.update(&real, |u| {
                u.flags |= pf::FOR_SALE;
                u.sale_price = 100;
            });
            h.land.review = review;
            h.frame(vec![]);
            h.world.land.take_commands();
            if !manager {
                no_longer_manager(&mut h);
            }
            h.click(aurora_i18n::tr!("common-save"));
            if review {
                assert_eq!(h.land.stage.is_empty(), opens, "sent only with the right");
            } else {
                assert_eq!(h.land.review, opens);
            }
        }
    }
}

/// A question asked with a right that is gone closes unanswered.
#[test]
fn a_lost_right_closes_its_question() {
    for classic in [true, false] {
        let mut h = sale(classic, ESTATE, ESTATE, true, 0);
        assert!(sells(&mut h, classic));
        no_longer_manager(&mut h);
        h.frame(vec![]);
        assert!(h.land.dialog.is_none(), "classic {classic}");
        let mut h = sale(classic, TENANT, ESTATE, true, 0);
        assert!(abandons(&mut h));
        no_longer_manager(&mut h);
        h.frame(vec![]);
        assert!(h.land.dialog.is_none(), "classic {classic}");
    }
}

/// A question is about the parcel it was opened on: another one coming in
/// closes it, and so does a new owner or group of the land to give away.
#[test]
fn a_question_does_not_pass_to_another_parcel() {
    let changes: [(&str, fn(&mut ParcelInfo), bool); 4] = [
        ("the same parcel, renamed", |p| p.name = "Other".into(), true),
        ("another parcel", |p| p.local_id += 1, false),
        ("another owner", |p| p.owner_id = ME, false),
        ("another group", |p| p.group_id = GROUP, false),
    ];
    for classic in [true, false] {
        for (what, change, stays) in changes {
            let mut h = sale(classic, TENANT, ESTATE, true, 0);
            assert!(abandons(&mut h));
            change(h.parcel());
            h.world.land.take_commands();
            h.frame(vec![]);
            assert_eq!(h.land.dialog.is_some(), stays, "{what}, classic {classic}");
        }
        let mut h = sale(classic, ESTATE, ESTATE, true, 0);
        assert!(sells(&mut h, classic));
        h.parcel().local_id += 1;
        h.frame(vec![]);
        assert!(h.land.dialog.is_none(), "the sale form, classic {classic}");
    }
}

/// The resident picker, and the ban's duration after it, are for the parcel
/// they were opened on.
#[test]
fn a_resident_is_not_chosen_for_another_parcel() {
    for classic in [true, false] {
        for pick in [PickFor::Access, PickFor::Ban] {
            let mut h = sale(classic, ME, ESTATE, false, 0);
            h.land.pick_for = Some(pick);
            h.land.picker.open("land_avatar_picker", pick == PickFor::Ban);
            h.frame(vec![]);
            assert!(h.land.picker.open);
            // another one selected, its properties still on their way
            h.world.land.sel.as_mut().unwrap().parcel = None;
            h.frame(vec![]);
            assert!(!h.land.picker.open && h.land.pick_for.is_none(), "classic {classic}");
        }
        let mut h = sale(classic, ME, ESTATE, false, 0);
        h.land.dialog = Some(Dialog::BanDuration {
            ids: vec![TENANT],
            temporary: false,
            hours: 1,
            replace: false,
        });
        h.frame(vec![]);
        assert!(h.land.dialog.is_some());
        h.parcel().local_id += 1;
        h.frame(vec![]);
        assert!(h.land.dialog.is_none(), "classic {classic}");
    }
}

/// A purchase waiting for approval: Manage changes neither the deed's
/// settings nor the rest.
#[test]
fn a_pending_purchase_saves_no_deed_setting() {
    for (status, opens) in [(aurora_net::land::OS_LEASED, true), (aurora_net::land::OS_LEASE_PENDING, false)] {
        let mut h = sale(false, ME, ESTATE, false, 0);
        h.parcel().status = status;
        h.parcel().group_id = GROUP;
        member(&mut h, 0);
        let real = h.parcel().clone();
        h.land.stage.update(&real, |u| u.flags |= pf::ALLOW_DEED_TO_GROUP);
        h.click(aurora_i18n::tr!("common-save"));
        assert_eq!(h.land.review, opens);
    }
}

/// LLViewerRegion::canManageEstate counts the region's owner: their land
/// sells where owners may not resell.
#[test]
fn a_region_owner_sells_where_resale_is_blocked() {
    for classic in [true, false] {
        assert!(sells(&mut sale(classic, ME, ME, false, rf::BLOCK_LAND_RESELL), classic));
        assert!(!sells(&mut sale(classic, ME, ESTATE, false, rf::BLOCK_LAND_RESELL), classic));
    }
}

#[test]
fn an_estate_manager_abandons_a_tenants_land_in_both_layouts() {
    for classic in [true, false] {
        assert!(abandons(&mut sale(classic, TENANT, ESTATE, true, 0)), "classic {classic}");
        assert!(!abandons(&mut sale(classic, ESTATE, ESTATE, true, 0)), "the estate's own");
        assert!(!abandons(&mut sale(classic, TENANT, ESTATE, false, 0)), "no estate right");
    }
}

/// A region's owner reclaims (mBtnReleaseLand is hidden for them).
#[test]
fn a_region_owner_reclaims_instead_of_abandoning() {
    for classic in [true, false] {
        let mut h = sale(classic, TENANT, ME, false, 0);
        let output = h.frame(vec![]);
        assert!(Harness::draws(&output, aurora_i18n::tr!("ui-land-general-reclaim-land")));
        assert!(
            !Harness::draws(&output, aurora_i18n::tr!("common-abandon-land")),
            "classic {classic}"
        );
    }
}

/// mBtnDeedToGroup: an officer of the land's group deeds the land its
/// owner allowed to deed.
#[test]
fn an_officer_deeds_the_land_its_owner_allowed() {
    for classic in [true, false] {
        for power in [powers::LAND_DEED, 0] {
            let mut h = sale(classic, TENANT, ESTATE, false, 0);
            member(&mut h, power);
            h.parcel().group_id = GROUP;
            h.parcel().flags |= pf::ALLOW_DEED_TO_GROUP;
            h.click(aurora_i18n::tr!("common-deed"));
            assert_eq!(h.land.dialog.is_some(), power != 0, "classic {classic}");
        }
    }
}

/// "View as" changes nothing, whatever the agent's rights.
#[test]
fn a_preview_sells_and_abandons_nothing() {
    for view_as in [aurora::Preview::Officer, aurora::Preview::Visitor] {
        let mut h = sale(false, GROUP, ESTATE, true, 0);
        h.parcel().group_id = GROUP;
        member(&mut h, u64::MAX);
        h.land.view_as = Some(view_as);
        assert!(!abandons(&mut h));
        assert!(!sells(&mut h, false));
    }
}

/// "Worth a look" offers no fix to an officer without its power.
#[test]
fn a_worth_a_look_fix_needs_its_power() {
    for (power, offered) in [(powers::LAND_OPTIONS, false), (powers::LAND_EDIT, true)] {
        let mut h = sale(false, GROUP, ESTATE, false, 0);
        h.parcel().group_id = GROUP;
        h.parcel().flags |= pf::ALLOW_TERRAFORM;
        member(&mut h, power);
        h.land.manage_sec = manage::Section::Options;
        for _ in 0..3 {
            h.frame(vec![]);
        }
        let output = h.frame(vec![]);
        // (by the card's heading: in French, its text is also the option's)
        let heading = aurora_i18n::tr!("ui-land-m-worth-a-look").to_uppercase();
        assert_eq!(Harness::draws(&output, &heading), offered);
    }
}

/// A purchase waiting for approval keeps its environment
/// (canAgentUpdateParcelEnvironment asks isParcelModifiableByAgent).
#[test]
fn a_pending_purchase_keeps_its_environment() {
    for (status, opens) in [(aurora_net::land::OS_LEASED, true), (aurora_net::land::OS_LEASE_PENDING, false)] {
        let mut h = sale(true, ME, ESTATE, false, 0);
        h.parcel().status = status;
        h.parcel().region_allow_env_override = true;
        h.parcel().area = 4096;
        h.world.land.sel.as_mut().unwrap().env = crate::world::land::EnvState::Ready(Default::default());
        h.land.tab = Tab::Environment;
        for _ in 0..3 {
            h.frame(vec![]);
        }
        h.click(aurora_i18n::tr!("ui-land-environment-use-inventory"));
        assert_eq!(matches!(h.land.dialog, Some(Dialog::EnvironmentPicker(_))), opens);
    }
}

/// The header names the holder of the group's Owners role its owner: some
/// grids give that role a list of powers, not every bit.
#[test]
fn the_groups_owners_role_is_an_owner() {
    let owners = powers::LAND_OPTIONS | powers::LAND_SET_SALE_INFO | powers::LAND_DEED;
    for (held, owner) in [(owners, true), (powers::LAND_OPTIONS, false)] {
        let mut h = sale(false, GROUP, ESTATE, false, 0);
        h.parcel().group_id = GROUP;
        member(&mut h, held);
        let g = h.world.group_data.groups.entry(GROUP).or_default();
        g.roles_complete = true;
        let mut role = |id: u128, name: &str, powers: u64| {
            let id = Uuid::from_u128(id);
            g.roles.insert(
                id,
                aurora_net::groups::GroupRole {
                    id,
                    name: name.into(),
                    title: String::new(),
                    description: String::new(),
                    powers,
                    members: 1,
                },
            );
        };
        role(20, "Owners", owners);
        role(21, "Officers", powers::LAND_OPTIONS);
        let output = h.frame(vec![]);
        assert_eq!(Harness::draws(&output, aurora_i18n::tr!("common-owner")), owner);
        // the officers' view stays, locked, while the roles are read again
        if owner {
            h.land.view_as = Some(aurora::Preview::Officer);
            h.frame(vec![]);
            h.world.group_data.groups.get_mut(&GROUP).unwrap().roles_complete = false;
            h.frame(vec![]);
            assert_eq!(h.land.view_as, Some(aurora::Preview::Officer));
        }
    }
}

/// Ownership tells a region's owner of the land they may take back, though
/// they have no power on it.
#[test]
fn a_region_owner_is_told_of_the_land_to_reclaim() {
    let hint = aurora_i18n::tr!("ui-land-manage-lock-but-ownership", section = manage::Section::Ownership.label());
    for (region_owner, told) in [(ME, true), (ESTATE, false)] {
        let mut h = sale(false, TENANT, region_owner, false, rf::BLOCK_LAND_RESELL);
        h.land.manage_sec = manage::Section::Options;
        for _ in 0..3 {
            h.frame(vec![]);
        }
        let output = h.frame(vec![]);
        assert_eq!(Harness::draws(&output, &hint), told);
    }
}

/// Changes made before the right was lost can be discarded, not saved.
#[test]
fn changes_left_without_the_right_can_be_discarded() {
    let mut h = sale(false, ESTATE, ESTATE, true, 0);
    let real = h.parcel().clone();
    h.land.stage.update(&real, |u| u.sale_price += 50);
    h.frame(vec![]);
    assert!(!h.land.stage.is_empty());
    let mut info = (**h.world.regions.get(&10).unwrap().info.as_ref().unwrap()).clone();
    info.is_estate_manager = false;
    h.world.apply(aurora_net::NetEvent::RegionHandshake(Arc::new(info)));
    for _ in 0..3 {
        h.frame(vec![]);
    }
    h.click(aurora_i18n::tr!("common-save"));
    assert!(!h.land.review && !h.land.stage.is_empty());
    h.click(aurora_i18n::tr!("ui-land-m-discard"));
    h.frame(vec![]);
    assert!(h.land.stage.is_empty());
}
