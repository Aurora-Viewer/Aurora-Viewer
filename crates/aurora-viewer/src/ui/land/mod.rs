// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterbanduration.cpp, newview/llfloaterbanduration.h,
//   newview/llfloaterexperiencepicker.cpp,
//   newview/llfloaterexperiencepicker.h, newview/llfloaterland.cpp,
//   newview/llfloaterland.h, newview/llfloaterscriptlimits.cpp,
//   newview/llfloaterscriptlimits.h, newview/llfloatersellland.cpp,
//   newview/llfloatersellland.h, newview/llfloaterurlentry.cpp,
//   newview/llfloaterurlentry.h, llui/lllineeditor.cpp, llui/lllineeditor.h,
//   llui/llnotificationsutil.cpp, llui/llnotificationsutil.h,
//   newview/llpanelenvironment.cpp, newview/llpanellandaudio.cpp,
//   newview/llpanellandmedia.cpp, llui/llresmgr.cpp, llui/llresmgr.h,
//   [Firestorm] newview/llpanelexperiencepicker.cpp,
//   newview/llpanelexperiencepicker.h,
//   newview/llslurl.cpp, newview/llslurl.h, newview/llviewerparcelmgr.cpp,
//   newview/llviewerparcelmgr.h, newview/llviewerregion.cpp,
//   newview/llviewerregion.h
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Testicular Slingshot (FS:Testy, rejected stream URL
//     cleanup) and Ansariel Hiller (FS:Ansariel, experiences tab on OpenSim)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "About Land", laid out like Firestorm's LLFloaterLand
//! (newview/llfloaterland.cpp, llpanellandaudio.cpp, llpanellandmedia.cpp,
//! llpanelenvironment.cpp, floater_about_land.xml, originally LGPL 2.1):
//! nine tabs on the selected parcel (LLViewerParcelMgr's selection, see
//! world/land.rs), each control enabled by the same rights as Firestorm
//! (isParcelModifiableByAgent with the matching group power). Changes are
//! sent at once like the panels' onCommitAny (sendParcelPropertiesUpdate,
//! access list updates...). By default the same panes are laid out by
//! Aurora (`aurora.rs`): an overview first, then the settings and the lists;
//! the nine tabs stay in Preferences › Aurora.

mod access;
mod aurora;
mod covenant;
mod dialogs;
mod environment;
mod experiences;
pub(crate) mod files;
/// The FS:PP import of a CSV list, also the estate lists'.
pub(crate) use access::{csv_field, import_csv};
mod general;
mod manage;
mod media;
#[cfg(test)]
mod name_tests;
mod objects;
mod options;
mod overview;
mod people;
#[cfg(test)]
mod rights_tests;
mod scripts;
mod sections;
mod settings;
mod sound;

use aurora::Page;
pub(crate) use aurora::band_image;
pub(crate) use dialogs::{pick_row, pick_row_note, settings_flags};
pub(crate) use environment::day_hours;
pub(crate) use overview::day;

use super::avatar_picker::AvatarPicker;
use super::texture_picker::TexturePicker;
use super::widgets::{self, Floater};
use crate::theme::Palette;
use crate::world::World;
use crate::world::land::{AgentRights, PrimRoom, PrimUsage, modifiable_by_agent, owned_by_agent};
use crate::world::land_stage::field;
use aurora_net::{GroupMembership, ParcelInfo, RegionHandle};
use egui::{RichText, Vec2};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    General,
    Covenant,
    Objects,
    Options,
    Media,
    Sound,
    Access,
    Experiences,
    Environment,
}

impl Tab {
    const ALL: [Tab; 9] = [
        Tab::General,
        Tab::Covenant,
        Tab::Objects,
        Tab::Options,
        Tab::Media,
        Tab::Sound,
        Tab::Access,
        Tab::Experiences,
        Tab::Environment,
    ];

    fn icon(self) -> &'static str {
        match self {
            Tab::General => "home-filled",
            Tab::Covenant => "file-description-filled",
            Tab::Objects => "box",
            Tab::Options => "settings-filled",
            Tab::Media => "device-tv-filled",
            Tab::Sound => "device-speaker-filled",
            Tab::Access => "key-filled",
            Tab::Experiences => "flask-filled",
            Tab::Environment => "leaf-filled",
        }
    }

    /// Name of the tab for AURORA_DEMO_LAND, whatever the interface language.
    fn key(self) -> &'static str {
        match self {
            Tab::General => "general",
            Tab::Covenant => "covenant",
            Tab::Objects => "objects",
            Tab::Options => "options",
            Tab::Media => "media",
            Tab::Sound => "sound",
            Tab::Access => "access",
            Tab::Experiences => "experiences",
            Tab::Environment => "environment",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tab::General => aurora_i18n::tr!("common-general"),
            Tab::Covenant => aurora_i18n::tr!("ui-land-mod-rules"),
            Tab::Objects => aurora_i18n::tr!("common-objects"),
            Tab::Options => aurora_i18n::tr!("ui-land-mod-options"),
            Tab::Media => aurora_i18n::tr!("ui-land-mod-media"),
            Tab::Sound => aurora_i18n::tr!("common-sound"),
            Tab::Access => aurora_i18n::tr!("ui-land-mod-access"),
            Tab::Experiences => aurora_i18n::tr!("ui-land-mod-experiences"),
            Tab::Environment => aurora_i18n::tr!("common-environment"),
        }
    }
}

/// Width of the left column of labels (left="10" width="100" in the XML).
const KEY_W: f32 = 140.0;

/// A text field being edited against the server's value: it follows the
/// parcel until it has the focus, and commits when it loses it (or on
/// Enter), like LLLineEditor's commit on focus lost.
#[derive(Default)]
struct Draft {
    text: String,
    base: String,
    editing: Option<egui::Id>,
}

impl Draft {
    fn sync(&mut self, server: &str) {
        if self.editing.is_none() && self.base != server {
            self.base = server.to_owned();
            self.text = server.to_owned();
        }
    }

    fn reset(&mut self, server: &str) {
        self.text = server.to_owned();
        self.base = server.to_owned();
        self.editing = None;
    }

    /// Track the widget's focus; Some(text) when a change is committed.
    fn after(&mut self, r: &egui::Response) -> Option<String> {
        // The name appears in both the header and Manage. An unfocused copy
        // must not end the other editor's draft or let a refresh erase it.
        if r.has_focus() {
            self.editing = Some(r.id);
        } else if self.editing.is_some_and(|id| !r.ctx.memory(|m| m.has_focus(id))) {
            self.editing = None;
        }
        if r.lost_focus() {
            return self.take_pending();
        }
        None
    }

    /// Commits an edit when its widget is about to disappear, even if egui
    /// cannot report lost focus from a widget that is no longer rendered.
    fn take_pending(&mut self) -> Option<String> {
        self.editing = None;
        if self.text == self.base {
            return None;
        }
        self.base.clone_from(&self.text);
        Some(self.text.clone())
    }
}

/// Legacy Viewer LLPanelLandGeneral: printable ASCII without pipes, at most
/// 63 bytes (floater_about_land.xml). ASCII makes the character limit a byte limit.
fn parcel_name_field(ui: &mut egui::Ui, editable: bool, draft: &mut Draft, width: f32) -> egui::Response {
    widgets::restricted_text_field(ui, editable, &mut draft.text, widgets::TextPolicy::PrintableNoPipe, |b, _| {
        egui::TextEdit::singleline(b).desired_width(width).char_limit(63)
    })
}

/// What the tabs read about the selection, its region and the agent.
#[derive(Clone)]
struct View {
    parcel: Option<Arc<ParcelInfo>>,
    handle: RegionHandle,
    region: Option<RegionView>,
    agent: Uuid,
    /// We hold a god level: every parcel is ours to edit.
    god: bool,
    groups: Vec<GroupMembership>,
    /// The selection is in the agent's region.
    same_region: bool,
    /// Unix time (s).
    now: i64,
}

#[derive(Clone)]
struct RegionView {
    name: String,
    owner: Uuid,
    estate_manager: bool,
    product: String,
    sim_access: u8,
    flags: u32,
    max_tasks: u32,
    has_land_resources: bool,
}

impl View {
    fn rights(&self) -> AgentRights<'_> {
        AgentRights {
            id: self.agent,
            groups: &self.groups,
            god: self.god,
        }
    }

    /// isParcelModifiableByAgent(parcel, power).
    fn can(&self, power: u64) -> bool {
        self.parcel.as_ref().is_some_and(|p| modifiable_by_agent(p, &self.rights(), power))
    }

    /// isParcelOwnedByAgent(parcel, power).
    fn owns(&self, power: u64) -> bool {
        self.parcel.as_ref().is_some_and(|p| owned_by_agent(p, &self.rights(), power))
    }

    fn region_owner(&self) -> bool {
        self.region.as_ref().is_some_and(|r| r.owner == self.agent)
    }

    /// Whether the region's owner has someone's parcel to take back
    /// (LLPanelLandGeneral::refresh, mBtnReclaimLand).
    fn can_reclaim(&self) -> bool {
        let theirs = |p: &ParcelInfo| !p.owner_id.is_nil() && p.owner_id != self.agent;
        self.region_owner() && self.parcel.as_deref().is_some_and(theirs)
    }

    /// Who may set the parcel for sale, change its sale or cancel it
    /// (LLPanelLandGeneral::refresh, can_be_sold): who may modify it with
    /// GP_LAND_SET_SALE_INFO where the region allows the resale, and the
    /// estate's managers for the land of the estate's owner. Not during an
    /// auction.
    fn can_sell(&self) -> bool {
        let (Some(p), Some(r)) = (self.parcel.as_ref(), self.region.as_ref()) else {
            return false;
        };
        let owner = r.flags & aurora_net::region_flags::BLOCK_LAND_RESELL == 0 && self.can(crate::world::land::powers::LAND_SET_SALE_INFO);
        p.auction_id == 0 && (owner || (r.estate_manager && p.owner_id == r.owner))
    }

    /// Who may abandon the parcel (LLPanelLandGeneral::refresh,
    /// can_release): its owner, the owning group's power, and the estate's
    /// managers for land the estate's owner does not hold. The region's
    /// owner has "Reclaim land" in its place.
    fn can_release(&self) -> bool {
        let estate = self
            .parcel
            .as_ref()
            .zip(self.region.as_ref())
            .is_some_and(|(p, r)| r.estate_manager && p.owner_id != r.owner);
        !self.region_owner() && (self.owns(crate::world::land::powers::LAND_RELEASE) || estate)
    }

    /// The agent's own purchase waits for approval: nothing of the parcel is
    /// changed before that, whatever the right (Manage, `lock_banner`).
    fn purchase_pending(&self) -> bool {
        self.parcel
            .as_ref()
            .is_some_and(|p| p.owner_id == self.agent && p.status != aurora_net::land::OS_LEASED)
    }

    /// The parcel a question is about, as it is now.
    fn asked(&self) -> Option<Asked> {
        self.parcel.as_ref().map(|p| Asked {
            handle: self.handle,
            local_id: p.local_id,
            owner: p.owner_id,
            group: p.group_id,
        })
    }

    /// Who may allow the deed (LLPanelLandGeneral::refresh, enable_deed):
    /// the owner, in the parcel's group.
    fn can_allow_deed(&self) -> bool {
        self.parcel
            .as_ref()
            .is_some_and(|p| p.owner_id == self.agent && !p.group_id.is_nil() && self.rights().in_group(&p.group_id))
    }

    /// Who may deed `p` (mBtnDeedToGroup): an officer of its group with
    /// GP_LAND_DEED once the owner allowed it, the owner or not.
    fn can_deed(&self, p: &ParcelInfo) -> bool {
        p.flags & aurora_net::parcel_flags::ALLOW_DEED_TO_GROUP != 0
            && !p.group_id.is_nil()
            && self.rights().has_power(&p.group_id, crate::world::land::powers::LAND_DEED)
            && !p.is_group_owned
    }

    /// Region flag of the selection region.
    fn region_flag(&self, flag: u32) -> bool {
        self.region.as_ref().is_some_and(|r| r.flags & flag != 0)
    }
}

/// The parcel a dialog was opened for, and who held it: its answer goes to
/// no other one.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Asked {
    handle: RegionHandle,
    local_id: i32,
    owner: Uuid,
    group: Uuid,
}

/// Modal questions of the floater (LLNotificationsUtil confirmations and
/// the small floaters it opens).
enum Dialog {
    Confirm(dialogs::Confirm),
    /// LLFloaterGroupPicker for "Choose".
    GroupPicker,
    /// LLFloaterSellLand.
    Sell(dialogs::SellForm),
    /// LLFloaterBanDuration for the residents picked.
    BanDuration {
        ids: Vec<Uuid>,
        temporary: bool,
        hours: u32,
        /// Residents already banned whose duration changes.
        replace: bool,
    },
    /// A message with only "OK" (alerts of the panels).
    Message(String),
    /// The covenant or the description in full (Overview).
    Read(dialogs::Reading),
    /// LLFloaterURLEntry for the media home page.
    MediaUrl(String),
    /// LLFloaterExperiencePicker for a list of the parcel
    /// (AL_ALLOW_EXPERIENCE / AL_BLOCK_EXPERIENCE).
    ExperiencePicker(dialogs::ExperiencePicker),
    /// LLFloaterSettingsPicker for the parcel's environment.
    EnvironmentPicker(dialogs::EnvironmentPicker),
    /// Deed or Abandon from Manage: the land's name typed before OK.
    Typed {
        action: dialogs::Confirm,
        typed: String,
    },
}

/// Who the avatar picker is choosing for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PickFor {
    Access,
    Ban,
    SellTo,
    /// A list of the Aurora window's People (`AL_BAN` or `AL_ACCESS`), and
    /// the parcel it was opened for: what is chosen goes to that one only.
    People {
        kind: u32,
        parcel: Option<(RegionHandle, i32)>,
    },
}

/// The About Land window's floater id: each layout keeps its own place and
/// size.
pub fn window_id(classic: bool) -> &'static str {
    if classic { "about_land" } else { "about_land_aurora" }
}

#[derive(Default)]
pub struct LandUi {
    /// The classic window's tab.
    tab: Tab,
    /// The Aurora window's page; on "Manage" the section in view, the one
    /// to scroll to and the folded parts that are open.
    page: Page,
    /// Manage: the section shown, and the setting a "Worth a look" fix
    /// changed (it glows for a moment).
    manage_sec: manage::Section,
    /// The demo's changes to stage once the parcel is known (1), and its
    /// review to open (2).
    demo_changes: u8,
    manage_flash: Option<(settings::Setting, f64)>,
    /// Manage's changes, kept until "Review and save" (`world::land_stage`).
    /// While Manage draws it is lent to `world.land.capture`.
    stage: crate::world::land_stage::Stage,
    /// "Put back" clicked on these settings this frame.
    put_back: Vec<settings::Setting>,
    /// "Put back" on the experiences: their lists as they were.
    restore_experiences: bool,
    /// The window was closed by the viewer, not by the user (RLVa
    /// @showloc): no review first, the staged changes wait for the next
    /// opening.
    forced_close: bool,
    /// The last "Save" was refused (a day change for a parcel outside the
    /// agent's region): the bottom bar says why.
    save_refused: bool,
    /// The review sheet is open; it opened because the window was closing.
    review: bool,
    closing: bool,
    /// The footer's and the review's decisions, carried out by `show`.
    close_now: bool,
    save_now: bool,
    discard_now: bool,
    /// The last save's undo and when it was saved; "Undo" was clicked.
    undo: Option<(crate::world::land_stage::Stage, f64)>,
    /// That undo was sent. It is kept a while: should the region refuse it,
    /// the parcel's next answer shows the save still there, and it is
    /// offered again.
    undo_sent: bool,
    undo_now: bool,
    /// Auto return typed in hours rather than minutes.
    clean_hours: bool,
    /// The owner (or an officer) looks at the parcel as someone else would
    /// ("View as").
    view_as: Option<aurora::Preview>,
    /// The parcel picture's blurred band over the top of the Aurora window:
    /// the picture it was made from and its texture (`App::land_band`).
    pub band: Option<(Uuid, egui::TextureHandle)>,
    /// The picture the window draws its band from this frame.
    band_source: Option<Uuid>,
    /// People in a compact window: the list shown (`AL_BAN` or
    /// `AL_ACCESS`; 0 is the banned one). Manage › Objects: the object
    /// owners ticked.
    people_list: u32,
    owners_sel: HashSet<Uuid>,
    /// Demo captures of "People and objects": ask for the object owners
    /// once, as the Refresh button does.
    refresh_owners_once: bool,
    /// Demo captures: scroll "People and objects" to the object owners.
    scroll_to_owners: bool,
    /// Demo captures: "Show" the owner's objects once the parcel is known.
    show_once: bool,
    was_open: bool,
    name: Draft,
    name_target: Option<(RegionHandle, i32)>,
    desc: Draft,
    clean_time: Draft,
    media_desc: Draft,
    music_url: Draft,
    dialog: Option<Dialog>,
    /// The parcel the open dialog is about.
    dialog_for: Option<Asked>,
    picker: AvatarPicker,
    pick_for: Option<PickFor>,
    /// The parcel the open resident picker is choosing for.
    picker_parcel: Option<(RegionHandle, i32)>,
    /// Demo captures: the resident picker of People's allowed list, once
    /// the parcel is known.
    pick_once: bool,
    texture: TexturePicker,
    /// Which texture the picker is choosing: true = snapshot, false = media.
    texture_snapshot: bool,
    texture_context: Option<(u64, RegionHandle, i32)>,
    /// Object owners list: selected row, sort column and order.
    owner_sel: Option<Uuid>,
    owner_sort: Option<(usize, bool)>,
    access_sel: HashSet<Uuid>,
    ban_sel: HashSet<Uuid>,
    /// People: what is typed in the ban and allow fields, the ban field's
    /// duration (`people::DURATIONS`), the lit suggestion, when a field was
    /// last typed in (its list, egui time) and the last change to undo.
    ban_query: String,
    allow_query: String,
    ban_pick: usize,
    people_hi: usize,
    people_typed: (u32, f64),
    list_undo: Option<people::ListUndo>,
    allowed_exp_sel: Option<Uuid>,
    blocked_exp_sel: Option<Uuid>,
    /// Day length / offset being dragged (hours), committed on release.
    env_drag: Option<(f32, f32)>,
    /// A saved day change waiting for the region's answer (the parcel, and
    /// the change as staged): refused, it is staged again and leaves the
    /// undo, so the bottom bar never says "Saved" for it.
    day_wait: Option<((RegionHandle, i32), ((f32, f32), (f32, f32)))>,
    /// "Custom" was chosen: the app opens the day cycle editor on the
    /// parcel's day (taken once).
    pub custom_day: bool,
    /// Sound tab: the music URL last sent (region and parcel, whose number
    /// other regions use too, then URL) and the selection revision then
    /// (FIRE-29157).
    last_music_url: Option<((RegionHandle, i32), String)>,
    last_music_rev: u64,
    /// Access tab: passes sold to the group (the combo, not kept by the
    /// parcel), pass price / hours being edited.
    pass_to_group: bool,
    pass_edit: Option<(i32, f32)>,
    /// "Buy access" of the ground menu: when it was asked, while the
    /// properties of the parcel it selected are awaited.
    pass_wanted: Option<std::time::Instant>,
    /// The Buy Land window follows the selection (set by the app each
    /// frame): closing the floater leaves it the parcel, as
    /// LLViewerParcelMgr::deselectUnused keeps a selection another holder
    /// (LLFloaterBuyLandUI's handle) uses.
    pub buy_land_holds: bool,
    /// Export / import file dialog running.
    file_job: Option<files::Job>,
    /// The parcel an import was started for: it goes to that parcel's
    /// list only.
    file_for: Option<(RegionHandle, i32)>,
    /// An imported list (its kind, the file's text) that finished during a
    /// preview, applied once it ends.
    import_waiting: Option<(u32, String)>,
    /// Offline demo: the region answers LandResources.
    demo: bool,
    /// "Script info" (LLFloaterScriptLimits).
    scripts: scripts::ScriptsUi,
    /// Images to stream (snapshot, media texture).
    pub wanted_images: HashSet<Uuid>,
    /// Residents whose profile picture the header waits for.
    pub wanted_pics: HashSet<Uuid>,
}

impl LandUi {
    fn sync_name_target(&mut self, handle: RegionHandle, parcel: Option<&ParcelInfo>) {
        let target = parcel.map(|parcel| (handle, parcel.local_id));
        if self.name_target != target {
            self.name.reset(parcel.map_or("", |parcel| parcel.name.as_str()));
            self.name_target = target;
        } else if let Some(parcel) = parcel {
            self.name.sync(&parcel.name);
        }
    }

    fn commit_name(&mut self, world: &mut World) {
        let pending = self.name.take_pending();
        self.apply_name(world, pending);
    }

    fn apply_name(&mut self, world: &mut World, pending: Option<String>) {
        let Some(name) = pending else {
            return;
        };
        let selected = world.land.sel.as_ref().and_then(|selection| {
            selection
                .parcel
                .as_deref()
                .map(|parcel| ((selection.handle, parcel.local_id), parcel))
        });
        let target = selected.map(|(target, _)| target);
        // LLPanelLandGeneral::refresh / isParcelModifiableByAgent with
        // GP_LAND_CHANGE_IDENTITY (llfloaterland.cpp, llviewerparcelmgr.cpp).
        // Ownership, group powers and lease status may change while typing.
        let can_identity = selected.is_some_and(|(_, parcel)| {
            modifiable_by_agent(
                parcel,
                &AgentRights {
                    id: world.agent_id,
                    groups: &world.groups.groups,
                    god: world.god_level > 0,
                },
                crate::world::land::powers::LAND_CHANGE_IDENTITY,
            )
        });
        if target != self.name_target || !can_identity {
            self.name.reset(selected.map_or("", |(_, parcel)| parcel.name.as_str()));
            self.name_target = target;
            return;
        }
        world.land.update(|u| u.name = name);
        self.sent_at_once(world, field::NAME);
    }

    /// A change sent at once (the header, Overview's picture drop) leaves
    /// the stage, so that "Save" does not put the staged value back over it.
    fn sent_at_once(&mut self, world: &World, fields: u64) {
        if world.land.capture.is_none() {
            self.stage.put_back(fields, 0);
        }
    }

    fn commit_name_for_transition(&mut self, page: Page, view_as: Option<aurora::Preview>, world: &mut World) {
        if page != self.page || view_as != self.view_as {
            self.commit_name(world);
        }
    }

    /// A new page or "View as": the open dialogs and pickers go. Manage's
    /// changes are staged only while Manage draws, so one of its dialogs
    /// confirmed from another page would go out at once, unreviewed (and a
    /// preview sends nothing).
    fn drop_dialogs(&mut self) {
        self.dialog = None;
        self.dialog_for = None;
        self.picker.open = false;
        self.pick_for = None;
        self.texture.open = false;
    }

    /// Open on the parcel at a global position (right-click on land, mini-map).
    pub fn select_at_global(world: &mut World, gx: f64, gy: f64) {
        if let Some((h, pos, size)) = Self::region_at_global(world, gx, gy) {
            world.land.select_at(h, pos, size);
        }
    }

    /// Land.BuyPass of the ground menu (LLLandBuyPass): the parcel at a
    /// global position is selected, and the question follows once its
    /// properties arrive, with or without the floater.
    pub fn buy_pass_at(&mut self, world: &mut World, gx: f64, gy: f64) {
        if let Some((h, pos, size)) = Self::region_at_global(world, gx, gy) {
            world.land.select_at(h, pos, size);
            self.pass_wanted = Some(std::time::Instant::now());
        }
    }

    /// The picture whose band the window waits for (`App::land_band`).
    pub fn band_missing(&self) -> Option<Uuid> {
        self.band_source.filter(|id| self.band.as_ref().is_none_or(|(made, _)| made != id))
    }

    /// The pass question is shown.
    fn asks_pass(&self) -> bool {
        matches!(self.dialog, Some(Dialog::Confirm(dialogs::Confirm::BuyPass)))
    }

    /// The ground menu's pass question, awaited or shown (EXT-6464), or the
    /// Buy Land window uses the selection: closing the floater keeps it.
    pub fn keeps_selection(&self) -> bool {
        self.pass_wanted.is_some() || self.asks_pass() || self.buy_land_holds
    }

    /// While `@showloc` hides the floater until its parcel is known: the
    /// ground menu's pass question goes on and stays drawn, and nothing of
    /// the floater is drawn or closed.
    pub fn pass_while_hidden(&mut self, ctx: &egui::Context, p: &Palette, world: &mut World) {
        self.pass_question(world);
        if self.asks_pass() {
            let view = self.view(world);
            dialogs::show(ctx, p, self, &view, world);
        }
    }

    /// LLPanelLandGeneral::onClickBuyPass, once the parcel asked by the
    /// ground menu is known. The menu cannot grey the entry as
    /// LLMenuParcelObserver does (it does not know the parcel before it is
    /// selected), so a parcel without a pass for us says why instead.
    fn pass_question(&mut self, world: &mut World) {
        /// No answer from the simulator: the question is dropped.
        const WAIT: std::time::Duration = std::time::Duration::from_secs(15);
        let Some(asked) = self.pass_wanted else {
            return;
        };
        let Some(sel) = world.land.sel.as_ref() else {
            self.pass_wanted = None;
            return;
        };
        let Some(parcel) = sel.parcel.clone() else {
            if asked.elapsed() > WAIT {
                log::info!("Buy access: no parcel properties after {} s", WAIT.as_secs());
                self.pass_wanted = None;
            }
            return;
        };
        self.pass_wanted = None;
        let refusal = overview::pass_refusal(&parcel, world.agent_id, overview::collision_banned(world));
        if refusal.is_none() {
            self.dialog = Some(Dialog::Confirm(dialogs::Confirm::BuyPass));
            return;
        }
        let why = overview::pass_refusal_words(refusal);
        world.notifications.push(
            crate::world::notifications::Kind::Info,
            aurora_i18n::tr!("ui-context-buy-access"),
            why,
            crate::world::notifications::Data::None,
        );
    }

    /// The region we are connected to that holds a global position: its
    /// handle, the position in it and its size. "About Land" only reaches
    /// the parcels of these regions.
    pub fn region_at_global(world: &World, gx: f64, gy: f64) -> Option<(aurora_net::RegionHandle, glam::Vec3, (f32, f32))> {
        world.regions.iter().find_map(|(h, r)| {
            let (ox, oy) = aurora_net::handle_to_origin(*h);
            let (sx, sy) = (r.heightmap.size_x.max(256) as f64, r.heightmap.size_y.max(256) as f64);
            let (lx, ly) = (gx - ox as f64, gy - oy as f64);
            ((0.0..sx).contains(&lx) && (0.0..sy).contains(&ly)).then_some((
                *h,
                glam::Vec3::new(lx as f32, ly as f32, 0.0),
                (sx as f32, sy as f32),
            ))
        })
    }

    /// Show a tab by its key (`Tab::key`), its label in the interface language
    /// or its index (demo captures). The Aurora window opens the page that
    /// holds it, or a page by its key (`Page::key`).
    /// AURORA_DEMO_LAND=…:as-officer|as-visitor: "View as" at the start
    /// (dropped by the window when the agent may not preview so).
    /// AURORA_DEMO_LAND=…:changed|review: Manage with two changes waiting
    /// (the teleports blocked, building open to everyone), and with
    /// `review` the sheet that saves them open.
    pub fn demo_changes(&mut self, changes: Option<&str>) {
        self.demo_changes = match changes {
            Some("changed") => 1,
            Some("review") => 2,
            _ => 0,
        };
    }

    pub fn demo_view_as(&mut self, view_as: Option<&str>) {
        self.view_as = match view_as {
            Some("officer") => Some(aurora::Preview::Officer),
            Some("visitor") => Some(aurora::Preview::Visitor),
            _ => None,
        };
    }

    pub fn set_tab(&mut self, name: &str) {
        let key = name.trim().to_lowercase();
        // the pickers of the environment and of the experiences, open
        if key == "environment-picker" || key == "experience-picker" {
            let env = key == "environment-picker";
            let section = if env {
                manage::Section::Environment
            } else {
                manage::Section::Experiences
            };
            self.page = Page::Manage;
            self.manage_sec = section;
            self.dialog = Some(if env {
                Dialog::EnvironmentPicker(dialogs::EnvironmentPicker {
                    track: None,
                    filter: String::new(),
                    selected: None,
                })
            } else {
                let mut picker = dialogs::ExperiencePicker::new(aurora_net::land::AL_ALLOW_EXPERIENCE, 42);
                picker.search_now = true;
                Dialog::ExperiencePicker(picker)
            });
            return;
        }
        if matches!(
            key.as_str(),
            "scripts" | "scripts-descending" | "scripts-name" | "scripts-owner" | "scripts-empty" | "scripts-attachments"
        ) {
            self.page = Page::Manage;
            self.manage_sec = manage::Section::Objects;
            self.scripts.demo(&key);
            return;
        }
        if key == "show-objects" {
            self.page = Page::Manage;
            self.manage_sec = manage::Section::Objects;
            self.show_once = true;
            return;
        }
        // "Visibility and search", unfolded (its name, description and
        // picture rows; the demo parcel then has a long description)
        if key == "visibility" {
            self.page = Page::Manage;
            self.manage_sec = manage::Section::General;
            return;
        }
        // the sale, the deed and what cannot be undone: a part of General in
        // the classic window
        if key == "ownership" {
            self.page = Page::Manage;
            self.manage_sec = manage::Section::Ownership;
            self.tab = Tab::General;
            return;
        }
        // People's allowed list, shown first in a compact window: as it is,
        // with its resident picker open, or with the start of a friend's
        // name typed
        if matches!(key.as_str(), "people-allowed" | "people-picker" | "people-typed") {
            self.page = Page::People;
            self.people_list = aurora_net::land::AL_ACCESS;
            self.pick_once = key == "people-picker";
            if key == "people-typed" {
                self.allow_query = "no".into();
            }
            return;
        }
        if key == "owners" {
            self.page = Page::Manage;
            self.manage_sec = manage::Section::Objects;
            self.refresh_owners_once = true;
            self.scroll_to_owners = true;
            return;
        }
        if let Some(page) = Page::ALL.into_iter().find(|p| p.key() == key) {
            self.page = page;
            self.refresh_owners_once = page == Page::Manage;
            return;
        }
        let by_name = |t: &&Tab| {
            let l = t.label().to_lowercase();
            t.key() == key || l == key || l.replace(['é', 'è'], "e") == key
        };
        if let Some(t) = Tab::ALL
            .iter()
            .find(by_name)
            .or_else(|| key.parse::<usize>().ok().and_then(|i| Tab::ALL.get(i)))
        {
            self.tab = *t;
            let (page, section) = Page::of(*t);
            self.page = page;
            if let Some(section) = section {
                self.manage_sec = section;
            }
        }
    }

    /// LLFloaterLand::onOpen: no selection, the agent's parcel.
    fn select_agent_parcel(world: &mut World) {
        if let Some(h) = world.main_region {
            let size = world.regions.get(&h).map_or((256.0, 256.0), |r| {
                (r.heightmap.size_x.max(256) as f32, r.heightmap.size_y.max(256) as f32)
            });
            let pos = world.agent.position;
            world.land.select_at(h, pos, size);
        }
    }

    /// Show the floater; `open` is the panel flag (the top bar ⓘ, menus),
    /// `region_map` the mini-map's image of the selection's region (the
    /// classic header), `avatars` the profile pictures, `streams` the saved
    /// music streams. `classic`: Firestorm's nine tabs rather than Aurora's
    /// pages. True when the streams changed.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &mut World,
        images: &HashMap<Uuid, egui::TextureHandle>,
        avatars: &HashMap<Uuid, egui::TextureHandle>,
        region_map: Option<&egui::TextureHandle>,
        streams: &mut Vec<String>,
        demo: bool,
        classic: bool,
        open: &mut bool,
    ) -> bool {
        let mut streams_changed = false;
        self.band_source = None;
        let forced = std::mem::take(&mut self.forced_close);
        if !*open
            && self.was_open
            && !classic
            && !forced
            && (self.has_staged(world) || (self.page == Page::Manage && self.view_as.is_none() && self.name.text != self.name.base))
        {
            // closed with changes not saved (the top bar's button, a menu):
            // the review asks first, as for the title bar's close; a name
            // being typed on Manage joins the stage below
            *open = true;
            // the button forgot that the window was outside
            // (`toggle_floater`): it only asks, where it is
            let window = egui::Id::unique(window_id(classic));
            if crate::outside::native(ctx, window) {
                crate::outside::want(ctx, window, true);
            }
            self.page = Page::Manage;
            self.view_as = None;
            self.review = true;
            self.closing = true;
        }
        if !*open {
            if self.was_open {
                self.commit_name(world);
                // onVisibilityChanged: the selection is dropped with the
                // floater, and the objects "Show" highlighted (unhighlightAll);
                // the pass question keeps it until answered (EXT-6464)
                world.land.unhighlight();
                if !self.asks_pass() {
                    self.dialog = None;
                    self.dialog_for = None;
                }
                if !self.keeps_selection() {
                    world.land.deselect();
                }
                self.scripts.open = false;
                self.picker.open = false;
                self.picker_parcel = None;
                self.texture.open = false;
                self.was_open = false;
            }
            // the ground menu's question, without the floater; a selection
            // only the question used goes with it (the Buy Land window keeps it)
            let asking = self.pass_wanted.is_some() || self.asks_pass();
            self.pass_question(world);
            if self.asks_pass() {
                let view = self.view(world);
                dialogs::show(ctx, p, self, &view, world);
            }
            if asking && !self.keeps_selection() {
                world.land.deselect();
            }
            return false;
        }
        self.pass_question(world);
        if !self.was_open {
            self.was_open = true;
            if world.land.sel.is_none() {
                Self::select_agent_parcel(world);
            }
        }
        if self.show_once && world.land.sel.as_ref().is_some_and(|s| s.parcel.is_some()) {
            self.show_once = false;
            world.land.show_objects(aurora_net::land::RT_OWNER, Vec::new());
        }
        if self.pick_once && world.land.sel.as_ref().is_some_and(|s| s.parcel.is_some()) {
            self.pick_once = false;
            people::open_picker(self, world, aurora_net::land::AL_ACCESS);
        }
        self.demo = demo;
        // Manage's changes wait in the stage: lent to `world.land` while the
        // window and its dialogs draw, so that every `world.land.update` of
        // the shared panes lands in it instead of going out
        let staging = !classic && self.page == Page::Manage && self.view_as.is_none();
        let shown_as = (self.page, self.view_as);
        if staging {
            world.land.lend_stage(std::mem::take(&mut self.stage));
            if self.closing {
                // the name typed when the window was asked to close
                self.commit_name(world);
            }
            if self.demo_changes > 0 && world.land.sel.as_ref().is_some_and(|s| s.parcel.is_some()) {
                world.land.update(|u| u.landing_type = 0);
                world.land.update(|u| u.flags |= aurora_net::parcel_flags::CREATE_OBJECTS);
                self.review = self.demo_changes == 2;
                self.demo_changes = 0;
            }
        }
        let mut view = self.view(world);
        if let Some(stage) = world.land.capture.as_ref()
            && !stage.is_empty()
            && let Some(real) = view.parcel.as_ref()
        {
            view.parcel = Some(std::sync::Arc::new(stage.shown(real)));
        }
        // Once before either editor: committing the header must not be
        // undone by Manage syncing the same frame's older snapshot. A new
        // parcel target also discards the previous parcel's unfinished draft.
        self.sync_name_target(view.handle, view.parcel.as_deref());
        let screen = ctx.content_rect();
        // FIRE-17280: no experiences tab where the region has none
        let has_xp = demo
            || world
                .regions
                .get(&view.handle)
                .is_some_and(|r| r.caps.contains_key("RegionExperiences"));
        // each layout keeps its own size
        let id = window_id(classic);
        let (size, min_size) = if classic {
            (Vec2::new(790.0, 620.0), Vec2::new(740.0, 470.0))
        } else {
            (aurora::SIZE, aurora::MIN_SIZE)
        };
        let mut floater = Floater::new(
            id,
            aurora_i18n::tr!("common-about-land"),
            egui::pos2(screen.center().x - size.x / 2.0, 80.0),
            size,
        )
        .help(aurora_i18n::tr!("ui-land-mod-information-and-settings-for-the-selected-parcel"));
        floater.min_size = min_size;
        // the Aurora window: its picture behind the title, and the camera
        // of LLPanelLandOptions' snapshot in the title bar
        let mut change_picture = false;
        if !classic {
            floater = floater.backdrop();
            if self.view_as.is_none() && overview::can_change_picture(&view) {
                floater.actions.push((
                    "camera-filled",
                    aurora_i18n::tr!("ui-land-overview-change-picture"),
                    &mut change_picture,
                ));
            }
        }
        floater.show(ctx, p, open, |ui| {
            if !classic {
                let pics = aurora::Pictures { images, avatars };
                streams_changed = aurora::show(ui, p, self, &view, world, &pics, streams, has_xp);
                return;
            }
            let tabs: Vec<Tab> = Tab::ALL.into_iter().filter(|t| *t != Tab::Experiences || has_xp).collect();
            if !tabs.contains(&self.tab) {
                self.tab = Tab::General;
            }
            let height = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(140.0, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(140.0);
                    crate::ui::scroll_area::ScrollArea::vertical()
                        .id_salt("land_navigation")
                        .show(ui, |ui| {
                            for tab in tabs {
                                if widgets::navigation(ui, p, tab.icon(), tab.label(), self.tab == tab).clicked() {
                                    self.tab = tab;
                                }
                            }
                        });
                });
                widgets::divider(ui, p);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    if let Some(parcel) = &view.parcel {
                        header(ui, p, &view, parcel, region_map);
                    }
                    ui.add_space(6.0);
                    widgets::section_header(ui, p, "adjustments-filled", self.tab.label());
                    let tab = self.tab;
                    streams_changed = pane(ui, p, self, &view, world, images, streams, tab);
                });
            });
        });
        if change_picture && let Some(parcel) = view.parcel.as_ref() {
            self.texture_snapshot = true;
            self.texture
                .open_copy_transfer(aurora_i18n::tr!("ui-land-options-land-picture"), parcel.snapshot_id);
        }
        if !*open {
            // The close button clears `open` after drawing the body, so flush
            // here before the next frame takes the closed-state early return
            // (on Manage the name joins the stage, so the review below asks
            // for it too).
            self.commit_name(world);
        }
        if !*open && !classic && self.has_staged(world) {
            // closing with changes not saved: the review asks first
            *open = true;
            self.page = Page::Manage;
            self.view_as = None;
            self.review = true;
            self.closing = true;
        }
        dialogs::show(ctx, p, self, &view, world);
        scripts::show(ctx, p, &mut self.scripts, &view, world);
        // residents are chosen for the parcel the picker was opened on: it
        // closes when another one is selected, before its properties come
        let here = people::parcel_here(world);
        if !self.picker.open {
            self.picker_parcel = None;
        } else if self.picker_parcel.is_none() {
            self.picker_parcel = here;
        } else if self.picker_parcel != here {
            self.picker.open = false;
            self.pick_for = None;
            self.picker_parcel = None;
        }
        if let Some(ids) = self.picker.show(ctx, p, world) {
            match self.pick_for.take() {
                Some(PickFor::Access) => access::add_allowed(world, &ids),
                Some(PickFor::Ban) => {
                    // LLFloaterBanDuration comes next, for this parcel
                    self.dialog_for = view.asked();
                    self.dialog = Some(Dialog::BanDuration {
                        ids,
                        temporary: false,
                        hours: 1,
                        replace: false,
                    })
                }
                Some(PickFor::SellTo) => {
                    if let Some(Dialog::Sell(form)) = self.dialog.as_mut()
                        && let Some(id) = ids.first()
                    {
                        form.buyer = Some(*id);
                        world.social.want_name(*id);
                    }
                }
                Some(PickFor::People { kind, parcel }) => {
                    let now_t = ctx.input(|i| i.time);
                    people::picked(self, world, kind, parcel, &ids, view.now, now_t);
                }
                None => {}
            }
        }
        let texture_context = view
            .parcel
            .as_ref()
            .map(|parcel| (self.texture.generation, view.handle, parcel.local_id));
        if self
            .texture_context
            .is_some_and(|before| before.0 == self.texture.generation && Some(before) != texture_context)
        {
            // A previous parcel's Cancel baseline must never reach a new parcel.
            self.texture.open = false;
        }
        self.texture_context = texture_context.filter(|_| self.texture.open);
        if let Some(asset) = self.texture.show_live(ctx, p, world, images) {
            if let Some(slot) = self.texture.dropped_slot() {
                self.texture_snapshot = slot == 1;
            }
            if self.texture_snapshot {
                world.land.update(|u| u.snapshot_id = asset);
                self.sent_at_once(world, field::SNAPSHOT_ID);
            } else {
                world.land.update(|u| u.media_id = asset);
                self.sent_at_once(world, field::MEDIA_ID);
            }
        }
        self.wanted_images.extend(self.texture.wanted_images.drain());
        if let Some(stage) = world.land.capture.take() {
            self.stage = stage;
        }
        // whatever moved the page (the header, People's "Edit", the review)
        if !classic && (self.page, self.view_as) != shown_as {
            self.drop_dialogs();
        }
        self.finish_stage(world, ctx.input(|i| i.time));
        if std::mem::take(&mut self.close_now) {
            *open = false;
            widgets::closed_by_user(ctx, id);
        }
        streams_changed
    }

    /// The viewer closes the window (RLVa @showloc refused it): no review.
    /// A name being typed is kept: staged when Manage shows it (it waits
    /// with the other changes), sent like any close otherwise.
    pub fn force_close(&mut self, world: &mut World, classic: bool) {
        self.forced_close = true;
        if !classic && self.page == Page::Manage && self.view_as.is_none() {
            world.land.lend_stage(std::mem::take(&mut self.stage));
            self.commit_name(world);
            self.stage = world.land.capture.take().unwrap_or_default();
        } else {
            self.commit_name(world);
        }
    }

    /// Changes staged in Manage, lent or not.
    fn has_staged(&self, world: &World) -> bool {
        !world.land.capture.as_ref().unwrap_or(&self.stage).is_empty()
    }

    /// What the footer and the review asked this frame, once the stage is
    /// back: save it as one update, drop it, or send the last save's undo.
    fn finish_stage(&mut self, world: &mut World, time: f64) {
        if std::mem::take(&mut self.restore_experiences) {
            world.land.discard_stage(&self.stage);
            self.stage.lists = 0;
            self.stage.restore_lists = false;
            self.stage.experiences = None;
            self.stage.xp_delta = Default::default();
            self.stage.xp_shown = None;
        }
        manage::tidy(&mut self.stage);
        if std::mem::take(&mut world.land.env_source_changed) {
            // timing made for the source the parcel no longer has
            self.stage.day = None;
            self.env_drag = None;
            self.day_wait = None;
        }
        if let Some((target, day)) = self.day_wait {
            let sel = world.land.sel.as_ref();
            let here = sel.and_then(|s| s.local_id().map(|id| (s.handle, id)));
            match sel.map(|s| &s.env) {
                _ if here != Some(target) => self.day_wait = None,
                Some(crate::world::land::EnvState::Ready(_)) => {
                    // saved now: Undo's time starts with the answer
                    self.day_wait = None;
                    if let Some((_, at)) = self.undo.as_mut() {
                        *at = time;
                    }
                }
                Some(crate::world::land::EnvState::Failed(_)) => {
                    self.day_wait = None;
                    self.stage.follow(Some(target));
                    if self.stage.day.is_none() {
                        self.stage.day = Some(day);
                    }
                    if let Some((undo, _)) = self.undo.as_mut() {
                        undo.day = None;
                        if undo.is_empty() {
                            self.undo = None;
                        }
                    }
                }
                _ => {}
            }
        }
        if std::mem::take(&mut self.discard_now) {
            world.land.discard_stage(&self.stage);
            self.stage = Default::default();
            self.clean_time = Draft::default();
            self.env_drag = None;
        }
        // back in the parcel's region, or nothing left to send: the reason
        // no longer holds
        let home = world.land.sel.as_ref().is_some_and(|sel| world.main_region == Some(sel.handle));
        if home || (self.stage.is_empty() && self.undo.is_none()) {
            self.save_refused = false;
        }
        if std::mem::take(&mut self.save_now) {
            let stage = std::mem::take(&mut self.stage);
            let day_now = match world.land.sel.as_ref().map(|s| &s.env) {
                Some(crate::world::land::EnvState::Ready(env)) => Some(environment::day_hours(Some(env), None)),
                _ => None,
            };
            let saved = world.land.save_stage(&stage, world.main_region, day_now);
            self.save_refused = saved.is_none();
            if saved.is_none() {
                // nothing went out: the changes stay, with the reason
                self.stage = stage;
            } else if let Some(undo) = saved {
                self.day_wait = stage.target.zip(stage.day);
                self.undo = (!undo.is_empty()).then_some((undo, time));
                self.undo_sent = false;
                // FIRE-29157: a stream the region answers with another URL
                // leaves the saved streams; only once it was really sent
                if let (Some(url), Some(target)) = (stage.music_url(), stage.target) {
                    self.last_music_url = Some((target, url.to_owned()));
                    self.last_music_rev = world.land.sel.as_ref().map_or(0, |sel| sel.properties);
                }
            }
        }
        if std::mem::take(&mut self.undo_now)
            && let Some((undo, at)) = self.undo.take()
        {
            // refused (a day change for a parcel outside the agent's
            // region): kept, with the reason, until it expires
            let parcel = world.land.sel.as_ref().and_then(|s| s.parcel.clone());
            let mut now = parcel.map_or_else(|| undo.clone(), |p| undo.still_current(&p));
            if world.land.save_stage(&now, world.main_region, None).is_none() {
                self.undo = Some((undo, at));
                self.save_refused = true;
            } else {
                // offered again as it was sent, without the sale another
                // manager changed: that one would hide the rest
                now.keep_update_only();
                self.undo = (!now.is_empty()).then_some((now, time));
                self.undo_sent = true;
            }
        }
    }

    fn view(&self, world: &World) -> View {
        let sel = world.land.sel.as_ref();
        let handle = sel.map_or(world.main_region.unwrap_or(0), |s| s.handle);
        let region = world.regions.get(&handle).and_then(|r| {
            r.info.as_ref().map(|i| RegionView {
                name: i.name.clone(),
                owner: i.owner,
                estate_manager: crate::world::land::manages_estate(i, &world.agent_rights()),
                product: i.product_name.clone(),
                sim_access: i.sim_access,
                flags: i.region_flags,
                max_tasks: r.max_tasks,
                has_land_resources: r.caps.contains_key("LandResources") || self.demo,
            })
        });
        View {
            parcel: sel.and_then(|s| s.parcel.clone()),
            handle,
            region,
            agent: world.agent_id,
            god: world.god_level > 0,
            groups: world.groups.groups.clone(),
            same_region: world.main_region == Some(handle),
            now: now_secs(),
        }
    }
}

/// One of the nine panes, over the room left below the cursor. True when
/// the saved music streams changed.
#[allow(clippy::too_many_arguments)]
fn pane(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    view: &View,
    world: &mut World,
    images: &HashMap<Uuid, egui::TextureHandle>,
    streams: &mut Vec<String>,
    tab: Tab,
) -> bool {
    let mut streams_changed = false;
    let body = egui::Rect::from_min_max(ui.cursor().min, ui.max_rect().max);
    ui.allocate_rect(body, egui::Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(body)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(body.intersect(ui.clip_rect()));
    let ui = &mut child;
    ui.spacing_mut().item_spacing.y = 4.0;
    // the tabs made of rows scroll when the window is small; the
    // others size their lists to the height left
    let scroll = |ui: &mut egui::Ui, body: &mut dyn FnMut(&mut egui::Ui)| {
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("about_land_body")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width() - 6.0);
                body(ui)
            });
    };
    match tab {
        Tab::General => scroll(ui, &mut |ui| general::show(ui, p, s, view, world)),
        Tab::Covenant => covenant::show(ui, p, view, world),
        Tab::Objects => objects::show(ui, p, s, view, world),
        Tab::Options => scroll(ui, &mut |ui| options::show(ui, p, s, view, world, images)),
        Tab::Media => scroll(ui, &mut |ui| media::show(ui, p, s, view, world, images)),
        Tab::Sound => streams_changed = sound::show(ui, p, s, view, world, streams),
        Tab::Access => access::show(ui, p, s, view, world),
        Tab::Experiences => experiences::show(ui, p, s, view, world),
        Tab::Environment => environment::show(ui, p, s, view, world),
    }
    streams_changed
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The region's map in the header stands beside the texts from the top of
/// the name's letters to the bottom of the gauge: its side, and how far
/// under the top of the name's line its letters start.
const HEADER_MAP: f32 = 87.0;
const HEADER_MAP_TOP: f32 = 4.0;

/// The parcel at a glance, over the tabs: the mini-map's image of its
/// region, its name, its area, and a gauge of the objects on the owner's
/// land in the region against what it may hold (the "Region
/// capacity" of the objects tab), which follows the simulator while the
/// floater is open (`Land::tick`). Not in Firestorm's floater.
fn header(ui: &mut egui::Ui, p: &Palette, v: &View, parcel: &ParcelInfo, map: Option<&egui::TextureHandle>) {
    let usage = PrimUsage::of(parcel, v.region.as_ref().map_or(0, |r| r.max_tasks));
    let region = v.region.as_ref().map_or("", |r| r.name.as_str());
    widgets::surface(ui, p, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.add_space(HEADER_MAP_TOP);
                let picture = widgets::picture(ui, p, map, Vec2::splat(HEADER_MAP), "map", "");
                if !region.is_empty() {
                    picture.on_hover_text(region);
                }
            });
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(RichText::new(&parcel.name).size(18.0).strong().color(p.ink)).truncate());
                ui.label(RichText::new(region).size(11.0).color(p.muted));
                ui.horizontal(|ui| {
                    widgets::stat(
                        ui,
                        p,
                        aurora_i18n::tr!("common-area"),
                        &format!("{} m²", aurora_i18n::integer(parcel.area as i64)),
                    );
                    // public land holds nothing and has no capacity
                    if usage.max > 0 || usage.used > 0 {
                        widgets::divider(ui, p);
                        widgets::stat(
                            ui,
                            p,
                            aurora_i18n::tr!("common-objects"),
                            &format!(
                                "{} / {}",
                                aurora_i18n::integer(usage.used as i64),
                                aurora_i18n::integer(usage.max as i64)
                            ),
                        );
                        widgets::divider(ui, p);
                        widgets::stat(
                            ui,
                            p,
                            aurora_i18n::tr!("ui-land-mod-objects-available"),
                            &aurora_i18n::integer(usage.available().max(0) as i64),
                        );
                    }
                });
                if usage.max > 0 || usage.used > 0 {
                    ui.add_space(2.0);
                    let over = -usage.available();
                    // the accent while there is room, the caution color with
                    // a fifth left, the danger color with a tenth left
                    let tint = match usage.room() {
                        PrimRoom::Plenty => None,
                        PrimRoom::Low => Some(p.warn),
                        PrimRoom::Critical => Some(p.danger),
                    };
                    let width = ui.available_width();
                    let gauge = ui
                        .scope(|ui| widgets::progress(ui, p, "land_objects", usage.fraction(), width, "", tint))
                        .response;
                    let percent = aurora_i18n::number_text(&format!("{:.0} %", usage.fraction() * 100.0));
                    gauge.on_hover_text(if over > 0 {
                        aurora_i18n::tr!("ui-land-mod-objects-over-capacity", count = over as i64)
                    } else {
                        aurora_i18n::tr!("ui-land-mod-objects-capacity-used", percent = percent)
                    });
                }
            });
        });
    });
}

/// "No parcel selected." (no_selection_text) while waiting.
fn no_selection(ui: &mut egui::Ui, p: &Palette) {
    ui.add_space(8.0);
    ui.label(
        RichText::new(aurora_i18n::tr!("common-no-parcel-selected"))
            .size(12.0)
            .color(p.muted),
    );
}

/// The label of a row, in the left column.
fn key(ui: &mut egui::Ui, p: &Palette, text: &str) {
    fixed(ui, KEY_W, |ui| {
        ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.muted)).truncate());
    });
}

/// A cell of a fixed width in a row (allocate_ui_with_layout alone
/// shrinks to its content).
fn fixed<R>(ui: &mut egui::Ui, width: f32, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(Vec2::new(width, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(width);
        body(ui)
    })
    .inner
}

/// A row: label then content.
fn row<R>(ui: &mut egui::Ui, p: &Palette, label: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        key(ui, p, label);
        body(ui)
    })
    .inner
}

fn text(ui: &mut egui::Ui, p: &Palette, s: impl Into<String>) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(s.into()).size(12.0).color(p.ink)).wrap())
}

fn dim(ui: &mut egui::Ui, p: &Palette, s: impl Into<String>) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(s.into()).size(12.0).color(p.muted)).wrap())
}

/// A resident's name that opens the profile (LLSLURL "agent ... inspect").
fn agent_link(ui: &mut egui::Ui, p: &Palette, world: &mut World, id: Uuid) {
    world.social.want_name(id);
    let name = world.social.name_in(crate::world::names::NameScope::Roster, &id);
    if ui
        .add(egui::Label::new(RichText::new(name).size(12.0).color(p.violet_light)).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(aurora_i18n::tr!("common-view-profile"))
        .clicked()
    {
        super::profile::request_open_in(ui.ctx(), crate::world::names::NameScope::Roster, id);
    }
}

/// A group, by its name or by `label`, that opens its profile (LLSLURL
/// "group ... inspect").
fn group_link(ui: &mut egui::Ui, p: &Palette, id: Uuid, label: &str) {
    if ui
        .add(egui::Label::new(RichText::new(label).size(12.0).color(p.violet_light)).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(aurora_i18n::tr!("ui-group-profile-view"))
        .clicked()
    {
        super::group_profile::request_open(ui.ctx(), id);
    }
}

/// The name of an experience's creator, its lookup asked once when unknown
/// ("…" meanwhile). None for a missing owner.
///
/// The experience's `agent_id` is the resident the grid names as its
/// creator; Firestorm shows it as the picker's owner column
/// (LLPanelExperiencePicker::filterContent / name_callback,
/// indra/newview/llpanelexperiencepicker.cpp).
pub(crate) fn creator_name(world: &mut World, owner: Uuid) -> Option<String> {
    if owner.is_nil() {
        return None;
    }
    world.social.want_name(owner);
    Some(world.social.display_name_in(crate::world::names::NameScope::Roster, &owner))
}

/// A flat button, greyed when `enabled` is false.
fn button(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| widgets::flat_button(ui, p, label)).inner
}

/// A small Tabler icon button (refresh, +, −, copy).
fn icon_button(ui: &mut egui::Ui, p: &Palette, icon: &str, enabled: bool) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(22.0), sense);
    let fill = if enabled && r.hovered() {
        p.raised.gamma_multiply(1.3)
    } else {
        p.raised
    };
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
    if let Some(t) = super::icons::global(icon) {
        ui.painter().image(
            t.id(),
            rect.shrink(4.0),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            if enabled { p.ink } else { p.muted_dim },
        );
    }
    r
}

/// A checkbox that reports a click (the value is the parcel's, not kept).
fn check(ui: &mut egui::Ui, p: &Palette, enabled: bool, mut value: bool, label: &str) -> (egui::Response, bool) {
    let label = RichText::new(label).size(12.0);
    let r = ui
        .add_enabled_ui(enabled, |ui| super::widgets::checkbox(ui, p, &mut value, label))
        .inner;
    (r, value)
}

/// Region type in French (LLViewerRegion::getLocalizedSimProductName).
pub(crate) fn product_name(product: &str) -> String {
    match product {
        "Estate / Full Region" => aurora_i18n::tr!("ui-land-mod-estate-full-region"),
        "Estate / Homestead" => aurora_i18n::tr!("extra-estate-homestead"),
        "Mainland / Homestead" => aurora_i18n::tr!("extra-mainland-homestead"),
        "Mainland / Full Region" => aurora_i18n::tr!("ui-land-mod-mainland-full-region"),
        "Linden Homes / Full Region" => aurora_i18n::tr!("ui-land-mod-linden-homes-full-region"),
        other => other,
    }
    .to_owned()
}

/// Maturity badge and name (insert_maturity_into_textbox).
fn maturity(ui: &mut egui::Ui, p: &Palette, v: &View) {
    let name = v.region.as_ref().map_or("", |r| super::bars::maturity_name(r.sim_access));
    widgets::maturity_badge(ui, p, name, 14.0);
    text(ui, p, name);
}

/// Seconds since the epoch in SLT (US Pacific time with its daylight saving
/// rule, like the bars' clock): (year, month, day, weekday 0 = Sunday, hour,
/// minute, second).
pub(crate) fn slt_parts(secs: i64) -> (i64, usize, i64, usize, i64, i64, i64) {
    parts_at(secs, crate::world::chat_log::format::pacific_offset_hours(secs) * 3600)
}

/// The same parts at `offset` seconds from UTC (`clock::offset` of a zone).
pub(crate) fn parts_at(secs: i64, offset: i64) -> (i64, usize, i64, usize, i64, i64, i64) {
    let t = secs + offset;
    let days = t.div_euclid(86400);
    let tod = t.rem_euclid(86400);
    let (y, m, d) = aurora_net::profile::civil_from_days(days);
    // 1970-01-01 was a Thursday
    let wday = (days + 4).rem_euclid(7) as usize;
    (y, m as usize, i64::from(d), wday, tod / 3600, (tod / 60) % 60, tod % 60)
}

pub(crate) fn weekdays() -> [&'static str; 7] {
    [
        aurora_i18n::tr!("extra-sun"),
        aurora_i18n::tr!("extra-mon"),
        aurora_i18n::tr!("extra-tue"),
        aurora_i18n::tr!("extra-wed"),
        aurora_i18n::tr!("extra-thu"),
        aurora_i18n::tr!("extra-fri"),
        aurora_i18n::tr!("extra-sat"),
    ]
}
pub(crate) fn months() -> [&'static str; 12] {
    [
        aurora_i18n::tr!("extra-jan"),
        aurora_i18n::tr!("ui-land-mod-feb"),
        aurora_i18n::tr!("extra-mar"),
        aurora_i18n::tr!("extra-apr"),
        aurora_i18n::tr!("extra-may"),
        aurora_i18n::tr!("extra-jun"),
        aurora_i18n::tr!("extra-jul"),
        aurora_i18n::tr!("ui-land-mod-aug"),
        aurora_i18n::tr!("extra-sep"),
        aurora_i18n::tr!("extra-oct"),
        aurora_i18n::tr!("extra-nov"),
        aurora_i18n::tr!("ui-land-mod-dec"),
    ]
}

/// A short date in the language's order: "14 Oct" (Japanese "10月14日"),
/// with the year when one is given. `month` counts from 1.
pub(crate) fn day_month(year: Option<i64>, month: usize, day: i64) -> String {
    let month = months()[month.clamp(1, 12) - 1];
    match year {
        Some(year) => aurora_i18n::tr!("date-day-month-year", day = day.to_string(), month = month, year = year.to_string()),
        None => aurora_i18n::tr!("date-day-month", day = day.to_string(), month = month),
    }
}

/// time_stamp_template of the French skin: "Sat 18 Jun 2022 11:19:10".
fn claim_date(secs: i64) -> String {
    let (y, m, d, w, h, mi, s) = slt_parts(secs);
    aurora_i18n::tr!(
        "land-claim-date",
        weekday = weekdays()[w],
        day = d.to_string(),
        month = months()[m - 1],
        year = y.to_string(),
        time = format!("{h:02}:{mi:02}:{s:02}")
    )
}

/// process_covenant_reply with the French LTime strings:
/// "Wed Jun 05 21:18:48 2024".
pub(crate) fn covenant_date(secs: i64) -> String {
    let (y, m, d, w, h, mi, s) = slt_parts(secs);
    aurora_i18n::tr!(
        "land-covenant-date",
        weekday = weekdays()[w],
        day = format!("{d:02}"),
        month = months()[m - 1],
        year = y.to_string(),
        time = format!("{h:02}:{mi:02}:{s:02}")
    )
}

/// LLResMgr::getMonetaryString with the selected thousands separator.
fn money(v: i32) -> String {
    aurora_i18n::integer(i64::from(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAND_HANDLE: RegionHandle = 7;

    fn selected_world() -> World {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        world.land.select_at(LAND_HANDLE, glam::Vec3::ZERO, (256.0, 256.0));
        let parcel = Arc::new(ParcelInfo {
            local_id: 3,
            name: "Old name".into(),
            owner_id: world.agent_id,
            status: aurora_net::land::OS_LEASED,
            ..Default::default()
        });
        world.land.apply(
            aurora_net::land::LandEvent::Selected {
                handle: LAND_HANDLE,
                info: parcel,
                result: aurora_net::land::PARCEL_RESULT_SUCCESS,
            },
            &crate::world::land::SelectionContext {
                agent_region: Some(LAND_HANDLE),
                region_id: Uuid::nil(),
            },
        );
        world.land.take_commands();
        world
    }

    fn type_name(ctx: &egui::Context, draft: &mut Draft) {
        let (responses, _) = name_frame(ctx, draft, "Old name", vec![], true);
        ctx.memory_mut(|m| m.request_focus(responses[0].id));
        name_frame(ctx, draft, "Old name", vec![], true);
        assert!(draft.editing.is_some());
        // Model the edited field's value after the user's text entry. The
        // next frame changes context before that response can report focus loss.
        draft.text = "New name".into();
        assert_eq!(draft.text, "New name");
    }

    fn sync_name_target(ui: &mut LandUi, world: &World) {
        let parcel = world.land.sel.as_ref().and_then(|sel| sel.parcel.as_deref());
        ui.sync_name_target(LAND_HANDLE, parcel);
    }

    fn name_frame(
        ctx: &egui::Context,
        draft: &mut Draft,
        server: &str,
        events: Vec<egui::Event>,
        editable: bool,
    ) -> (Vec<egui::Response>, Vec<String>) {
        let mut responses = Vec::new();
        let mut commits = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            },
            |ui| {
                draft.sync(server);
                for location in ["header", "manage"] {
                    ui.push_id(location, |ui| {
                        let r = parcel_name_field(ui, editable, draft, 300.0);
                        if let Some(name) = draft.after(&r) {
                            commits.push(name);
                        }
                        responses.push(r);
                    });
                }
            },
        );
        output.textures_delta.clear();
        (responses, commits)
    }

    #[test]
    fn parcel_rename_limits_typed_ascii_to_63_characters() {
        for field in 0..2 {
            let ctx = egui::Context::default();
            let mut draft = Draft::default();
            let (responses, _) = name_frame(&ctx, &mut draft, "", vec![], true);
            ctx.memory_mut(|m| m.request_focus(responses[field].id));
            name_frame(&ctx, &mut draft, "", vec![egui::Event::Text("a".repeat(70))], true);
            assert_eq!(draft.text, "a".repeat(63));
        }
    }

    #[test]
    fn parcel_rename_shared_editors_keep_focus_and_commit_once() {
        for field in 0..2 {
            let ctx = egui::Context::default();
            let mut draft = Draft::default();
            let (responses, _) = name_frame(&ctx, &mut draft, "", vec![], true);
            ctx.memory_mut(|m| m.request_focus(responses[field].id));
            name_frame(&ctx, &mut draft, "", vec![egui::Event::Text("New".into())], true);
            assert_eq!(draft.editing, Some(responses[field].id));
            // A simulator refresh while either copy is focused cannot erase typing.
            name_frame(&ctx, &mut draft, "Old name", vec![egui::Event::Text(" name".into())], true);
            assert_eq!(draft.text, "New name");
            let (_, commits) = name_frame(
                &ctx,
                &mut draft,
                "Old name",
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                true,
            );
            assert_eq!(commits, ["New name"]);
            assert_eq!(draft.text, "New name");
            assert!(draft.editing.is_none());
            let (_, commits) = name_frame(&ctx, &mut draft, "New name", vec![], true);
            assert!(commits.is_empty());
            assert_eq!(draft.text, "New name");
        }
    }

    #[test]
    fn parcel_rename_commits_before_page_or_visitor_preview_changes() {
        for (page, visitor) in [(Page::Manage, false), (Page::Overview, true)] {
            let ctx = egui::Context::default();
            let mut ui = LandUi::default();
            let mut world = selected_world();
            sync_name_target(&mut ui, &world);
            type_name(&ctx, &mut ui.name);

            ui.page = page;
            ui.view_as = visitor.then_some(aurora::Preview::Visitor);
            ui.commit_name_for_transition(Page::Overview, None, &mut world);

            assert_eq!(
                world.land.sel.as_ref().and_then(|s| s.parcel.as_ref()).map(|p| p.name.as_str()),
                Some("New name")
            );
            assert!(world.land.take_commands().iter().any(|cmd| matches!(
                cmd,
                aurora_net::NetCommand::Land(aurora_net::land::LandCommand::Update { update, .. }) if update.name == "New name"
            )));
        }
    }

    #[test]
    fn parcel_rename_commits_when_the_about_land_window_closes() {
        let ctx = egui::Context::default();
        let mut ui = LandUi::default();
        let mut world = selected_world();
        sync_name_target(&mut ui, &world);
        type_name(&ctx, &mut ui.name);

        ui.commit_name(&mut world);
        assert_eq!(
            world.land.sel.as_ref().and_then(|s| s.parcel.as_ref()).map(|p| p.name.as_str()),
            Some("New name")
        );
        assert!(world.land.take_commands().iter().any(|cmd| matches!(
            cmd,
            aurora_net::NetCommand::Land(aurora_net::land::LandCommand::Update { update, .. }) if update.name == "New name"
        )));
    }

    #[test]
    fn parcel_rename_draft_never_moves_to_a_new_selection() {
        let ctx = egui::Context::default();
        let mut ui = LandUi::default();
        let mut world = selected_world();
        sync_name_target(&mut ui, &world);
        type_name(&ctx, &mut ui.name);

        world.land.apply(
            aurora_net::land::LandEvent::Selected {
                handle: LAND_HANDLE,
                info: Arc::new(ParcelInfo {
                    local_id: 4,
                    name: "Another parcel".into(),
                    owner_id: world.agent_id,
                    ..Default::default()
                }),
                result: aurora_net::land::PARCEL_RESULT_SUCCESS,
            },
            &crate::world::land::SelectionContext {
                agent_region: Some(LAND_HANDLE),
                region_id: Uuid::nil(),
            },
        );
        ui.commit_name(&mut world);

        assert_eq!(ui.name.text, "Another parcel");
        assert_eq!(
            world.land.sel.as_ref().and_then(|s| s.parcel.as_ref()).map(|p| p.name.as_str()),
            Some("Another parcel")
        );
        assert!(
            !world
                .land
                .take_commands()
                .iter()
                .any(|cmd| matches!(cmd, aurora_net::NetCommand::Land(aurora_net::land::LandCommand::Update { .. })))
        );
    }

    #[test]
    fn parcel_rename_without_identity_power_cannot_change_the_name() {
        let ctx = egui::Context::default();
        let mut draft = Draft::default();
        let (responses, _) = name_frame(&ctx, &mut draft, "Original", vec![], false);
        ctx.memory_mut(|m| m.request_focus(responses[0].id));
        let (_, commits) = name_frame(&ctx, &mut draft, "Original", vec![egui::Event::Text("Replacement".into())], false);
        assert_eq!(draft.text, "Original");
        assert!(commits.is_empty());
    }

    #[test]
    fn dates_like_the_french_skin() {
        // 2022-06-18 18:19:10 UTC = 11:19:10 PDT, a Saturday
        assert_eq!(
            claim_date(1_655_576_350),
            match aurora_i18n::language() {
                "fr" => "sam. 18 juin 2022 11:19:10".to_owned(),
                "ja" => "2022年6月18日（土）11:19:10".to_owned(),
                english if english.starts_with("en") => "Sat 18 Jun 2022 11:19:10".to_owned(),
                _ => aurora_i18n::tr!(
                    "land-claim-date",
                    weekday = aurora_i18n::tr!("extra-sat"),
                    day = "18",
                    month = aurora_i18n::tr!("extra-jun"),
                    year = "2022",
                    time = "11:19:10"
                ),
            }
        );
        // 2024-06-06 04:18:48 UTC = Wed 5 June 21:18:48 PDT
        assert_eq!(
            covenant_date(1_717_647_528),
            match aurora_i18n::language() {
                "fr" => "mer. juin 05 21:18:48 2024".to_owned(),
                "ja" => "2024年6月05日（水）21:18:48".to_owned(),
                english if english.starts_with("en") => "Wed Jun 05 21:18:48 2024".to_owned(),
                _ => aurora_i18n::tr!(
                    "land-covenant-date",
                    weekday = aurora_i18n::tr!("extra-wed"),
                    day = "05",
                    month = aurora_i18n::tr!("extra-jun"),
                    year = "2024",
                    time = "21:18:48"
                ),
            }
        );
    }

    #[test]
    fn slt_follows_the_2026_daylight_saving_switches() {
        // 2026-03-08 10:00 UTC: 2:00 PST becomes 3:00 PDT, a Sunday
        let spring = 1_772_964_000;
        assert_eq!(slt_parts(spring - 1), (2026, 3, 8, 0, 1, 59, 59));
        assert_eq!(slt_parts(spring), (2026, 3, 8, 0, 3, 0, 0));
        // 2026-11-01 09:00 UTC: 2:00 PDT becomes 1:00 PST
        let fall = 1_793_523_600;
        assert_eq!(slt_parts(fall - 1), (2026, 11, 1, 0, 1, 59, 59));
        assert_eq!(slt_parts(fall), (2026, 11, 1, 0, 1, 0, 0));
        // the weeks the day-of-year approximation got wrong: 2026-03-01
        // 20:00 UTC is still PST, 2026-10-26 19:00 UTC still PDT
        assert_eq!(slt_parts(1_772_395_200).4, 12);
        assert_eq!(slt_parts(1_793_041_200), (2026, 10, 26, 1, 12, 0, 0));
    }

    #[test]
    fn demo_tabs_are_found_by_key_whatever_the_language() {
        let mut ui = LandUi::default();
        for (name, tab) in [
            ("covenant", Tab::Covenant),
            ("Objects", Tab::Objects),
            ("environment", Tab::Environment),
            ("4", Tab::Media),
        ] {
            ui.set_tab(name);
            assert_eq!(ui.tab, tab, "{name}");
        }
        // an unknown name keeps the current tab
        ui.set_tab("nowhere");
        assert_eq!(ui.tab, Tab::Media);
    }

    #[test]
    fn money_groups_thousands() {
        let mark = match aurora_i18n::language() {
            "fr" => "\u{a0}",
            "ja" => ",",
            english if english.starts_with("en") => ",",
            _ => aurora_i18n::tr!("number-thousands-separator"),
        };
        assert_eq!(money(88000), ["88", "000"].join(mark));
        assert_eq!(money(500), "500");
        assert_eq!(money(1_234_567), ["1", "234", "567"].join(mark));
    }

    #[test]
    fn product_names_in_french() {
        assert_eq!(
            product_name("Mainland / Full Region"),
            aurora_i18n::tr!("ui-land-mod-mainland-full-region")
        );
        assert_eq!(product_name("Estate / Openspace"), "Estate / Openspace");
    }
}
