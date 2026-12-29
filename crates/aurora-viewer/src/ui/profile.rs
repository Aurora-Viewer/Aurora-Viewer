// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llagentpicksinfo.cpp, newview/llavataractions.cpp,
//   newview/llavataractions.h,
//   llmessage/llavatarname.cpp, llmessage/llavatarname.h,
//   newview/llavatarpropertiesprocessor.h,
//   llmessage/llcachename.cpp, llmessage/llcachename.h, llui/llfloater.cpp,
//   llui/llfloater.h, newview/llfloaterprofile.cpp,
//   newview/llfloaterprofile.h, newview/llfloaterprofiletexture.cpp,
//   newview/llfloaterprofiletexture.h, newview/llfloaterworldmap.cpp,
//   newview/llfloaterworldmap.h, newview/llpanelplaceinfo.cpp,
//   newview/llpanelprofile.cpp,
//   newview/llpanelprofile.h, newview/llpanelprofileclassifieds.cpp,
//   newview/llpanelprofilepicks.cpp, newview/llpanelprofilepicks.h,
//   newview/lltexturectrl.cpp, newview/lltooldraganddrop.cpp,
//   newview/lltooldraganddrop.h, newview/llviewermenu.cpp,
//   llui/lltextbase.cpp, llui/lltexteditor.cpp,
//   llmessage/lltemplatemessagebuilder.cpp
//     Copyright (C) 2009-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Nicky Dasmijn (FS:ND, text paste truncation),
//     PanteraPolnocy (FS:PP, contact sets in profiles) and Ansariel Hiller
//     (FS:Ansariel, pick limit, no new pick under @showloc)
//   [Second Life viewer] newview/skins/default/xui/en/floater_profile.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] newview/skins/default/xui/en/floater_profile.xml,
//   newview/skins/default/xui/en/menu_fs_profile_image_actions.xml,
//   newview/skins/default/xui/en/menu_fs_profile_name_field.xml,
//   newview/skins/default/xui/en/menu_fs_profile_overflow.xml,
//   newview/skins/default/xui/en/menu_profile_other.xml,
//   newview/skins/default/xui/en/menu_profile_self.xml,
//   newview/skins/default/xui/en/notifications.xml,
//   newview/skins/default/xui/en/panel_profile_classified.xml,
//   newview/skins/default/xui/en/panel_profile_firstlife.xml,
//   newview/skins/default/xui/en/panel_profile_notes.xml,
//   newview/skins/default/xui/en/panel_profile_pick.xml,
//   newview/skins/default/xui/en/panel_profile_picks.xml,
//   newview/skins/default/xui/en/panel_profile_secondlife.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Avatar profile windows, one per avatar, laid out like Firestorm's
//! LLFloaterProfile (`newview/llfloaterprofile.cpp`, `llpanelprofile.cpp`,
//! `llpanelprofilepicks.cpp`, `llpanelprofileclassifieds.cpp`,
//! `floater_profile.xml`, `panel_profile_*.xml`, originally LGPL 2.1):
//! "Second Life" (name, key, status, picture, birth date, account, partner,
//! about, groups, actions), "Feed" (the my.secondlife.com feed in a
//! browser), "Picks", "Classifieds", "Real life" and
//! "Notes". Our own profile can be edited (texts, pictures, picks, show in
//! search, full birth date); notes can be written on anyone.
//!
//! This is the classic window (Preferences › Aurora › Profiles); the
//! default one is drawn by `aurora`, on the same state, data and actions.

mod aurora;

pub use aurora::banner_image;

use super::menu;
use super::texture_library::texture_view::{self, ImageView};
use super::texture_picker::TexturePicker;
use super::web_view::WebView;
use super::widgets::{self, Floater, flat_button};
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::NameScope;
use crate::world::profiles::{self, Online};
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::profile::location_text;
use aurora_net::{AvatarProfile, NetCommand, ParcelSummary, PickInfo};
use egui::{Color32, RichText, Vec2};
use glam::DVec3;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Ask to open a profile from anywhere in the interface (names and agent
/// links in text); the app reads it once per frame (LLAgentHandler).
pub fn request_open(ctx: &egui::Context, id: Uuid) {
    request_open_in(ctx, NameScope::World, id);
}

/// `request_open` from a place that shows names in `scope` (a conversation
/// names its people whoever is around: `ProfileUi::open_in`).
pub fn request_open_in(ctx: &egui::Context, scope: NameScope, id: Uuid) {
    // only the two places that name people in a text matter here; any other
    // scope asks as the world does, the stricter one
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("aurora_open_profile"), (scope == NameScope::Roster, id)));
}

#[cfg(test)]
pub fn take_open_request(ctx: &egui::Context) -> Option<Uuid> {
    take_open_request_in(ctx).map(|(_, id)| id)
}

pub fn take_open_request_in(ctx: &egui::Context) -> Option<(NameScope, Uuid)> {
    ctx.data_mut(|d| d.remove_temp::<(bool, Uuid)>(egui::Id::unique("aurora_open_profile")))
        .map(|(roster, id)| (if roster { NameScope::Roster } else { NameScope::World }, id))
}

/// A pick to start from a place other than ours (LLPickData as
/// LLPanelPlaceInfo::createPick fills it, indra/newview/llpanelplaceinfo.cpp).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewPick {
    pub name: String,
    pub desc: String,
    parcel: Uuid,
    parcel_name: String,
    region: String,
    snapshot: Uuid,
    pos: DVec3,
}

impl NewPick {
    /// The parcel's name (the region's when it has none), description and
    /// snapshot, at `pos`.
    pub fn of_parcel(d: &ParcelSummary, pos: DVec3) -> Self {
        Self {
            name: if d.name.is_empty() { &d.sim_name } else { &d.name }.clone(),
            desc: d.desc.clone(),
            parcel: d.id,
            parcel_name: d.name.clone(),
            region: d.sim_name.clone(),
            snapshot: d.snapshot,
            pos,
        }
    }
}

/// Ask for our profile on its Picks tab with this pick started, unsaved
/// ("Create pick" of the places); the app reads it once per frame.
pub fn request_new_pick(ctx: &egui::Context, pick: NewPick) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("aurora_new_pick"), pick));
}

pub fn take_new_pick_request(ctx: &egui::Context) -> Option<NewPick> {
    ctx.data_mut(|d| d.remove_temp(egui::Id::unique("aurora_new_pick")))
}

/// "Create pick" can be used: our picks are known and below the limit of the
/// account (LLAgentPicksInfo::isPickLimitReached,
/// indra/newview/llagentpicksinfo.cpp, which counts as full until the server
/// answered), and not under RLVa's @showloc, which also turns New off on the
/// Picks tab (LLPanelProfilePicks::canAddNewPick, FIRE-15556).
pub fn can_create_pick(world: &World) -> bool {
    !world.rlva.has("showloc")
        && world
            .profiles
            .get(&world.agent_id)
            .is_some_and(|pr| pr.picks.len() < picks_limit(world))
}

pub enum ProfileAction {
    Im(Uuid),
    OfferTeleport(Uuid),
    ToggleBlock(Uuid),
    /// Save fields (`World::save_profile`).
    Save {
        target: Uuid,
        data: Llsd,
    },
    /// Requests and changes of picks, classifieds, parcels, friend rights
    /// (`World::profile_command` keeps the local copy in step).
    Net(NetCommand),
    /// Our display name (the button next to our name).
    DisplayName,
    /// Tell the user.
    Notice(&'static str),
    /// The right to modify our objects, granted or revoked once confirmed
    /// (the rights bar of the Aurora window).
    ModifyRights {
        friend: Uuid,
        rights: i32,
        grant: bool,
    },
    /// Chat of one of our groups (double-click in the group list).
    GroupChat(Uuid),
    /// "Invite to group" (LLAvatarActions::inviteToGroup,
    /// indra/newview/llavataractions.cpp): group picker then invitation.
    InviteToGroup(Uuid),
    /// Picks and classifieds: "Show on map" / "Teleport"
    /// (LLFloaterWorldMap::trackLocation, gAgent.teleportViaLocation).
    ShowOnMap(DVec3),
    Teleport(DVec3),
    /// Inventory dropped on the window: the Share confirmation, then the
    /// give (`give_drop`).
    Give {
        to: Uuid,
        items: Vec<Uuid>,
    },
    /// "Share": the inventory in front, to drag from onto the window
    /// (LLAvatarActions::share, which also opens a conversation to drop
    /// on; the profile takes the drop itself).
    Share(Uuid),
}

/// What the "Feed" browser needs from the app.
pub struct WebContext<'a> {
    pub paths: Option<&'a aurora_media::PluginPaths>,
    pub browser: &'a aurora_media::BrowserSettings,
    pub cookie: Option<&'a aurora_media::Cookie>,
    /// Grid's web profile address ("https://my.secondlife.com/"), None
    /// when the grid has none.
    pub profile_base: Option<&'a str>,
}

const TAB_SL: usize = 0;
const TAB_FEED: usize = 1;
const TAB_PICKS: usize = 2;
const TAB_CLASSIFIEDS: usize = 3;
const TAB_RL: usize = 4;
const TAB_NOTES: usize = 5;
/// The classic window's pick: its description's least height (the
/// fixed one it had), and what the rows under it are taken to need before
/// they are first measured (#4986).
const PICK_DESC_MIN_H: f32 = 80.0;
const PICK_BELOW_GUESS: f32 = 110.0;

/// Left column of the labels ("Name:", "Key:", "Info:"...), right-aligned.
const LABEL_W: f32 = 60.0;

/// A text being edited against the value the server has.
#[derive(Default)]
struct Edit {
    text: String,
    base: String,
}

impl Edit {
    fn dirty(&self) -> bool {
        self.text != self.base
    }

    /// Follow the server value while the user has not changed it.
    fn sync(&mut self, server: &str) {
        if !self.dirty() && self.base != server {
            self.base = server.to_owned();
            self.text = server.to_owned();
        }
    }
}

/// The pick shown on our own profile, as edited (LLPanelProfilePick).
#[derive(Clone, Default, PartialEq)]
struct PickEdit {
    /// Nil for a pick being created.
    id: Uuid,
    parcel: Uuid,
    name: String,
    desc: String,
    snapshot: Uuid,
    pos: DVec3,
    /// Location text while it is not saved (location_notice).
    location: Option<String>,
}

/// One of our classifieds as edited (LLPanelProfileClassified's edit panel).
#[derive(Clone, Default, PartialEq)]
struct ClassifiedEdit {
    /// Nil for a classified being created.
    id: Uuid,
    name: String,
    desc: String,
    snapshot: Uuid,
    category: u32,
    mature: bool,
    auto_renew: bool,
    pos: DVec3,
    parcel: Uuid,
    sim_name: String,
    parcel_name: String,
    /// Location text while it is not saved (location_notice).
    location: Option<String>,
    /// What it cost (an edit sends it back unchanged).
    price: i32,
}

/// A new classified waiting for the price to pay (LLPublishClassifiedFloater).
#[derive(Clone, Default, PartialEq)]
struct Publish {
    price: String,
    /// MinClassifiedPrice / ClassifiedInsufficientFunds, shown in the strip.
    error: Option<String>,
}

struct Window {
    id: Uuid,
    /// Where the profile was asked from, for RLVa's `@shownames`: opened
    /// from a list of people known besides the world (`NameScope::Roster`)
    /// it names its resident as that list does, the Legacy Viewer's profile
    /// having no test of its own (LLPanelProfileSecondLife); opened from the
    /// world it stays closed to a hidden name.
    scope: NameScope,
    open: bool,
    tab: usize,
    about: Edit,
    fl_about: Edit,
    notes: Edit,
    /// "Info" / "Real life" shown with their links (the eye toggle) on our profile.
    about_preview: bool,
    fl_preview: bool,
    /// Closing with unsaved changes (ProfileUnsavedChanges).
    confirm_close: bool,
    /// Bring to front on the next frame.
    raise: bool,
    web: WebView,
    pick_sel: Option<Uuid>,
    /// Our pick being edited and its saved state.
    pick_edit: Option<(PickEdit, PickEdit)>,
    /// How many times Save or Cancel ended the edit of a pick: the image
    /// picker opened before belongs to the edit that ended.
    pick_edits_ended: u32,
    classified_sel: Option<Uuid>,
    classifieds_asked: bool,
    /// Pick / classified / parcel details already asked for.
    asked: HashSet<Uuid>,
    /// The pick or classified whose "Delete…" waits for a yes: asked while
    /// that one is shown, never of another.
    confirm_delete: Option<Uuid>,
    /// Rights we grant this friend, being edited (LLFloaterProfilePermissions):
    /// what the friend had when the boxes were filled, and the boxes.
    rights_edit: Option<(i32, i32)>,
    /// Height under "Info" in the "Second Life" tab (previous frame).
    bottom_h: f32,
    /// Our own profile edited in place (the Aurora window).
    editing: bool,
    /// The selected profile picture shown at full resolution.
    photo: Option<PhotoPreview>,
    /// A texture held over our own picture: the asset and whether its press
    /// was seen (the inventory can clear the payload before the release).
    photo_drop: Option<(Uuid, bool)>,
    /// Our classified being edited and its saved state (the Aurora window).
    classified_edit: Option<(ClassifiedEdit, ClassifiedEdit)>,
    /// The price asked before a new classified is published.
    publish: Option<Publish>,
    /// Classifieds whose details, statistics and profile click were asked
    /// (LLPanelProfileClassified::onOpen).
    classifieds_opened: HashSet<Uuid>,
    /// The notes were just saved ("Saved" until the next change).
    notes_saved: bool,
    /// Demo captures: our first classified in its form (false) or a new
    /// one at its price (true), once the tab shows.
    demo_classified: Option<bool>,
    /// Open a photo once the demo profile reply arrives.
    demo_photo: Option<(PictureSlot, bool)>,
    /// Demo captures: the classic Picks tab clicks New once it shows.
    demo_new_pick: bool,
    /// A pick asked from a place: it starts once our picks are known and no
    /// other one is left unsaved. With when it was asked.
    new_pick: Option<(NewPick, std::time::Instant)>,
    /// The pick this window last sent, and when: its confirmation is waited
    /// for `PICK_CONFIRM_WAIT` before the notice says it is not confirmed.
    pick_saved_at: Option<(Uuid, std::time::Instant)>,
}

/// The longest pick name and description sent, in bytes of UTF-8: the name
/// fills `PickInfoUpdate`'s `Name`, a Variable 1 field (255 bytes, its NUL
/// included), and the description the Legacy Viewer's `pick_desc` text
/// editor's `max_length="1023"`, a byte limit (`mMaxTextByteLength`,
/// panel_profile_pick.xml, lltextbase.cpp). Counted in characters, a
/// text of styled letters (4 bytes each) could pass what the simulator
/// keeps: the likely cause of #4916, where such a pick was never confirmed.
pub(super) const PICK_NAME_MAX_BYTES: usize = 254;
pub(super) const PICK_DESC_MAX_BYTES: usize = 1023;

/// How long a saved pick's parcel is waited for before the notice says it
/// was not confirmed (the simulator answers a stored pick within a second
/// or two). `PickInfoUpdate` has no reply of its own: this is a timeout, not
/// a refusal the simulator reports.
const PICK_CONFIRM_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// A pick asked from a place waits this long for the profile being reloaded,
/// then starts on what is known of our picks: a failed request never answers.
const PROFILE_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Cuts `text` to `max` bytes on a character boundary. True when something
/// was cut. The editors limit at insertion ([`ByteLimited`]); this is the
/// last guard of what is sent (`pick_of`).
pub(super) fn fit_utf8(text: &mut String, max: usize) -> bool {
    if text.len() <= max {
        return false;
    }
    text.truncate(utf8_prefix(text, max).len());
    true
}

/// The longest start of `text` within `max` bytes, ending on a character.
fn utf8_prefix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// A text field's buffer limited in bytes of UTF-8 at the insertion, as
/// `LLTextEditor::addChar` (indra/llui/lltexteditor.cpp) refuses a keystroke
/// that would pass `mMaxTextByteLength` and a paste is cut to what fits
/// (FIRE-4885, `LLTextEditor::pasteHelper`): the text already there, its
/// end included, is never cut. Typing, pasting, IME and undo all insert
/// through `insert_text`.
pub(super) struct ByteLimited<'a> {
    text: &'a mut String,
    max: usize,
}

impl<'a> ByteLimited<'a> {
    pub(super) fn new(text: &'a mut String, max: usize) -> Self {
        Self { text, max }
    }
}

impl egui::TextBuffer for ByteLimited<'_> {
    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<ByteLimited<'static>>()
    }
    fn is_mutable(&self) -> bool {
        true
    }
    fn as_str(&self) -> &str {
        self.text
    }
    fn insert_text(&mut self, text: &str, at: egui::text::CharIndex) -> usize {
        // (a text already past the limit, from the grid, takes nothing more)
        let room = self.max.saturating_sub(self.text.len());
        self.text.insert_text(utf8_prefix(text, room), at)
    }
    fn delete_char_range(&mut self, range: std::ops::Range<egui::text::CharIndex>) {
        self.text.delete_char_range(range);
    }
}

/// A pick's name and description kept within what the simulator stores.
pub(super) fn fit_pick_text(name: &mut String, desc: &mut String) {
    fit_utf8(name, PICK_NAME_MAX_BYTES);
    fit_utf8(desc, PICK_DESC_MAX_BYTES);
}

enum CloseChoice {
    Save,
    Ignore,
    Cancel,
}

impl Window {
    fn answer_close(&mut self, choice: CloseChoice, balance: Option<i32>, actions: &mut Vec<ProfileAction>) {
        match choice {
            CloseChoice::Save if !save_all(self, balance, actions) => return,
            CloseChoice::Save | CloseChoice::Ignore => self.open = false,
            CloseChoice::Cancel => {}
        }
        self.confirm_close = false;
    }

    /// "Delete…" was pressed on `shown`, and not answered yet.
    fn asks_delete(&self, shown: Option<Uuid>) -> bool {
        shown.is_some() && self.confirm_delete == shown
    }

    fn new(id: Uuid) -> Window {
        Window {
            id,
            scope: NameScope::World,
            open: true,
            tab: TAB_SL,
            about: Edit::default(),
            fl_about: Edit::default(),
            notes: Edit::default(),
            about_preview: false,
            fl_preview: false,
            confirm_close: false,
            raise: true,
            web: WebView::default(),
            pick_sel: None,
            pick_edit: None,
            pick_edits_ended: 0,
            classified_sel: None,
            classifieds_asked: false,
            asked: HashSet::new(),
            confirm_delete: None,
            rights_edit: None,
            bottom_h: 200.0,
            editing: false,
            photo: None,
            photo_drop: None,
            classified_edit: None,
            publish: None,
            classifieds_opened: HashSet::new(),
            notes_saved: false,
            demo_classified: None,
            demo_photo: None,
            demo_new_pick: false,
            new_pick: None,
            pick_saved_at: None,
        }
    }

    /// LLPanelProfilePicks::createPick once the tab can take it: the pick
    /// opens for editing, and only its Save sends it. False when it could not
    /// start: the limit or @showloc came meanwhile, or our profile never did.
    fn start_asked_pick(&mut self, world: &World, classic: bool, now: std::time::Instant) -> bool {
        let Some(asked) = self.new_pick.as_ref().map(|(_, at)| *at).filter(|_| self.id == world.agent_id) else {
            return true;
        };
        if !self.open {
            self.new_pick = None;
            return true;
        }
        let unsaved = self.pick_edit.as_ref().is_some_and(|(edit, base)| edit != base);
        let coming = world.profiles.awaiting(&self.id) || world.profiles.get(&self.id).is_none();
        if unsaved || coming && now.saturating_duration_since(asked) < PROFILE_ANSWER_WAIT {
            return true;
        }
        let Some((pick, _)) = self.new_pick.take().filter(|_| can_create_pick(world)) else {
            return false;
        };
        let location = location_text(
            &[aurora_i18n::tr!("ui-profile-updated-after-saving"), &pick.parcel_name, &pick.region],
            pick.pos,
        );
        let (mut name, mut desc) = (pick.name, pick.desc);
        fit_pick_text(&mut name, &mut desc);
        // Aurora's window edits in place; the classic one always does
        self.editing |= !classic;
        self.pick_edit = Some((
            PickEdit {
                id: Uuid::nil(),
                parcel: pick.parcel,
                name,
                desc,
                snapshot: pick.snapshot,
                pos: pick.pos,
                location: Some(location),
            },
            PickEdit::default(),
        ));
        self.pick_sel = Some(Uuid::nil());
        self.confirm_delete = None;
        true
    }

    /// A new pick or an explicit relocation asks the simulator for the parcel
    /// it chose for those coordinates. A content-only save keeps that parcel.
    fn save_pick(&mut self, actions: &mut Vec<ProfileAction>) -> bool {
        if self.pick_save_waits() {
            return false;
        }
        self.pick_edits_ended += 1;
        let Some((edit, base)) = &mut self.pick_edit else {
            return true;
        };
        if edit == base {
            return true;
        }
        let refresh = edit.id.is_nil() || edit.location.is_some();
        let pick = pick_of(edit);
        let id = pick.id;
        edit.id = id;
        edit.location = None;
        *base = edit.clone();
        self.pick_sel = Some(id);
        self.pick_saved_at = Some((id, std::time::Instant::now()));
        actions.push(ProfileAction::Net(NetCommand::PickUpdate(Box::new(pick))));
        if refresh {
            self.asked.remove(&id);
            self.ask(
                id,
                NetCommand::PickInfoRequest {
                    creator: self.id,
                    pick: id,
                },
                actions,
            );
        }
        true
    }

    /// Cancel: the draft back as the server has the pick, a new pick dropped.
    fn cancel_pick(&mut self) {
        self.pick_edits_ended += 1;
        if self.pick_edit.as_ref().is_some_and(|(e, _)| e.id.is_nil()) {
            self.pick_edit = None;
        } else if let Some((e, base)) = self.pick_edit.as_mut() {
            *e = base.clone();
        }
    }

    /// The selection stays on its pick while `items` lists it, else moves to
    /// the first one: the server's list can leave the selected pick out
    /// (deleted from another viewer). The draft and the delete question were
    /// that pick's and go with it, whether or not the next one's details are
    /// here to replace them.
    fn keep_listed_pick(&mut self, items: &[(Uuid, String)]) {
        let sel = listed_pick_sel(self.pick_sel, items);
        if sel != self.pick_sel {
            // (a question about a classified stays)
            if self.asks_delete(self.pick_sel) {
                self.confirm_delete = None;
            }
            self.pick_sel = sel;
        }
        if self.pick_edit.as_ref().is_some_and(|(e, _)| Some(e.id) != sel) {
            self.pick_edit = None;
        }
    }

    /// The same on every tab and before anything is drawn: the notice, the
    /// close question's Save and the delete question act on the draft too.
    /// The reference viewers rebuild the tab of every pick at each list, with
    /// what was typed (LLPanelProfilePicks::processProperties); here only the
    /// draft of a pick that left the list goes.
    fn follow_pick_list(&mut self, picks: &[(Uuid, String)]) {
        let left = |id: Uuid| !id.is_nil() && !picks.iter().any(|(listed, _)| *listed == id);
        let draft = self.pick_edit.as_ref().map(|(e, _)| e);
        if self.pick_sel.is_some_and(left) || draft.is_some_and(|e| left(e.id)) {
            let items = pick_items(picks, draft.filter(|e| e.id.is_nil()));
            self.keep_listed_pick(&items);
        }
    }

    /// A content edit of a pick whose parcel is not known yet is held, also
    /// once the confirmation timed out: `PickInfoUpdate` with a nil
    /// `ParcelID` makes the simulator take the agent's current parcel (#2016,
    /// #2380). The notice and Retry say so meanwhile (#4916).
    fn pick_save_waits(&self) -> bool {
        self.pick_edit
            .as_ref()
            .is_some_and(|(e, base)| e != base && !e.id.is_nil() && e.location.is_none() && e.parcel.is_nil())
    }

    fn pick_wait_notice(&self, ui: &mut egui::Ui, p: &Palette, world: &World, actions: &mut Vec<ProfileAction>) {
        if self.id != world.agent_id || (self.tab != TAB_PICKS && !self.pick_save_waits()) {
            return;
        }
        let Some(id) = self.pick_edit.as_ref().map(|(e, _)| e.id).or(self.pick_sel) else {
            return;
        };
        let now = std::time::Instant::now();
        let Some(wait) = world.profiles.pick_retry_in(self.id, id, now) else {
            return;
        };
        let state = pick_wait_state(self.pick_saved_at, id, now);
        ui.horizontal_wrapped(|ui| {
            match state {
                PickWait::Saving(left) => {
                    ui.label(aurora_i18n::tr!("ui-profile-pick-saving"));
                    // (shown again when the wait turns into "not confirmed")
                    ui.ctx().request_repaint_after(left);
                }
                PickWait::Unconfirmed => {
                    ui.label(RichText::new(aurora_i18n::tr!("ui-profile-pick-unconfirmed")).color(p.warn));
                }
                PickWait::Location => {
                    ui.label(aurora_i18n::tr!("ui-profile-pick-location-pending"));
                }
            }
            if wait.is_zero() {
                if flat_button(ui, p, aurora_i18n::tr!("script-retry")).clicked() {
                    actions.push(ProfileAction::Net(NetCommand::PickInfoRequest {
                        creator: self.id,
                        pick: id,
                    }));
                }
            } else {
                ui.ctx().request_repaint_after(wait);
            }
        });
    }

    /// Both styles edit a copy of the server's pick. A reply can resolve the
    /// parcel while a name, description or picture is already being edited.
    fn follow_pick(&mut self, info: &PickInfo) {
        if let Some((edit, base)) = &mut self.pick_edit
            && edit.id == info.id
            && edit != base
        {
            // The simulator can also adjust the saved coordinates. A local
            // Set Location remains the draft until Save or Cancel.
            base.pos = info.pos_global;
            base.parcel = info.parcel;
            if edit.location.is_none() {
                edit.pos = info.pos_global;
                edit.parcel = info.parcel;
            }
            return;
        }
        let server = PickEdit {
            id: info.id,
            parcel: info.parcel,
            name: info.name.clone(),
            desc: info.desc.clone(),
            snapshot: info.snapshot,
            pos: info.pos_global,
            location: None,
        };
        if self.pick_edit.as_ref().is_none_or(|(_, base)| *base != server) {
            self.pick_edit = Some((server.clone(), server));
        }
    }

    fn ask(&mut self, id: Uuid, cmd: NetCommand, actions: &mut Vec<ProfileAction>) {
        if !id.is_nil() && self.asked.insert(id) {
            actions.push(ProfileAction::Net(cmd));
        }
    }
}

/// Which picture the texture picker changes.
#[derive(Clone, Copy)]
enum PictureSlot {
    SecondLife,
    FirstLife,
    /// The snapshot of our pick or classified being edited (in the window
    /// of this id).
    Pick(Uuid),
    Classified(Uuid),
}

/// One edit of a pick, up to its Save or Cancel, and the picture it has.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PickedEdit {
    pick: Uuid,
    /// `Window::pick_edits_ended` during this edit.
    ended: u32,
    snapshot: Uuid,
}

struct PhotoPreview {
    slot: PictureSlot,
    asset: Uuid,
    view: ImageView,
}

impl Window {
    fn open_photo(&mut self, slot: PictureSlot, asset: Uuid) {
        if !asset.is_nil() {
            self.photo = Some(PhotoPreview {
                slot,
                asset,
                view: ImageView::default(),
            });
        }
    }
}

#[derive(Default)]
pub struct ProfileUi {
    windows: Vec<Window>,
    /// Profile pictures wanted (by avatar id, like the conversations).
    pub wanted_pics: HashSet<Uuid>,
    /// Other images wanted by asset id (pictures, snapshots).
    pub wanted_images: HashSet<Uuid>,
    picker: TexturePicker,
    picker_slot: Option<PictureSlot>,
    /// The edit of a pick the picker was opened for, with the picture it last
    /// gave it.
    picker_pick: Option<PickedEdit>,
    /// Banners of the Aurora window by profile picture (`banner_image`),
    /// made by the viewer when it decodes the picture.
    pub banners: HashMap<Uuid, egui::TextureHandle>,
}

impl ProfileUi {
    /// Decode the selected photo on the scene workers, just like an inventory
    /// texture preview. UI thumbnails alone cannot supply native pixels.
    pub(crate) fn prepare_photos(&mut self, ctx: &egui::Context, scene: &mut crate::scene::Scene, world: &World) {
        for window in &mut self.windows {
            if let Some((slot, actual)) = window.demo_photo
                && let Some(profile) = world.profiles.get(&window.id)
            {
                let asset = if matches!(slot, PictureSlot::FirstLife) {
                    profile.fl_image
                } else {
                    profile.sl_image
                };
                window.open_photo(slot, asset);
                if let Some(photo) = &mut window.photo {
                    photo.view.display.actual_size = actual;
                }
                window.demo_photo = None;
            }
            let Some(photo) = window.photo.as_mut().filter(|_| window.open) else {
                continue;
            };
            let asset = world.profiles.get(&window.id).map_or(Uuid::nil(), |profile| match photo.slot {
                PictureSlot::FirstLife => profile.fl_image,
                PictureSlot::SecondLife => profile.sl_image,
                PictureSlot::Pick(_) | PictureSlot::Classified(_) => photo.asset,
            });
            if asset.is_nil() {
                window.photo = None;
                continue;
            }
            if asset != photo.asset {
                photo.asset = asset;
                let display = photo.view.display;
                photo.view = ImageView::default();
                photo.view.display = display;
            }
            self.wanted_images.insert(asset);
            let pixels = if photo.view.display.actual_size {
                scene.textures.note_usage_fixed(&asset, 16384.0);
                16384.0
            } else {
                ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("profile_photo_preview", window.id))))
                    .map_or(520.0, |rect| rect.size().max_elem())
                    * ctx.pixels_per_point()
            };
            scene.textures.note_usage_boosted(&asset, pixels);
            photo.view.prepare(ctx, asset, scene);
            if let Some(size) = scene.textures.full_size(&asset) {
                photo.view.dimensions = Some(size);
            }
        }
    }

    /// The browser processes of the profiles' web pages that run.
    pub fn web_process_ids(&self) -> Vec<u32> {
        self.windows.iter().filter_map(|w| w.web.process_id()).collect()
    }

    /// LLAvatarActions::showProfile: one window per avatar, raised if open;
    /// each opening reloads the data (LLPanelProfile::updateData).
    pub fn open(&mut self, world: &mut World, id: Uuid) {
        self.open_in(world, NameScope::World, id);
    }

    /// `open` from a place that shows names in `scope`: nothing opens from
    /// a name that place hides (the Legacy Viewer disables the entry or
    /// links an `rlvanonym` name, RlvActions::canShowName).
    pub fn open_in(&mut self, world: &mut World, scope: NameScope, id: Uuid) {
        if id.is_nil() || !world.rlva_shows_name(scope, id) {
            return;
        }
        world.profiles.refresh(id);
        world.social.want_name(id);
        match self.windows.iter_mut().find(|w| w.id == id) {
            Some(w) => {
                if scope == NameScope::Roster {
                    w.scope = scope;
                }
                w.open = true;
                w.raise = true;
                w.asked.clear();
                w.classifieds_asked = false;
            }
            None => {
                let mut window = Window::new(id);
                window.scope = scope;
                self.windows.push(window);
            }
        }
    }

    /// The residents whose profile is shown, written over `out`: RLVa asks
    /// it for the giver of an inventory offer (`World::rlva_names_giver`).
    /// LLAvatarActions::profileVisible is LLFloater::isShown: a minimized
    /// window does not count, nor one that is not drawn (a resident whose
    /// name the window may not show).
    pub(crate) fn open_residents(&self, ctx: &egui::Context, world: &World, classic: bool, out: &mut std::collections::HashSet<Uuid>) {
        out.clear();
        out.extend(
            self.windows
                .iter()
                .filter(|w| {
                    let win_id = if classic {
                        format!("profile-{}", w.id)
                    } else {
                        aurora::window_id(w.id)
                    };
                    w.open && world.rlva_shows_name(w.scope, w.id) && !widgets::floater_minimized(ctx, &win_id)
                })
                .map(|w| w.id),
        );
    }

    /// The windows open and the place each one names its resident from.
    #[cfg(test)]
    pub(crate) fn opened(&self) -> Vec<(Uuid, NameScope)> {
        self.windows.iter().filter(|w| w.open).map(|w| (w.id, w.scope)).collect()
    }

    /// The toolbar's Profile (Avatar.ToggleMyProfile, llviewermenu.cpp): our
    /// profile opens; a minimized one expands, and a second press closes it
    /// (unsaved edits still ask).
    pub fn toggle_mine(&mut self, ctx: &egui::Context, world: &mut World, classic: bool) {
        let me = world.agent_id;
        let win_id = if classic { format!("profile-{me}") } else { aurora::window_id(me) };
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == me && w.open) {
            if widgets::floater_minimized(ctx, &win_id) {
                widgets::expand_floater(ctx, &win_id);
            } else {
                close_or_confirm(w, false);
                if !w.open {
                    widgets::closed_by_user(ctx, &win_id);
                }
                // unsaved edits: the profile comes forward with its question
                w.raise |= w.confirm_close;
            }
            return;
        }
        self.open(world, me);
    }

    /// Our profile is open (Avatar.IsMyProfileOpen,
    /// LLAvatarActions::myProfileVisible).
    pub fn mine_shown(&self, me: Uuid) -> bool {
        self.windows.iter().any(|w| w.id == me && w.open)
    }

    /// The toolbar's Picks (Avatar.TogglePicks, llviewermenu.cpp): our
    /// profile opens on its Picks tab; a minimized one expands there, and a
    /// second press with Picks shown closes it (unsaved edits still ask).
    pub fn toggle_picks(&mut self, ctx: &egui::Context, world: &mut World, classic: bool) {
        let me = world.agent_id;
        let win_id = if classic { format!("profile-{me}") } else { aurora::window_id(me) };
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == me && w.open) {
            if w.tab == TAB_PICKS && !widgets::floater_minimized(ctx, &win_id) {
                close_or_confirm(w, false);
                if !w.open {
                    widgets::closed_by_user(ctx, &win_id);
                }
                // unsaved edits: the profile comes forward with its question
                w.raise |= w.confirm_close;
            } else {
                w.tab = TAB_PICKS;
                w.raise = true;
            }
            return;
        }
        self.open(world, me);
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == me) {
            w.tab = TAB_PICKS;
        }
    }

    /// LLFloaterProfile::createPick: our profile on its Picks tab, with a new
    /// pick of that place to complete and save.
    pub fn create_pick(&mut self, world: &mut World, pick: NewPick) {
        let me = world.agent_id;
        self.open(world, me);
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == me) {
            w.tab = TAB_PICKS;
            w.new_pick = Some((pick, std::time::Instant::now()));
        }
    }

    /// Our profile on its main tab, raised, where the picture just applied
    /// shows. No reload, unlike `open`: its answer could carry the picture
    /// from before the save, which the Legacy Viewer only asks again once
    /// saved (onCommitProfileImage's callback).
    pub fn open_main(&mut self, world: &mut World) {
        let me = world.agent_id;
        world.profiles.want(me);
        world.social.want_name(me);
        match self.windows.iter_mut().find(|w| w.id == me) {
            Some(w) => {
                w.open = true;
                w.raise = true;
                w.tab = TAB_SL;
            }
            None => self.windows.push(Window::new(me)),
        }
    }

    /// Our profile is open on its Picks tab (Avatar.IsPicksTabOpen,
    /// LLAvatarActions::myPicksTabVisible).
    pub fn picks_shown(&self, me: Uuid) -> bool {
        self.windows.iter().any(|w| w.id == me && w.open && w.tab == TAB_PICKS)
    }

    /// Demo captures of the Aurora window (AURORA_DEMO_PROFILE): `edit` puts
    /// our profile in edit mode, `compact` gives the window the width of
    /// the compact layout, a number shows that tab.
    pub fn demo(&mut self, ctx: &egui::Context, id: Uuid, option: &str) {
        let Some(w) = self.windows.iter_mut().find(|w| w.id == id) else {
            return;
        };
        let classic = option.split(':').any(|part| part == "classic");
        // several at once: "edit:3", "compact:2"
        for option in option.split(':') {
            match option {
                "classic" => {} // selected by the app; keep the chosen tab
                "edit" => w.editing = true,
                "form" => w.demo_classified = Some(false),
                "publish" => w.demo_classified = Some(true),
                "new-pick" => w.demo_new_pick = true,
                "photo" => w.demo_photo = Some((PictureSlot::SecondLife, false)),
                "first-photo" => {
                    w.tab = TAB_RL;
                    w.demo_photo = Some((PictureSlot::FirstLife, false));
                }
                "actual" => {
                    if let Some((_, actual)) = &mut w.demo_photo {
                        *actual = true;
                    }
                }
                "compact" => {
                    let size = Vec2::new(380.0, 640.0);
                    let pos = ctx.content_rect().center() - size * 0.5;
                    widgets::place_floater(ctx, &aurora::window_id(id), pos, size);
                }
                // the narrowest window that keeps the full header (just
                // above `COMPACT_W`; the classic window's least width), where
                // the header's status line has to go under the birth date
                // (#6729)
                "narrow" => {
                    let (win, size) = if classic {
                        (format!("profile-{id}"), Vec2::new(500.0, 650.0))
                    } else {
                        (aurora::window_id(id), Vec2::new(660.0, 640.0))
                    };
                    let pos = ctx.content_rect().center() - size * 0.5;
                    widgets::place_floater(ctx, &win, pos, size);
                }
                // the app opens the other demo residents too (#6658)
                "stack" => {}
                tab => w.tab = tab.parse::<usize>().unwrap_or(TAB_SL).min(TAB_NOTES),
            }
        }
    }

    /// Where the first open profile window stands, either style
    /// (`AURORA_DEMO_GIVE=profile`).
    pub fn demo_window_rect(&self, ctx: &egui::Context) -> Option<egui::Rect> {
        let w = self.windows.iter().find(|w| w.open)?;
        [aurora::window_id(w.id), format!("profile-{}", w.id)]
            .iter()
            .find_map(|id| ctx.memory(|m| m.area_rect(egui::Id::unique(id.as_str()))))
    }

    /// The "Feed" page that has the keyboard, if any.
    pub fn web_has_focus(&self) -> bool {
        self.windows
            .iter()
            .find(|w| w.open && w.tab == TAB_FEED && w.web.focused)
            .is_some_and(|w| w.web.running())
    }

    /// The windows' web pages, for their volume (`App::sync_web_volume`).
    pub fn web_pages(&mut self) -> impl Iterator<Item = &mut WebView> {
        self.windows.iter_mut().map(|w| &mut w.web)
    }

    /// The "Feed" page that has the keyboard, if any.
    pub fn focused_web(&mut self) -> Option<&mut WebView> {
        self.windows
            .iter_mut()
            .find(|w| w.open && w.tab == TAB_FEED && w.web.focused)
            .map(|w| &mut w.web)
            .filter(|web| web.running())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        emoji: &mut super::emoji::Emoji,
        pics: &HashMap<Uuid, egui::TextureHandle>,
        images: &HashMap<Uuid, egui::TextureHandle>,
        world: &mut World,
        want_names: &mut HashSet<Uuid>,
        web: &WebContext,
        classic: bool,
        friend_rights: bool,
    ) -> Vec<ProfileAction> {
        let mut actions = Vec::new();
        let screen = ctx.content_rect();
        let mut pick_picture: Option<(PictureSlot, Uuid)> = None;
        for w in self.windows.iter_mut() {
            if !world.rlva_shows_name(w.scope, w.id) {
                // back where it was once the restriction lifts
                let win_id = if classic {
                    format!("profile-{}", w.id)
                } else {
                    aurora::window_id(w.id)
                };
                widgets::floater_held(ctx, &win_id);
                continue;
            }
            if let Some(pr) = world.profiles.get(&w.id) {
                w.follow_pick_list(&pr.picks);
            }
            // Done and the close confirmation also work from other tabs. Merge
            // the parcel into an existing draft before either style draws its buttons.
            if w.id == world.agent_id
                && w.pick_save_waits()
                && let Some((edit, _)) = &w.pick_edit
                && let Some(info) = world
                    .profiles
                    .picks
                    .get(&edit.id)
                    .filter(|p| p.creator == w.id && !p.parcel.is_nil())
            {
                w.follow_pick(info);
            }
            if !w.start_asked_pick(world, classic, std::time::Instant::now()) {
                actions.push(ProfileAction::Notice(aurora_i18n::tr!("ui-profile-new-pick-not-started")));
            }
            if !classic {
                let profile = world.profiles.get(&w.id);
                if let Some(pr) = profile {
                    w.about.sync(&pr.sl_about);
                    w.fl_about.sync(&pr.fl_about);
                    if let Some(n) = &pr.notes {
                        w.notes.sync(n);
                    }
                }
                if !w.open {
                    continue;
                }
                if std::mem::take(&mut w.raise) {
                    let win_id = aurora::window_id(w.id);
                    widgets::bring_floater_front(ctx, &win_id);
                }
                world.social.avatar_names.want(&w.id);
                let mut env = aurora::Env {
                    p,
                    emoji,
                    pics,
                    images,
                    banners: &self.banners,
                    world,
                    want_names,
                    web,
                    wanted_pics: &mut self.wanted_pics,
                    wanted_images: &mut self.wanted_images,
                    actions: &mut actions,
                    pick_picture: &mut pick_picture,
                    friend_rights,
                };
                let open = aurora::window(ctx, &mut env, w);
                photo_window(ctx, p, world, pics, images, w);
                close_or_confirm(w, open);
                if !w.open {
                    widgets::closed_by_user(ctx, &aurora::window_id(w.id));
                }
                continue;
            }
            let profile = world.profiles.get(&w.id);
            if let Some(pr) = profile {
                w.about.sync(&pr.sl_about);
                w.fl_about.sync(&pr.fl_about);
                if let Some(n) = &pr.notes {
                    w.notes.sync(n);
                }
            }
            if !w.open {
                continue;
            }
            let win_id = format!("profile-{}", w.id);
            if std::mem::take(&mut w.raise) {
                widgets::bring_floater_front(ctx, &win_id);
            }
            let name = world.social.name_in(w.scope, &w.id);
            world.social.avatar_names.want(&w.id);
            // floater_profile.xml: 485 x 510 (480 x 510 at least), centered;
            // each next one a step down and right from the last one shown,
            // the reference viewers' LLFloaterReg cascade (#6658)
            let size = Vec2::new(540.0, 650.0);
            let mut open = true;
            let mut floater = Floater::new(&win_id, name.clone(), screen.center() - size * 0.5, size)
                .cascade(widgets::CascadeGroup::Person { classic: true });
            floater.min_size = Vec2::new(500.0, 580.0);
            let own = w.id == world.agent_id;
            let shown = floater.show(ctx, p, &mut open, |ui| {
                w.pick_wait_notice(ui, p, world, &mut actions);
                if w.confirm_close {
                    unsaved_bar(ui, p, w, world.balance, &mut actions);
                    ui.add_space(4.0);
                }
                let before = w.tab;
                widgets::tabs(
                    ui,
                    p,
                    &mut w.tab,
                    &[
                        (aurora_i18n::tr!("ui-profile-second-life"), true),
                        (aurora_i18n::tr!("ui-profile-feed"), web.profile_base.is_some()),
                        (aurora_i18n::tr!("ui-profile-aurora-tab-picks"), true),
                        (aurora_i18n::tr!("ui-profile-classifieds"), true),
                        (aurora_i18n::tr!("ui-profile-real-life"), true),
                        (aurora_i18n::tr!("common-notes"), true),
                    ],
                );
                if before == TAB_FEED && w.tab != TAB_FEED {
                    w.web.focused = false;
                }
                ui.add_space(6.0);
                let c = TabCtx {
                    p,
                    world,
                    images,
                    own: w.id == world.agent_id,
                };
                // every tab draws in the same rectangle, the window's: its
                // content never changes the window's size
                let body = egui::Rect::from_min_max(ui.cursor().min, ui.max_rect().max);
                ui.allocate_rect(body, egui::Sense::hover());
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(body)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(body.intersect(ui.clip_rect()));
                let ui = &mut child;
                match w.tab {
                    TAB_FEED => feed_tab(ui, &c, w, web),
                    TAB_PICKS => picks_tab(
                        ui,
                        &c,
                        emoji,
                        w,
                        want_names,
                        &mut self.wanted_images,
                        &mut actions,
                        &mut pick_picture,
                    ),
                    // this window has no form of its own: one left unsaved by
                    // the Aurora window is finished in Aurora's, which says
                    // why it could not be saved and asks the price
                    TAB_CLASSIFIEDS if own && classified_waits(w) => {
                        let mut env = aurora::Env {
                            p,
                            emoji,
                            pics,
                            images,
                            banners: &self.banners,
                            world,
                            want_names,
                            web,
                            wanted_pics: &mut self.wanted_pics,
                            wanted_images: &mut self.wanted_images,
                            actions: &mut actions,
                            pick_picture: &mut pick_picture,
                            friend_rights,
                        };
                        crate::ui::scroll_area::ScrollArea::vertical()
                            .id_salt(("classified-waits", w.id))
                            .auto_shrink([false, false])
                            .show(ui, |ui| aurora::tabs::classifieds(ui, &mut env, w, true));
                    }
                    TAB_CLASSIFIEDS => classifieds_tab(ui, &c, emoji, w, want_names, &mut self.wanted_images, &mut actions),
                    TAB_RL => first_life_tab(
                        ui,
                        &c,
                        emoji,
                        w,
                        profile,
                        want_names,
                        &mut self.wanted_images,
                        &mut actions,
                        &mut pick_picture,
                    ),
                    TAB_NOTES => notes_tab(ui, &c, w, profile, &mut actions),
                    _ => second_life_tab(
                        ui,
                        &c,
                        emoji,
                        pics,
                        w,
                        &name,
                        want_names,
                        &mut self.wanted_pics,
                        &mut actions,
                        &mut pick_picture,
                    ),
                }
            });
            if shown.is_some() && !own {
                give_drop(ctx, p, &win_id, &name, w.id, &mut actions);
            }
            if let Some((filled, edited)) = w.rights_edit {
                // fillRightsData: the boxes are filled again when the rights
                // change elsewhere, and the window closes when they are no
                // longer a friend
                w.rights_edit = world.social.friends.get(&w.id).and_then(|friend| {
                    let given = friend.rights_given;
                    let edited = if given == filled { edited } else { given };
                    rights_dialog(ctx, p, w.id, &name, given, edited, &mut actions).map(|edited| (given, edited))
                });
            }
            photo_window(ctx, p, world, pics, images, w);
            close_or_confirm(w, open);
            if !w.open {
                widgets::closed_by_user(ctx, &win_id);
            }
        }
        self.windows.retain(|w| w.open);
        if let Some((slot, current)) = pick_picture {
            self.open_picker(slot, current);
        }
        self.close_stale_picker(ctx);
        if let Some(asset) = self.picker.show_live(ctx, p, world, images) {
            actions.extend(self.picture_chosen(asset, world.agent_id));
        }
        self.wanted_images.extend(self.picker.wanted_images.drain());
        actions
    }

    fn open_picker(&mut self, slot: PictureSlot, current: Uuid) {
        let title = match slot {
            PictureSlot::SecondLife => aurora_i18n::tr!("ui-profile-profile-picture"),
            PictureSlot::FirstLife => aurora_i18n::tr!("ui-profile-rl-picture"),
            PictureSlot::Pick(_) | PictureSlot::Classified(_) => aurora_i18n::tr!("ui-profile-aurora-snapshot"),
        };
        self.picker.open(title, current);
        self.picker_slot = Some(slot);
        self.picker_pick = self.picked_edit();
    }

    /// The picker gave a picture: a snapshot goes into the edit, saved with
    /// it; a profile picture is saved at once.
    fn picture_chosen(&mut self, asset: Uuid, agent: Uuid) -> Option<ProfileAction> {
        match self.picker_slot {
            Some(PictureSlot::Pick(id)) => {
                if let Some((e, _)) = self.windows.iter_mut().find(|w| w.id == id).and_then(|w| w.pick_edit.as_mut()) {
                    e.snapshot = asset;
                }
                self.picker_pick = self.picked_edit();
                None
            }
            Some(PictureSlot::Classified(id)) => {
                if let Some((e, _)) = self
                    .windows
                    .iter_mut()
                    .find(|w| w.id == id)
                    .and_then(|w| w.classified_edit.as_mut())
                {
                    e.snapshot = asset;
                }
                None
            }
            slot => {
                let key = match slot {
                    Some(PictureSlot::FirstLife) => "fl_image_id",
                    _ => "sl_image_id",
                };
                let mut data = Llsd::new_map();
                data.insert(key, asset);
                Some(ProfileAction::Save { target: agent, data })
            }
        }
    }

    /// The edit of a pick that the picker changes, if it changes one.
    fn picked_edit(&self) -> Option<PickedEdit> {
        let Some(PictureSlot::Pick(id)) = self.picker_slot else {
            return None;
        };
        let w = self.windows.iter().find(|w| w.id == id)?;
        w.pick_edit.as_ref().map(|(e, _)| PickedEdit {
            pick: e.id,
            ended: w.pick_edits_ended,
            snapshot: e.snapshot,
        })
    }

    /// In Firestorm each pick has its own picture control (LLTextureCtrl,
    /// indra/newview/lltexturectrl.cpp, in LLPanelProfilePick,
    /// indra/newview/llpanelprofilepicks.cpp), whose picker stays open and
    /// changes that pick only. Our window has one draft for all of them: the
    /// picker closes once the draft is another pick, is gone, has another
    /// picture than the picker's, or its edit ended with Save or Cancel,
    /// rather than change the wrong one (visible difference).
    fn close_stale_picker(&mut self, ctx: &egui::Context) {
        if self.picker.open && matches!(self.picker_slot, Some(PictureSlot::Pick(_))) && self.picked_edit() != self.picker_pick {
            self.picker.close(ctx);
        }
    }
}

/// Shorter than this (a minimized window), the window fades without the hint.
const GIVE_HINT_MIN_H: f32 = 120.0;

/// Inventory dropped on another resident's profile is given to them, after
/// the Share confirmation (LLPanelProfileSecondLife::handleDragAndDrop →
/// LLToolDragAndDrop::handleGiveDragAndDrop). The Legacy Viewer takes it on
/// the Second Life tab only, outside the about text and the group list, and
/// only changes the cursor; here the whole window takes it, on every tab,
/// and fades behind the conversations' hint from the start of the drag
/// (#991). Drawn over the window `win_id` once it is shown, both styles.
fn give_drop(ctx: &egui::Context, p: &Palette, win_id: &str, name: &str, to: Uuid, actions: &mut Vec<ProfileAction>) {
    let window = egui::Id::unique(win_id);
    let Some(rect) = ctx.memory(|m| m.area_rect(window)) else {
        return;
    };
    let layer = egui::LayerId::new(egui::Order::Middle, window);
    let id = window.with("give_drop");
    let fade = super::give_drop::fade(ctx, id, true);
    let target = super::inventory::drag::give_target_on(ctx, layer, rect);
    if fade > 0.0 {
        let painter = ctx.layer_painter(layer).with_clip_rect(rect);
        let radius = ctx.global_style().visuals.window_corner_radius;
        painter.rect_filled(rect, radius, p.panel.gamma_multiply(super::give_drop::DIM * fade));
        if target.is_some() {
            painter.rect_stroke(rect.shrink(1.0), radius, egui::Stroke::new(1.5, p.violet), egui::StrokeKind::Inside);
        }
        if rect.height() >= GIVE_HINT_MIN_H {
            super::give_drop::hint(&painter, p, id, rect, target.is_some(), name, fade);
        }
    }
    if let Some((items, true)) = target
        && !items.is_empty()
    {
        actions.push(ProfileAction::Give { to, items });
    }
}

/// LLFloaterProfileTexture (indra/newview/llfloaterprofiletexture.cpp), with
/// the inventory preview's dimensions, aspect ratios and native pixel display
/// added at the human's request for both profile pictures.
fn photo_window(
    ctx: &egui::Context,
    p: &Palette,
    world: &World,
    pics: &HashMap<Uuid, egui::TextureHandle>,
    images: &HashMap<Uuid, egui::TextureHandle>,
    window: &mut Window,
) {
    let Some(photo) = &mut window.photo else { return };
    let name = aurora::display_name(world, window.scope, &window.id);
    let caption = match photo.slot {
        PictureSlot::FirstLife => aurora_i18n::tr!("ui-profile-rl-picture"),
        PictureSlot::SecondLife => aurora_i18n::tr!("ui-profile-profile-picture"),
        PictureSlot::Pick(_) | PictureSlot::Classified(_) => aurora_i18n::tr!("ui-profile-aurora-snapshot"),
    };
    let id = format!("profile-photo-{}", window.id);
    let size = Vec2::new(460.0, 520.0);
    let pos = ctx.content_rect().center() - size * 0.5;
    let mut open = true;
    let mut floater = Floater::new(&id, format!("{caption} · {name}"), pos, size);
    floater.min_size = Vec2::new(300.0, 260.0);
    floater.show(ctx, p, &mut open, |ui| {
        ui.horizontal_wrapped(|ui| texture_view::display_mode(ui, p, &mut photo.view.display));
        let image = photo.view.image.as_ref().or_else(|| images.get(&photo.asset)).or_else(|| {
            matches!(photo.slot, PictureSlot::SecondLife)
                .then(|| pics.get(&window.id))
                .flatten()
        });
        if let Some(rect) = texture_view::show_image(ui, p, image, photo.view.dimensions, &mut photo.view.display, None) {
            ctx.data_mut(|data| data.insert_temp(egui::Id::unique(("profile_photo_preview", window.id)), rect));
        }
    });
    if !open {
        window.photo = None;
    }
}

/// What every tab reads.
struct TabCtx<'a> {
    p: &'a Palette,
    world: &'a World,
    images: &'a HashMap<Uuid, egui::TextureHandle>,
    own: bool,
}

/// "Save changes?" shown when closing with edits.
fn unsaved_bar(ui: &mut egui::Ui, p: &Palette, w: &mut Window, balance: Option<i32>, actions: &mut Vec<ProfileAction>) {
    egui::Frame::new()
        .fill(p.warn.gamma_multiply(0.18))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(aurora_i18n::tr!("ui-profile-there-are-unsaved-changes"))
                        .size(12.0)
                        .color(p.ink),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                        w.answer_close(CloseChoice::Cancel, balance, actions);
                    }
                    if flat_button(ui, p, aurora_i18n::tr!("common-ignore")).clicked() {
                        w.answer_close(CloseChoice::Ignore, balance, actions);
                    }
                    if ui
                        .add_enabled_ui(!w.pick_save_waits(), |ui| flat_button(ui, p, aurora_i18n::tr!("common-save")))
                        .inner
                        .clicked()
                    {
                        w.answer_close(CloseChoice::Save, balance, actions);
                    }
                });
            });
        });
}

/// Some text or pick of the window is edited and not saved.
fn has_unsaved(w: &Window) -> bool {
    let pick_dirty = w.pick_edit.as_ref().is_some_and(|(e, base)| e != base);
    w.about.dirty() || w.fl_about.dirty() || w.notes.dirty() || pick_dirty || classified_waits(w)
}

/// A classified of the window is edited and not saved, or asked its price.
fn classified_waits(w: &Window) -> bool {
    w.publish.is_some() || w.classified_edit.as_ref().is_some_and(|(e, base)| e != base)
}

/// The close button was pressed when `open` is false:
/// LLFloaterProfile::onClickCloseBtn asks before losing edits.
fn close_or_confirm(w: &mut Window, open: bool) {
    if !open {
        if has_unsaved(w) {
            w.confirm_close = true;
        } else {
            w.open = false;
        }
    }
    if !w.open {
        w.web.close();
    }
}

/// Sends every edit of the window; false when one has to wait, and stays.
/// `balance`: a new classified cannot be published without it.
fn save_all(w: &mut Window, balance: Option<i32>, actions: &mut Vec<ProfileAction>) -> bool {
    if !w.save_pick(actions) {
        return false;
    }
    for (edit, key) in [
        (&mut w.about, "sl_about_text"),
        (&mut w.fl_about, "fl_about_text"),
        (&mut w.notes, "notes"),
    ] {
        if edit.dirty() {
            edit.base = edit.text.clone();
            let mut data = Llsd::new_map();
            data.insert(key, edit.text.clone());
            actions.push(ProfileAction::Save { target: w.id, data });
        }
    }
    if let Some((e, base)) = &mut w.classified_edit
        && e != base
    {
        // LLPanelProfileClassified::onSaveClick checks the name first
        // (isValidName): not saved, the form stays open and says why
        if e.id.is_nil() {
            // a new classified is paid: its price is asked first, and the
            // window stays open on that question
            let publish = w.publish.get_or_insert_with(Publish::default);
            publish.error = aurora::tabs::publishable(&e.name, balance).err();
            w.classified_sel = Some(Uuid::nil());
            w.tab = TAB_CLASSIFIEDS;
            w.confirm_close = false;
            return false;
        } else if aurora::tabs::classified_name_error(&e.name).is_some() {
            // (its form says why)
            w.classified_sel = Some(e.id);
            w.tab = TAB_CLASSIFIEDS;
            w.confirm_close = false;
            return false;
        } else {
            e.location = None;
            *base = e.clone();
            actions.push(ProfileAction::Net(NetCommand::ClassifiedUpdate(Box::new(classified_of(e)))));
        }
    }
    true
}

/// The classified sent for an edit (LLPanelProfileClassified::sendUpdate): a
/// new one gets its id here.
fn classified_of(e: &ClassifiedEdit) -> aurora_net::ClassifiedInfo {
    aurora_net::ClassifiedInfo {
        id: if e.id.is_nil() { Uuid::new_v4() } else { e.id },
        category: e.category,
        name: e.name.clone(),
        desc: e.desc.clone(),
        parcel: e.parcel,
        snapshot: e.snapshot,
        sim_name: e.sim_name.clone(),
        parcel_name: e.parcel_name.clone(),
        pos_global: e.pos,
        flags: aurora_net::profile::classified_flags::request(e.auto_renew, e.mature),
        price: e.price,
        ..Default::default()
    }
}

/// Where a pick's parcel wait stands for the notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickWait {
    /// Just saved by this window: the confirmation can still come.
    Saving(std::time::Duration),
    /// Saved by this window and not confirmed within `PICK_CONFIRM_WAIT`
    /// (a timeout: nothing in the protocol reports a refusal).
    Unconfirmed,
    /// A pick this window did not just save, its parcel not known yet.
    Location,
}

fn pick_wait_state(saved_at: Option<(Uuid, std::time::Instant)>, id: Uuid, now: std::time::Instant) -> PickWait {
    match saved_at.filter(|(saved, _)| *saved == id) {
        Some((_, at)) => match PICK_CONFIRM_WAIT.checked_sub(now.saturating_duration_since(at)) {
            Some(left) if !left.is_zero() => PickWait::Saving(left),
            _ => PickWait::Unconfirmed,
        },
        None => PickWait::Location,
    }
}

fn pick_of(e: &PickEdit) -> PickInfo {
    // (the editors keep within it already; any other path is cut here)
    let (mut name, mut desc) = (e.name.clone(), e.desc.clone());
    fit_pick_text(&mut name, &mut desc);
    PickInfo {
        id: if e.id.is_nil() { Uuid::new_v4() } else { e.id },
        parcel: e.parcel,
        name,
        desc,
        snapshot: e.snapshot,
        pos_global: e.pos,
        enabled: true,
        ..Default::default()
    }
}

/// Right-aligned label of the left column.
fn label(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.allocate_ui_with_layout(Vec2::new(LABEL_W, 18.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(RichText::new(text).size(12.0).color(p.muted));
    });
}

/// Inset box (view_border bevel="in") of a fixed size.
fn inset<R>(ui: &mut egui::Ui, p: &Palette, width: f32, height: f32, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(p.field.gamma_multiply(0.82))
        .stroke(egui::Stroke::new(1.0, p.raised))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.set_width((width - 10.0).max(10.0));
            ui.set_min_height((height - 6.0).max(8.0));
            ui.set_max_height((height - 6.0).max(8.0));
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), body).inner
        })
        .inner
}

fn loading(ui: &mut egui::Ui, p: &Palette) {
    ui.label(RichText::new(aurora_i18n::tr!("ui-profile-loading")).size(12.0).color(p.muted));
}

/// Text with emoji and clickable links, line by line.
fn rich(ui: &mut egui::Ui, p: &Palette, emoji: &mut super::emoji::Emoji, world: &World, want_names: &mut HashSet<Uuid>, text: &str) {
    super::chat::select::document(ui, p, "profile-rich-text", text, |ui, line| {
        super::chat::chat_text(ui, p, emoji, world, want_names, line, 12.5, p.ink, false);
    });
}

/// Bordered text: read with links, or edited (own profile).
#[allow(clippy::too_many_arguments)]
fn text_area(
    ui: &mut egui::Ui,
    p: &Palette,
    emoji: &mut super::emoji::Emoji,
    world: &World,
    want_names: &mut HashSet<Uuid>,
    edit: &mut Edit,
    editable: bool,
    size: Vec2,
    max: usize,
    id: egui::Id,
) {
    if editable {
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(id)
            .max_width(size.x)
            .max_height(size.y)
            .min_scrolled_height(size.y)
            .show(ui, |ui| {
                // beside the scroll bar's strip once the text is longer
                let width = ui.available_width();
                let field = ui.add_sized(
                    [width, size.y],
                    egui::TextEdit::multiline(&mut edit.text)
                        .desired_width(width)
                        .char_limit(max)
                        .font(egui::FontId::proportional(12.5)),
                );
                crate::ui::widgets::text_drag_autoscroll(ui, &field);
            });
        return;
    }
    inset(ui, p, size.x, size.y, |ui| {
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(id)
            .max_height(size.y - 8.0)
            .auto_shrink([false, true])
            .show(ui, |ui| rich(ui, p, emoji, world, want_names, &edit.text));
    });
}

/// "Save" / "Cancel" at the bottom right (save_description_changes).
fn save_buttons(ui: &mut egui::Ui, p: &Palette, edit: &mut Edit) -> bool {
    let mut save = false;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_enabled_ui(edit.dirty(), |ui| {
            if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                edit.text = edit.base.clone();
            }
            save = flat_button(ui, p, aurora_i18n::tr!("common-save")).clicked();
        });
    });
    if save {
        edit.base = edit.text.clone();
    }
    save
}

/// A Tabler icon `size` px wide that can be clicked.
fn icon(ui: &mut egui::Ui, p: &Palette, name: &str, size: f32, tint: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
    }
    if let Some(t) = super::icons::global(name) {
        ui.painter().image(
            t.id(),
            rect.shrink(size * 0.12),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }
    resp
}

/// The eye toggle of the editable texts (btn_preview).
fn preview_toggle(ui: &mut egui::Ui, p: &Palette, on: &mut bool) {
    let icon = if *on { "eye-filled" } else { "eye-off" };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
    }
    if let Some(t) = super::icons::global(icon) {
        ui.painter().image(
            t.id(),
            rect.shrink(2.0),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            if *on { p.violet_light } else { p.muted },
        );
    }
    if resp
        .on_hover_text(if *on {
            aurora_i18n::tr!("ui-profile-edit-text")
        } else {
            aurora_i18n::tr!("ui-profile-preview-with-links")
        })
        .clicked()
    {
        *on = !*on;
    }
}

/// Friend rights icon (can_see_online, can_see_on_map, can_edit_objects).
fn rights_icon(ui: &mut egui::Ui, p: &Palette, icon: &str, granted: bool, tip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
    }
    if let Some(t) = super::icons::global(icon) {
        ui.painter().image(
            t.id(),
            rect.shrink(3.0),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            if granted { p.violet_light } else { p.muted_dim },
        );
    }
    if !granted {
        ui.painter().line_segment(
            [rect.left_bottom() + Vec2::new(4.0, -4.0), rect.right_top() + Vec2::new(-4.0, 4.0)],
            egui::Stroke::new(1.5, p.danger),
        );
    }
    let state = if granted {
        aurora_i18n::tr!("ui-profile-allowed")
    } else {
        aurora_i18n::tr!("ui-profile-not-allowed")
    };
    resp.on_hover_text(aurora_i18n::tr!(
        "ui-profile-click-change-permissions",
        tip = tip.to_string(),
        state = state.to_string()
    ))
    .clicked()
}

#[allow(clippy::too_many_arguments)]
fn second_life_tab(
    ui: &mut egui::Ui,
    c: &TabCtx,
    emoji: &mut super::emoji::Emoji,
    pics: &HashMap<Uuid, egui::TextureHandle>,
    w: &mut Window,
    name: &str,
    want_names: &mut HashSet<Uuid>,
    wanted_pics: &mut HashSet<Uuid>,
    actions: &mut Vec<ProfileAction>,
    pick_picture: &mut Option<(PictureSlot, Uuid)>,
) {
    let (p, world, own, id) = (c.p, c.world, c.own, w.id);
    let profile = world.profiles.get(&id);
    let friend = world.social.friends.get(&id);
    if profile.is_some_and(|pr| !pr.sl_image.is_nil()) {
        wanted_pics.insert(id);
    }
    let full_w = ui.available_width();
    ui.spacing_mut().item_spacing.y = 4.0;
    // name row: name field (copy menu inside), display name (own), friend rights
    ui.horizontal(|ui| {
        label(ui, p, aurora_i18n::tr!("common-name-2"));
        let rights_w = if friend.is_some() { 3.0 * 26.0 } else { 0.0 };
        let field_w = (ui.available_width() - rights_w - if own { 36.0 } else { 8.0 }).max(80.0);
        inset(ui, p, field_w, 22.0, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(name)
                            .size(12.5)
                            .color(crate::ui::colors::resident_name(world, &id, p.ink)),
                    )
                    .truncate(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    copy_menu(ui, p, world, w.scope, id);
                    crate::ui::staff::after_name(ui, p, crate::world::staff::mark(world, &id), 9.5);
                });
            });
        });
        if own
            && icon(ui, p, "pencil-filled", 20.0, p.muted)
                .on_hover_text(aurora_i18n::tr!("common-set-display-name"))
                .clicked()
        {
            actions.push(ProfileAction::DisplayName);
        }
        if let Some(f) = friend {
            ui.spacing_mut().item_spacing.x = 4.0;
            let mut clicked = false;
            clicked |= rights_icon(
                ui,
                p,
                "eye-filled",
                f.rights_given & 1 != 0,
                aurora_i18n::tr!("ui-profile-see-when-i-am-online"),
            );
            clicked |= rights_icon(
                ui,
                p,
                "map-pin-filled",
                f.rights_given & 2 != 0,
                aurora_i18n::tr!("ui-profile-find-me-on-map"),
            );
            clicked |= rights_icon(
                ui,
                p,
                "pencil-filled",
                f.rights_given & 4 != 0,
                aurora_i18n::tr!("ui-profile-modify-delete-or-take-my-objects"),
            );
            if clicked {
                w.rights_edit = Some((f.rights_given, f.rights_given));
            }
        }
    });
    let appearance = world.rlva_contact_appearance(&id);
    if !appearance.icons.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for badge in &appearance.icons {
                let color = crate::ui::colors::set_color(badge.color);
                if let Some(texture) = super::icons::global(crate::world::contact_sets::appearance::ICONS[badge.icon]) {
                    ui.add(egui::Image::new(&texture).fit_to_exact_size(Vec2::splat(16.0)).tint(color));
                }
                ui.label(RichText::new(&badge.set).size(11.5).color(color));
            }
        });
    }
    // key row: the UUID, then the online status of the others
    ui.horizontal(|ui| {
        label(ui, p, aurora_i18n::tr!("ui-profile-key"));
        let status = (!own).then(|| {
            let status = profiles::online_status(profile, own, friend.map(|f| (f.online, f.rights_has & 1 != 0)));
            let (text, col) = match status {
                Online::Yes => (aurora_i18n::tr!("ui-profile-connected"), p.success),
                Online::No => (aurora_i18n::tr!("ui-profile-disconnected"), p.muted),
                Online::Unknown => (aurora_i18n::tr!("common-unknown"), p.warn),
            };
            RichText::new(text).size(12.0).color(col)
        });
        // the status takes the room of its own text (a translation can be
        // longer than the 80 px it had, and ran out of its box), the key
        // field the rest; at most half the row, cut with "…" past it (#6729)
        let room = ui.available_width();
        let status_w = status.as_ref().map_or(0.0, |t| {
            let w = egui::WidgetText::from(t.clone())
                .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
                .size()
                .x;
            // max before min: clamp panics on a row narrower than 160 points
            w.max(80.0).min(room * 0.5)
        });
        let key_w = (room - if own { 8.0 } else { status_w + 20.0 }).max(80.0);
        inset(ui, p, key_w, 20.0, |ui| {
            ui.add(egui::Label::new(RichText::new(id.to_string()).size(11.5).monospace().color(p.ink)).selectable(true));
        });
        if let Some(text) = status {
            let max = ui.available_width().min(status_w).max(20.0);
            ui.add(widgets::elided_label(ui, text, max));
        }
    });
    ui.add_space(2.0);
    // picture row: options (own), picture 162, birth / account / partner
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(52.0, 162.0), egui::Layout::top_down(egui::Align::Max), |ui| {
            if own && let Some(pr) = profile {
                // menu_fs_profile_image_actions.xml
                widgets::icon_menu(ui, p, "settings-filled", aurora_i18n::tr!("ui-profile-profile-picture"), |ui| {
                    let soon = aurora_i18n::tr!("ui-profile-coming-soon");
                    menu::item_tip(
                        ui,
                        p,
                        "file-upload-filled",
                        aurora_i18n::tr!("ui-profile-upload-picture"),
                        false,
                        soon,
                    );
                    if menu::item(ui, p, "photo-filled", aurora_i18n::tr!("ui-profile-change-picture")) {
                        *pick_picture = Some((PictureSlot::SecondLife, pr.sl_image));
                    }
                    if menu::item_if(
                        ui,
                        p,
                        "trash-filled",
                        aurora_i18n::tr!("ui-profile-delete-photo"),
                        !pr.sl_image.is_nil(),
                    ) {
                        actions.push(ProfileAction::Save {
                            target: id,
                            data: llsd_map! { "sl_image_id" => Uuid::nil() },
                        });
                    }
                });
            }
        });
        let r = widgets::picture(
            ui,
            p,
            pics.get(&id),
            Vec2::splat(162.0),
            "user-filled",
            aurora_i18n::tr!("ui-profile-profile-picture"),
        );
        if own
            && let Some(pr) = profile
            && r.clone()
                .on_hover_text(aurora_i18n::tr!("ui-profile-click-change-picture"))
                .clicked()
        {
            *pick_picture = Some((PictureSlot::SecondLife, pr.sl_image));
        } else if !own
            && let Some(pr) = profile.filter(|pr| !pr.sl_image.is_nil())
            && r.on_hover_text(aurora_i18n::tr!("ui-profile-aurora-big-photo")).clicked()
        {
            w.open_photo(PictureSlot::SecondLife, pr.sl_image);
        }
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let col_w = ui.available_width() - 4.0;
            ui.label(RichText::new(aurora_i18n::tr!("ui-profile-birth-date")).size(12.0).color(p.muted));
            inset(ui, p, col_w, 38.0, |ui| {
                match profile.and_then(|pr| profiles::birth_text(pr, own, now)) {
                    Some(t) => {
                        ui.label(RichText::new(t).size(12.0).color(p.ink));
                    }
                    None => loading(ui, p),
                }
            });
            ui.add_space(3.0);
            ui.label(RichText::new(aurora_i18n::tr!("ui-profile-account")).size(12.0).color(p.muted));
            inset(ui, p, col_w, 52.0, |ui| match profile {
                Some(pr) => {
                    ui.horizontal_top(|ui| {
                        if let Some(b) = profiles::badge(pr) {
                            icon(ui, p, "star-filled", 18.0, p.amber).on_hover_text(b);
                        }
                        ui.label(RichText::new(profiles::account_text(pr)).size(12.0).color(p.ink));
                    });
                }
                None => loading(ui, p),
            });
            ui.add_space(3.0);
            ui.label(RichText::new(aurora_i18n::tr!("ui-profile-partner")).size(12.0).color(p.muted));
            inset(ui, p, col_w, 22.0, |ui| match profile.map(|pr| pr.partner) {
                Some(partner) if !partner.is_nil() => {
                    world.social.avatar_names.want(&partner);
                    let r = ui.add(
                        egui::Label::new(
                            RichText::new(world.social.name_in(NameScope::Roster, &partner))
                                .size(12.0)
                                .color(super::colors::text(super::colors::get().chat_slurl)),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(aurora_i18n::tr!("common-view-profile"))
                        .clicked()
                    {
                        super::context::request(ui.ctx(), super::context::CtxAction::RosterProfile(partner));
                    }
                }
                Some(_) => {
                    ui.label(RichText::new(aurora_i18n::tr!("common-none")).size(12.0).color(p.ink));
                }
                None => loading(ui, p),
            });
        });
    });
    // "Info" (103 high at least, follows="all") takes the space left by the
    // groups (80), "Give" and the buttons, measured on the previous frame
    let groups_h = 80.0;
    let field_w = full_w - LABEL_W - 20.0;
    ui.add_space(6.0);
    let info_h = (ui.available_height() - w.bottom_h - 8.0).max(103.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            label(ui, p, aurora_i18n::tr!("ui-profile-info"));
            if own {
                ui.horizontal(|ui| {
                    ui.add_space(LABEL_W - 22.0);
                    preview_toggle(ui, p, &mut w.about_preview);
                });
            }
        });
        if profile.is_some() {
            text_area(
                ui,
                p,
                emoji,
                world,
                want_names,
                &mut w.about,
                own && !w.about_preview,
                Vec2::new(field_w, info_h),
                65_000,
                egui::Id::unique(("sl_about", id)),
            );
        } else {
            inset(ui, p, field_w, info_h, |ui| loading(ui, p));
        }
    });
    let bottom = ui.scope(|ui| {
        ui.add_space(4.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                label(ui, p, aurora_i18n::tr!("ui-profile-groups"));
                if !own {
                    ui.horizontal(|ui| {
                        ui.add_space(LABEL_W - 22.0);
                        if widgets::icon_button(ui, p, "users-plus", aurora_i18n::tr!("ui-context-invite-to-group"), true) {
                            actions.push(ProfileAction::InviteToGroup(id));
                        }
                    });
                }
            });
            inset(ui, p, field_w, groups_h, |ui| {
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt(("groups", id))
                    .max_height(groups_h - 8.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| groups_list(ui, p, world, profile, own));
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            label(ui, p, aurora_i18n::tr!("ui-profile-give"));
            inset(ui, p, field_w, 20.0, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-profile-drop-the-object-here"))
                            .size(11.5)
                            .color(p.muted_dim),
                    );
                });
            });
        });
        ui.add_space(4.0);
        if own {
            own_bottom(ui, p, w, profile, now, actions);
        } else {
            action_buttons(ui, p, world, w, friend.is_some(), actions);
        }
    });
    w.bottom_h = bottom.response.rect.height();
}

/// The classic profile group list opens group info on a double-click.
fn groups_list(ui: &mut egui::Ui, p: &Palette, world: &World, profile: Option<&AvatarProfile>, own: bool) {
    let Some(pr) = profile else {
        loading(ui, p);
        return;
    };
    if pr.groups.is_empty() {
        // our own list does not say "None"
        if !own {
            ui.label(RichText::new(aurora_i18n::tr!("common-none")).size(12.0).color(p.ink));
        }
        return;
    }
    let mut groups: Vec<_> = pr.groups.iter().collect();
    groups.sort_by_key(|g| crate::natural_order::key(&g.name));
    ui.spacing_mut().item_spacing.y = 1.0;
    for g in groups {
        let member = world.groups.is_member(&g.id);
        let r = ui.add(egui::Label::new(RichText::new(&g.name).size(12.5).color(p.indigo_light)).sense(egui::Sense::click()));
        let r = r.on_hover_text(aurora_i18n::tr!("common-view-info"));
        if r.double_clicked() {
            super::group_profile::request_open(ui.ctx(), g.id);
        }
        if member {
            super::menu::context_menu(&r, p, |ui| super::context::group_menu(ui, p, world, g.id));
        } else {
            super::context::group_link_menu(&r, p, world, g.id, Some(&g.name));
        }
    }
}

/// Own profile bottom: "Show in search", "Show full birth
/// date", Save / Cancel of "Info".
fn own_bottom(ui: &mut egui::Ui, p: &Palette, w: &mut Window, profile: Option<&AvatarProfile>, now: f64, actions: &mut Vec<ProfileAction>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if let Some(pr) = profile {
            let mut publish = pr.allow_publish();
            if widgets::checkbox(ui, p, &mut publish, aurora_i18n::tr!("common-show-in-search")).changed() {
                actions.push(ProfileAction::Save {
                    target: w.id,
                    data: llsd_map! { "allow_publish" => publish },
                });
            }
            // only offered by servers that support it, to accounts older than a year
            if let (Some(hide), Some(born)) = (pr.hide_age, pr.born)
                && now - born > 365.0 * 86_400.0
            {
                let mut full = !hide;
                if widgets::checkbox(ui, p, &mut full, aurora_i18n::tr!("ui-profile-show-full-birth-date")).changed() {
                    actions.push(ProfileAction::Save {
                        target: w.id,
                        data: llsd_map! { "hide_age" => !full },
                    });
                }
            }
        }
    });
    ui.horizontal(|ui| {
        if save_buttons(ui, p, &mut w.about) {
            actions.push(ProfileAction::Save {
                target: w.id,
                data: llsd_map! { "sl_about_text" => w.about.text.clone() },
            });
        }
    });
}

/// buttonstack of panel_profile_secondlife.xml: three columns of two rows,
/// then the overflow menu.
fn action_buttons(ui: &mut egui::Ui, p: &Palette, world: &World, w: &Window, is_friend: bool, actions: &mut Vec<ProfileAction>) {
    let id = w.id;
    let blocked = world.is_avatar_blocked(&id);
    let col_w = ((ui.available_width() - 24.0) / 3.0).max(80.0);
    let size = Vec2::new(col_w, 20.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
        ui.vertical(|ui| {
            // LLPanelProfileSecondLife::updateButtons: no map under
            // @showworldmap, no teleport offer that @showloc forbids
            if ui
                .add_enabled(
                    world.can_locate_avatar(id) && super::context::can_show_on_map(world),
                    egui::Button::new(aurora_i18n::tr!("ui-profile-show-on-map-2")).min_size(size),
                )
                .clicked()
            {
                super::context::request(ui.ctx(), super::context::CtxAction::ShowOnMap(id));
            }
            // Pay stays enabled under @pay: updateButtons
            // (indra/newview/llpanelprofile.cpp) never tests it, and the
            // click's LLAvatarActions::pay is refused where the pay window
            // opens, with the "blocked" notice
            // (RlvBehaviourToggleHandler<RLV_BHVR_PAY>,
            // indra/newview/rlvhandler.cpp; here `App::open_pay`).
            if ui.add(egui::Button::new(aurora_i18n::tr!("common-pay")).min_size(size)).clicked() {
                crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::PayResident(id));
            }
        });
        ui.vertical(|ui| {
            if ui
                .add_enabled(
                    world.rlva_can_offer_teleport(id),
                    egui::Button::new(aurora_i18n::tr!("ui-profile-offer-teleport")).min_size(size),
                )
                .clicked()
            {
                actions.push(ProfileAction::OfferTeleport(id));
            }
            if ui
                .add(egui::Button::new(aurora_i18n::tr!("ui-profile-instant-message")).min_size(size))
                .clicked()
            {
                actions.push(ProfileAction::Im(id));
            }
        });
        ui.vertical(|ui| {
            let friend_label = if is_friend {
                aurora_i18n::tr!("ui-profile-remove-friend")
            } else {
                aurora_i18n::tr!("ui-profile-add-friend")
            };
            // LLPanelProfileSecondLife::onCommitMenu, "add_friend" and
            // "remove_friend" (indra/newview/llpanelprofile.cpp): both open
            // their confirmation (LLAvatarActions::requestFriendshipDialog,
            // removeFriendDialog); updateButtons shows one or the other and
            // never disables it
            if ui.add(egui::Button::new(friend_label).min_size(size)).clicked() {
                use super::context::CtxAction;
                let action = if is_friend {
                    CtxAction::RemoveFriend(id)
                } else {
                    CtxAction::AddFriend(id)
                };
                super::context::request(ui.ctx(), action);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let bw = Vec2::new(col_w - 34.0, 20.0);
                if ui
                    .add(
                        egui::Button::new(if blocked {
                            aurora_i18n::tr!("common-unblock")
                        } else {
                            aurora_i18n::tr!("common-block")
                        })
                        .min_size(bw),
                    )
                    .clicked()
                {
                    actions.push(ProfileAction::ToggleBlock(id));
                }
                overflow_menu(ui, p, world, w.scope, id, blocked, actions);
            });
        });
    });
}

/// menu_fs_profile_overflow.xml.
fn overflow_menu(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    scope: NameScope,
    id: Uuid,
    blocked: bool,
    actions: &mut Vec<ProfileAction>,
) {
    widgets::icon_menu(ui, p, "menu-2-filled", aurora_i18n::tr!("ui-profile-more"), |ui| {
        // LLPanelProfileSecondLife::onEnableMenu ("can_show_on_map")
        let mappable = world.can_locate_avatar(id) && super::context::can_show_on_map(world);
        if menu::item_if(ui, p, "map", aurora_i18n::tr!("common-map"), mappable) {
            super::context::request(ui.ctx(), super::context::CtxAction::ShowOnMap(id));
        }
        // LLPanelProfileSecondLife::onEnableMenu has no rule for "pay": the
        // entry stays enabled under @pay, like the button (`action_buttons`).
        if menu::item(ui, p, "coin-filled", aurora_i18n::tr!("common-pay")) {
            crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::PayResident(id));
        }
        if menu::item(ui, p, "share", aurora_i18n::tr!("common-share")) {
            actions.push(ProfileAction::Share(id));
        }
        // LLAvatarActions::startCall (canCall: voice enabled)
        if menu::item_if(
            ui,
            p,
            "phone-filled",
            aurora_i18n::tr!("ui-profile-call"),
            world.calls.voice_enabled,
        ) {
            crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::Call(id));
        }
        // menu_profile_other.xml's invite_to_group (LLPanelProfileSecondLife::
        // onCommitMenu → LLAvatarActions::inviteToGroup, llpanelprofile.cpp):
        // no enable callback, and never on our own profile (menu_profile_self.xml
        // has none, mGroupInviteButton->setVisible(!own_profile))
        if id != world.agent_id && menu::item(ui, p, "users-plus", aurora_i18n::tr!("ui-context-invite-to-group")) {
            actions.push(ProfileAction::InviteToGroup(id));
        }
        let block = if blocked {
            aurora_i18n::tr!("common-unblock")
        } else {
            aurora_i18n::tr!("common-block")
        };
        if menu::item(ui, p, "ban", block) {
            actions.push(ProfileAction::ToggleBlock(id));
        }
        // separator_group_bans, then the ban and its lifting in all our
        // groups (Profile.EnableItem: canBanFromAnyGroup)
        if crate::world::group_ban_all::can_ban_anywhere(&world.groups.groups, id, world.agent_id) {
            menu::separator(ui, p);
            crate::ui::chat::moderation::ban_all_entries(ui, p, world, id, true);
        }
        menu::separator(ui, p);
        if menu::item(ui, p, "copy-filled", aurora_i18n::tr!("common-copy-name")) {
            ui.ctx().copy_text(world.social.name_in(scope, &id));
        }
        if menu::item(ui, p, "link-filled", aurora_i18n::tr!("ui-profile-copy-uri")) {
            ui.ctx().copy_text(format!("secondlife:///app/agent/{id}/about"));
        }
        if menu::item(ui, p, "key-filled", aurora_i18n::tr!("ui-profile-copy-agent-uuid-key")) {
            ui.ctx().copy_text(id.to_string());
        }
        menu::separator(ui, p);
        if menu::item(ui, p, "flag-filled", aurora_i18n::tr!("common-report")) {
            super::context::request(
                ui.ctx(),
                super::context::CtxAction::ReportAbuse(crate::report_abuse::ReportTarget::Avatar(id)),
            );
        }
        let ctx = ui.ctx().clone();
        super::context::admin_submenu(ui, p, world, id, |a| super::context::request(&ctx, a));
    });
}

/// menu_fs_profile_name_field.xml (copy menu inside the name field).
fn copy_menu(ui: &mut egui::Ui, p: &Palette, world: &World, scope: NameScope, id: Uuid) {
    let names = &world.social.avatar_names;
    let display = names.get_in(scope, &id).map(|n| n.display(&names.options));
    let legacy = world.legacy_name_in(scope, &id);
    widgets::icon_menu(ui, p, "link-filled", aurora_i18n::tr!("common-copy-2"), |ui| {
        let display_name = aurora_i18n::tr!("ui-profile-copy-display-name");
        if menu::item_if(ui, p, "id-filled", display_name, display.is_some()) {
            ui.ctx().copy_text(display.clone().unwrap_or_default());
        }
        if menu::item_if(ui, p, "copy-filled", aurora_i18n::tr!("common-copy-name"), legacy.is_some()) {
            ui.ctx().copy_text(legacy.clone().unwrap_or_default());
        }
        if menu::item(ui, p, "key-filled", aurora_i18n::tr!("ui-profile-copy-agent-uuid-key")) {
            ui.ctx().copy_text(id.to_string());
        }
        if menu::item(ui, p, "link-filled", aurora_i18n::tr!("ui-profile-copy-uri")) {
            ui.ctx().copy_text(format!("secondlife:///app/agent/{id}/about"));
        }
    });
}

/// LLFloaterProfilePermissions: the rights we grant a friend, `given` as the
/// friend has them and `edited` as the boxes show them. Returns the boxes'
/// rights while the window stays open.
fn rights_dialog(
    ctx: &egui::Context,
    p: &Palette,
    id: Uuid,
    name: &str,
    given: i32,
    edited: i32,
    actions: &mut Vec<ProfileAction>,
) -> Option<i32> {
    let mut r = edited;
    let mut open = true;
    let mut done = false;
    let screen = ctx.content_rect();
    let win_id = format!("profile-rights-{id}");
    Floater::new(
        &win_id,
        aurora_i18n::tr!("common-rights"),
        screen.center() - Vec2::new(150.0, 70.0),
        Vec2::new(300.0, 140.0),
    )
    .fixed()
    .show(ctx, p, &mut open, |ui| {
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-profile-allow-to", name = name.to_string()))
                .size(12.5)
                .color(p.ink),
        );
        for (bit, label) in [
            (1, aurora_i18n::tr!("ui-profile-see-when-i-am-online")),
            (2, aurora_i18n::tr!("ui-profile-find-me-on-map")),
            (4, aurora_i18n::tr!("ui-profile-modify-delete-or-take-my-objects")),
        ] {
            let mut on = r & bit != 0;
            if widgets::checkbox(ui, p, &mut on, label).changed() {
                r = crate::ui::contacts::rights_after(r, bit, on);
            }
        }
        ui.add_space(4.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                done = true;
            }
            if flat_button(ui, p, aurora_i18n::tr!("common-ok")).clicked() {
                actions.extend(rights_actions(id, given, r));
                done = true;
            }
        });
    });
    (!done && open).then_some(r)
}

/// What OK does (onApplyRights): the online status and map rights are sent at
/// once; the right to modify our objects is asked first, as everywhere else
/// it changes (confirmModifyRights, which asks when the box is clicked).
/// Answering No to that question keeps the other changes.
fn rights_actions(friend: Uuid, given: i32, edited: i32) -> Vec<ProfileAction> {
    use crate::world::social::rights::MODIFY_OBJECTS;
    let mut actions = Vec::new();
    let sent = (edited & !MODIFY_OBJECTS) | (given & MODIFY_OBJECTS);
    if sent != given {
        actions.push(ProfileAction::Net(NetCommand::GrantUserRights { friend, rights: sent }));
    }
    if edited != sent {
        actions.push(ProfileAction::ModifyRights {
            friend,
            rights: edited,
            grant: edited & MODIFY_OBJECTS != 0,
        });
    }
    actions
}

/// LLPanelProfileWeb: [WEB_PROFILE_URL]<username>/?feed_only=true.
fn feed_tab(ui: &mut egui::Ui, c: &TabCtx, w: &mut Window, web: &WebContext) {
    let Some(base) = web.profile_base else {
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-profile-no-web-profile-on-this-grid"))
                .size(12.0)
                .color(c.p.muted),
        );
        return;
    };
    let Some(username) = web_username(c.world, w.scope, &w.id) else {
        loading(ui, c.p);
        return;
    };
    w.web.navigate(&format!("{base}{username}/?feed_only=true").to_lowercase());
    let size = Vec2::new(ui.available_width() - 4.0, (ui.available_height() - 34.0).max(100.0));
    w.web.show(ui, c.p, web.paths, web.browser, web.cookie, size);
    ui.vertical_centered(|ui| {
        let text = match w.web.load_secs {
            Some(s) => aurora_i18n::tr!("ui-profile-load-time-seconds", s = aurora_i18n::number_text(&format!("{:.2}", s))),
            None => aurora_i18n::tr!("common-loading-2").to_owned(),
        };
        ui.label(RichText::new(text).size(11.5).color(c.p.muted));
    });
}

/// LLAvatarName::getAccountName ("first.last"), else
/// LLCacheName::buildUsername from the legacy name.
pub(crate) fn web_username(world: &World, scope: NameScope, id: &Uuid) -> Option<String> {
    let names = &world.social.avatar_names;
    if let Some(u) = names.get_in(scope, id).map(|n| n.username.clone()).filter(|u| !u.is_empty()) {
        return Some(u.replace(' ', "."));
    }
    world.legacy_name_in(scope, id).map(|n| {
        let mut it = n.split_whitespace();
        let first = it.next().unwrap_or("");
        match it.next() {
            Some(last) if !last.eq_ignore_ascii_case("resident") => format!("{first}.{last}"),
            _ => first.to_owned(),
        }
    })
}

/// Left list of a picks / classifieds tab (tab_position="left", 150 wide).
fn side_list(ui: &mut egui::Ui, p: &Palette, items: &[(Uuid, String)], selected: &mut Option<Uuid>, height: f32, salt: &str) {
    egui::Frame::new().fill(p.field).show(ui, |ui| {
        ui.set_width(150.0);
        ui.set_min_height(height);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(salt)
            .max_height(height)
            .show(ui, |ui| {
                // the 150 of the column, less the scroll bar's strip when it shows
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    for (id, name) in items {
                        let sel = *selected == Some(*id);
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), egui::Sense::click());
                        let fill = if sel {
                            p.violet.gamma_multiply(0.6)
                        } else if resp.hovered() {
                            p.raised
                        } else {
                            p.field
                        };
                        ui.painter().rect_filled(rect, 0.0, fill);
                        let label = if name.is_empty() {
                            aurora_i18n::tr!("common-unnamed")
                        } else {
                            name.as_str()
                        };
                        // one line, cut with "…" (tab use_ellipses)
                        let mut job = egui::text::LayoutJob::simple_singleline(
                            label.to_owned(),
                            egui::FontId::proportional(12.0),
                            if sel { p.ink } else { p.muted },
                        );
                        job.wrap = egui::text::TextWrapping::truncate_at_width(138.0);
                        let galley = ui.painter().layout_job(job);
                        ui.painter()
                            .galley(rect.left_center() + Vec2::new(6.0, -galley.size().y / 2.0), galley, p.ink);
                        if resp.on_hover_text(label).clicked() {
                            *selected = Some(*id);
                        }
                    }
                });
            });
    });
}

/// LLAgentBenefitsMgr "picks_limit" (login account_level_benefits).
fn picks_limit(world: &World) -> usize {
    world
        .login
        .as_ref()
        .map(|l| l.raw["account_level_benefits"]["picks_limit"].as_i32())
        .filter(|n| *n > 0)
        .unwrap_or(10) as usize
}

#[allow(clippy::too_many_arguments)]
fn picks_tab(
    ui: &mut egui::Ui,
    c: &TabCtx,
    emoji: &mut super::emoji::Emoji,
    w: &mut Window,
    want_names: &mut HashSet<Uuid>,
    wanted_images: &mut HashSet<Uuid>,
    actions: &mut Vec<ProfileAction>,
    pick_picture: &mut Option<(PictureSlot, Uuid)>,
) {
    let (p, world, own) = (c.p, c.world, c.own);
    let Some(pr) = world.profiles.get(&w.id) else {
        loading(ui, p);
        return;
    };
    if own {
        ui.vertical_centered(|ui| {
            // the Aurora style's text: picks are not only places, unlike the
            // reference viewers' header_text (panel_profile_picks.xml, "your
            // favorite places"): visible difference
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-profile-aurora-picks-empty-own-text"))
                    .size(12.0)
                    .color(p.muted),
            );
        });
        // wrapped: the delete question carries the pick's name
        ui.horizontal_wrapped(|ui| {
            let creating = w.pick_edit.as_ref().is_some_and(|(e, _)| e.id.is_nil());
            let can_add = pr.picks.len() < picks_limit(world) && !creating && !w.pick_save_waits() && !world.rlva.has("showloc");
            let demo_click = can_add && std::mem::take(&mut w.demo_new_pick);
            if ui
                .add_enabled(can_add, egui::Button::new(aurora_i18n::tr!("ui-profile-new")))
                .clicked()
                || demo_click
            {
                w.pick_edit = Some((new_pick(world), PickEdit::default()));
                w.pick_sel = Some(Uuid::nil());
            }
            if ui
                .add_enabled(w.pick_sel.is_some(), egui::Button::new(aurora_i18n::tr!("common-delete-2")))
                .clicked()
            {
                w.confirm_delete = w.pick_sel;
            }
            if w.asks_delete(w.pick_sel) {
                // ProfileDeletePick (skins/default/xui/en/notifications.xml):
                // the name being typed, like LLPanelProfilePick::getPickName
                // (indra/newview/llpanelprofilepicks.cpp)
                let name = match &w.pick_edit {
                    Some((e, _)) => e.name.clone(),
                    None => w
                        .pick_sel
                        .and_then(|id| pr.picks.iter().find(|(pick, _)| *pick == id))
                        .map(|(_, name)| name.clone())
                        .unwrap_or_default(),
                };
                ui.label(
                    RichText::new(aurora_i18n::tr!("ui-profile-aurora-delete-pick", name = name))
                        .size(12.0)
                        .color(p.warn),
                );
                if flat_button(ui, p, aurora_i18n::tr!("common-yes")).clicked() {
                    if let Some(id) = w.pick_sel.filter(|id| !id.is_nil()) {
                        actions.push(ProfileAction::Net(NetCommand::PickDelete(id)));
                    }
                    w.pick_edit = None;
                    w.pick_sel = None;
                    w.confirm_delete = None;
                }
                if flat_button(ui, p, aurora_i18n::tr!("common-no")).clicked() {
                    w.confirm_delete = None;
                }
            }
        });
        ui.add_space(4.0);
    }
    // Listed after the buttons: a draft New just started is in the list
    // this frame, so the selection stays on it (#4685).
    let draft = w.pick_edit.as_ref().map(|(e, _)| e).filter(|e| e.id.is_nil());
    let items = pick_items(&pr.picks, draft);
    w.keep_listed_pick(&items);
    if items.is_empty() {
        ui.add_space(120.0);
        ui.vertical_centered(|ui| {
            let t = if own {
                aurora_i18n::tr!("ui-profile-you-have-not-created-any-picks-click-new-to")
            } else {
                aurora_i18n::tr!("ui-profile-this-user-has-no-picks")
            };
            ui.label(RichText::new(t).size(12.0).color(p.muted));
        });
        return;
    }
    let height = ui.available_height() - 12.0;
    ui.horizontal_top(|ui| {
        let before = w.pick_sel;
        side_list(ui, p, &items, &mut w.pick_sel, height, "picks");
        if before != w.pick_sel && w.pick_save_waits() {
            w.pick_sel = before;
        } else if before != w.pick_sel {
            // another pick: an unsaved new one is dropped
            w.pick_edit = None;
            w.confirm_delete = None;
        }
        ui.add_space(6.0);
        ui.vertical(|ui| {
            if let Some(sel) = w.pick_sel {
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt(("pick", sel))
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        pick_detail(ui, c, emoji, w, sel, want_names, wanted_images, actions, pick_picture)
                    });
            }
        });
    });
}

/// The classic window's list of picks: the server's, then the one being
/// created under the nil id, like the tab LLPanelProfilePicks::onClickNewBtn
/// adds (indra/newview/llpanelprofilepicks.cpp).
fn pick_items(picks: &[(Uuid, String)], draft: Option<&PickEdit>) -> Vec<(Uuid, String)> {
    let mut items = picks.to_vec();
    if let Some(e) = draft {
        items.push((Uuid::nil(), e.name.clone()));
    }
    items
}

/// The selection kept while it is listed, else the first pick.
fn listed_pick_sel(sel: Option<Uuid>, items: &[(Uuid, String)]) -> Option<Uuid> {
    match sel {
        Some(s) if items.iter().any(|(id, _)| *id == s) => Some(s),
        _ => items.first().map(|(id, _)| *id),
    }
}

/// A new pick at our position (LLPanelProfilePick::setAvatarId, null pick).
fn new_pick(world: &World) -> PickEdit {
    if world.rlva.has("showloc") {
        return PickEdit::default();
    }
    let region = world.region_name();
    let (parcel_name, desc, snapshot) = match &world.parcel {
        Some(pa) => (pa.name.clone(), pa.desc.clone(), pa.snapshot_id),
        None => (String::new(), String::new(), Uuid::nil()),
    };
    let pos = world.agent_global().unwrap_or(DVec3::ZERO);
    let name = if parcel_name.is_empty() {
        region.clone()
    } else {
        parcel_name.clone()
    };
    PickEdit {
        id: Uuid::nil(),
        parcel: Uuid::nil(),
        name,
        desc,
        snapshot,
        pos,
        location: Some(location_text(
            &[aurora_i18n::tr!("ui-profile-updated-after-saving"), &parcel_name, &region],
            pos,
        )),
    }
}

/// panel_profile_pick.xml.
#[allow(clippy::too_many_arguments)]
fn pick_detail(
    ui: &mut egui::Ui,
    c: &TabCtx,
    emoji: &mut super::emoji::Emoji,
    w: &mut Window,
    sel: Uuid,
    want_names: &mut HashSet<Uuid>,
    wanted_images: &mut HashSet<Uuid>,
    actions: &mut Vec<ProfileAction>,
    pick_picture: &mut Option<(PictureSlot, Uuid)>,
) {
    let (p, world, own) = (c.p, c.world, c.own);
    let info = world.profiles.picks.get(&sel);
    if !sel.is_nil() && info.is_none_or(|i| i.parcel.is_nil()) {
        w.ask(sel, NetCommand::PickInfoRequest { creator: w.id, pick: sel }, actions);
    }
    // our own picks are edited in a copy of the server's
    if own && let Some(i) = info {
        w.follow_pick(i);
    }
    // panel_profile_pick.xml: the name, the description and the location
    // follow the window's width (follows left|right), the picture keeps its
    // size (follows left|top); every field stopped at 300 px (#4986)
    let width = (ui.available_width() - 8.0).max(0.0);
    let picture_w = width.min(300.0);
    ui.set_max_width(width);
    let (snapshot, pos, name, desc) = match (&w.pick_edit, info) {
        (Some((e, _)), _) if own => (e.snapshot, e.pos, e.name.clone(), e.desc.clone()),
        (_, Some(i)) => (i.snapshot, i.pos_global, i.name.clone(), i.desc.clone()),
        _ => {
            loading(ui, p);
            return;
        }
    };
    if !snapshot.is_nil() {
        wanted_images.insert(snapshot);
    }
    let picture = widgets::picture(
        ui,
        p,
        c.images.get(&snapshot),
        Vec2::new(picture_w, picture_w * 179.0 / 290.0),
        "user-filled",
        "",
    );
    if own {
        // pick_snapshot is a texture picker, disabled on someone else's pick
        // (LLPanelProfilePick::processProperties,
        // indra/newview/llpanelprofilepicks.cpp): ours changes the picture on
        // a click, like the two others of this window
        if picture.on_hover_text(aurora_i18n::tr!("ui-profile-click-change-image")).clicked() {
            *pick_picture = Some((PictureSlot::Pick(w.id), snapshot));
        }
    } else if picture.on_hover_text(aurora_i18n::tr!("ui-profile-aurora-big-photo")).clicked() {
        // Same read-only preview as the Aurora profile: no asset id or export.
        w.open_photo(PictureSlot::Pick(w.id), snapshot);
    }
    ui.label(RichText::new(aurora_i18n::tr!("common-name-2")).size(12.0).strong().color(p.ink));
    if let (true, Some((e, _))) = (own, w.pick_edit.as_mut()) {
        ui.add(
            egui::TextEdit::singleline(&mut ByteLimited::new(&mut e.name, PICK_NAME_MAX_BYTES))
                .desired_width(width)
                .char_limit(63),
        );
    } else {
        inset(ui, p, width, 22.0, |ui| {
            ui.label(RichText::new(&name).size(12.5).color(p.ink));
        });
    }
    ui.label(
        RichText::new(aurora_i18n::tr!("common-description"))
            .size(12.0)
            .strong()
            .color(p.ink),
    );
    // The description takes the height the pane has left (follows all),
    // 80 px at the least: the pane's bottom is the bottom of the scroll
    // area it is shown in, less what the rows under the description took
    // at the frame before. The page is then as tall as the pane, never
    // more, so the window does not grow from it (#4986).
    let below_id = ui.scope_id().with(("pick_below", sel));
    let below = ui.ctx().data(|d| d.get_temp::<f32>(below_id)).unwrap_or(PICK_BELOW_GUESS);
    let room = ui.clip_rect().bottom() - ui.cursor().top() - below;
    let desc_h = room.max(PICK_DESC_MIN_H).floor();
    if let (true, Some((e, _))) = (own, w.pick_edit.as_mut()) {
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(("pick_desc", sel))
            .max_width(width)
            .max_height(desc_h)
            .show(ui, |ui| {
                // beside the scroll bar's strip once the text is longer
                let width = ui.available_width();
                let field = ui.add_sized(
                    [width, desc_h],
                    egui::TextEdit::multiline(&mut ByteLimited::new(&mut e.desc, PICK_DESC_MAX_BYTES))
                        .desired_width(width)
                        .char_limit(1023),
                );
                crate::ui::widgets::text_drag_autoscroll(ui, &field);
            });
    } else {
        inset(ui, p, width, desc_h, |ui| {
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt(("pick_desc", sel))
                .max_height(desc_h - 8.0)
                .auto_shrink([false, true])
                .show(ui, |ui| rich(ui, p, emoji, world, want_names, &desc));
        });
    }
    let below_top = ui.cursor().top();
    ui.label(
        RichText::new(aurora_i18n::tr!("ui-profile-location-2"))
            .size(12.0)
            .strong()
            .color(p.ink),
    );
    let location = match (&w.pick_edit, info) {
        (Some((e, _)), _) if own && e.location.is_some() => e.location.clone().unwrap_or_default(),
        (_, Some(i)) if !i.parcel.is_nil() => match world.profiles.parcels.get(&i.parcel) {
            Some(pa) => location_text(&["", &pa.name, &pa.sim_name], pos),
            None => {
                w.ask(i.parcel, NetCommand::ParcelInfoRequest(i.parcel), actions);
                aurora_i18n::tr!("ui-profile-loading-2").to_owned()
            }
        },
        (_, Some(i)) => location_text(&["", &i.sim_name], pos),
        _ => String::new(),
    };
    inset(ui, p, width, 22.0, |ui| {
        ui.add(egui::Label::new(RichText::new(world.rlva_filter_text(&location)).size(12.0).color(p.muted)).truncate());
    });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let has_pos = pos != DVec3::ZERO;
        if ui
            .add_enabled(has_pos, egui::Button::new(aurora_i18n::tr!("ui-profile-show-on-map")))
            .clicked()
        {
            actions.push(ProfileAction::ShowOnMap(pos));
        }
        if ui
            .add_enabled(has_pos, egui::Button::new(aurora_i18n::tr!("common-teleport-2")))
            .clicked()
        {
            actions.push(ProfileAction::Teleport(pos));
        }
        if own
            && ui
                .add_enabled(
                    !world.rlva.has("showloc"),
                    egui::Button::new(aurora_i18n::tr!("ui-profile-set-location")),
                )
                .clicked()
        {
            // onClickSetLocation: our position, parcel and region now
            let here = new_pick(world);
            if let Some((e, _)) = w.pick_edit.as_mut() {
                e.pos = here.pos;
                e.parcel = here.parcel;
                e.location = here.location;
            }
        }
    });
    let mut save = false;
    let mut cancel = false;
    let waiting = w.pick_save_waits();
    if own && let Some((e, base)) = &w.pick_edit {
        widgets::divider(ui, p);
        ui.horizontal(|ui| {
            if e.id.is_nil() {
                if ui.button(aurora_i18n::tr!("ui-profile-create-pick")).clicked() {
                    save = true;
                }
            } else {
                let dirty = e != base;
                if ui
                    .add_enabled(dirty && !waiting, egui::Button::new(aurora_i18n::tr!("ui-profile-save-pick")))
                    .clicked()
                {
                    save = true;
                }
                if ui
                    .add_enabled(dirty, egui::Button::new(aurora_i18n::tr!("common-cancel")))
                    .clicked()
                {
                    cancel = true;
                }
            }
        });
    }
    // what the rows under the description took, for its height at the next
    // frame; a change is drawn again at once
    let taken = (ui.cursor().top() - below_top).max(0.0).ceil();
    if (taken - below).abs() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(below_id, taken));
        ui.ctx().request_discard("pick rows measured");
    }
    if save {
        w.save_pick(actions);
    }
    if cancel {
        w.cancel_pick();
    }
}

#[allow(clippy::too_many_arguments)]
fn classifieds_tab(
    ui: &mut egui::Ui,
    c: &TabCtx,
    emoji: &mut super::emoji::Emoji,
    w: &mut Window,
    want_names: &mut HashSet<Uuid>,
    wanted_images: &mut HashSet<Uuid>,
    actions: &mut Vec<ProfileAction>,
) {
    let (p, world, own) = (c.p, c.world, c.own);
    if !w.classifieds_asked {
        w.classifieds_asked = true;
        actions.push(ProfileAction::Net(NetCommand::ClassifiedsRequest(w.id)));
    }
    if own {
        ui.horizontal(|ui| {
            ui.add_enabled(false, egui::Button::new(aurora_i18n::tr!("ui-profile-new-2")))
                .on_disabled_hover_text(aurora_i18n::tr!("ui-profile-publish-a-classified-listing-paid-coming-soon"));
            if ui
                .add_enabled(w.classified_sel.is_some(), egui::Button::new(aurora_i18n::tr!("common-delete-2")))
                .clicked()
            {
                w.confirm_delete = w.classified_sel;
            }
            if w.asks_delete(w.classified_sel) {
                ui.label(
                    RichText::new(aurora_i18n::tr!("ui-profile-delete-this-classified"))
                        .size(12.0)
                        .color(p.warn),
                );
                if flat_button(ui, p, aurora_i18n::tr!("common-yes")).clicked() {
                    if let Some(id) = w.classified_sel.take() {
                        actions.push(ProfileAction::Net(NetCommand::ClassifiedDelete(id)));
                    }
                    w.confirm_delete = None;
                }
                if flat_button(ui, p, aurora_i18n::tr!("common-no")).clicked() {
                    w.confirm_delete = None;
                }
            }
        });
        ui.add_space(4.0);
    }
    let items = world.profiles.classified_lists.get(&w.id).cloned().unwrap_or_default();
    if items.is_empty() {
        ui.add_space(160.0);
        ui.vertical_centered(|ui| {
            let t = if own {
                aurora_i18n::tr!("ui-profile-you-have-not-created-any-classifieds-click-new-to")
            } else {
                aurora_i18n::tr!("ui-profile-this-user-has-no-classified-listings")
            };
            ui.label(RichText::new(t).size(12.0).color(p.muted));
        });
        return;
    }
    if w.classified_sel.is_none_or(|s| !items.iter().any(|(id, _)| *id == s)) {
        w.classified_sel = items.first().map(|(id, _)| *id);
    }
    let height = ui.available_height() - 12.0;
    ui.horizontal_top(|ui| {
        side_list(ui, p, &items, &mut w.classified_sel, height, "classifieds");
        ui.add_space(6.0);
        ui.vertical(|ui| {
            let Some(sel) = w.classified_sel else {
                return;
            };
            let Some(info) = world.profiles.classifieds.get(&sel) else {
                w.ask(sel, NetCommand::ClassifiedInfoRequest(sel), actions);
                loading(ui, p);
                return;
            };
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt(("classified", sel))
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    classified_detail(ui, c, emoji, w, info, want_names, wanted_images, actions)
                });
        });
    });
}

/// panel_profile_classified.xml (read only).
#[allow(clippy::too_many_arguments)]
fn classified_detail(
    ui: &mut egui::Ui,
    c: &TabCtx,
    emoji: &mut super::emoji::Emoji,
    w: &mut Window,
    info: &aurora_net::ClassifiedInfo,
    want_names: &mut HashSet<Uuid>,
    wanted_images: &mut HashSet<Uuid>,
    actions: &mut Vec<ProfileAction>,
) {
    let (p, world) = (c.p, c.world);
    let width = (ui.available_width() - 12.0).min(280.0);
    if !info.snapshot.is_nil() {
        wanted_images.insert(info.snapshot);
    }
    if widgets::picture(
        ui,
        p,
        c.images.get(&info.snapshot),
        Vec2::new(width, width * 161.0 / 260.0),
        "user-filled",
        "",
    )
    .on_hover_text(aurora_i18n::tr!("ui-profile-aurora-big-photo"))
    .clicked()
    {
        w.open_photo(PictureSlot::Classified(w.id), info.snapshot);
    }
    ui.label(RichText::new(&info.name).size(14.0).strong().color(p.ink));
    let row = |ui: &mut egui::Ui, label: &str, value: &str| {
        ui.horizontal_top(|ui| {
            ui.add_sized([110.0, 16.0], egui::Label::new(RichText::new(label).size(12.0).color(p.muted)));
            ui.add(egui::Label::new(RichText::new(value).size(12.0).color(p.ink)).wrap());
        });
    };
    row(
        ui,
        aurora_i18n::tr!("ui-profile-location"),
        &world.rlva_filter_text(&location_text(&[&info.parcel_name, &info.sim_name], info.pos_global)),
    );
    row(
        ui,
        aurora_i18n::tr!("ui-profile-content-type"),
        profiles::classified_maturity(info.flags),
    );
    row(ui, aurora_i18n::tr!("common-category"), &world.classified_category(info.category));
    row(
        ui,
        aurora_i18n::tr!("ui-profile-creation-date"),
        &profiles::slt_date(info.creation_date),
    );
    row(
        ui,
        aurora_i18n::tr!("ui-profile-listing-cost"),
        &format!("{}{}", aurora_i18n::currency(), info.price),
    );
    if c.own {
        let renew = info.flags & aurora_net::profile::classified_flags::AUTO_RENEW != 0;
        row(
            ui,
            aurora_i18n::tr!("ui-profile-auto-renew"),
            if renew {
                aurora_i18n::tr!("ui-profile-enabled")
            } else {
                aurora_i18n::tr!("common-disabled")
            },
        );
    }
    ui.label(RichText::new(aurora_i18n::tr!("common-description")).size(12.0).color(p.muted));
    rich(ui, p, emoji, world, want_names, &info.desc);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button(aurora_i18n::tr!("common-teleport-2")).clicked() {
            actions.push(ProfileAction::Teleport(info.pos_global));
        }
        if ui.button(aurora_i18n::tr!("common-map")).clicked() {
            actions.push(ProfileAction::ShowOnMap(info.pos_global));
        }
        if c.own {
            ui.add_enabled(false, egui::Button::new(aurora_i18n::tr!("common-edit")))
                .on_disabled_hover_text(aurora_i18n::tr!("ui-profile-coming-soon"));
        }
    });
}

/// panel_profile_firstlife.xml.
#[allow(clippy::too_many_arguments)]
fn first_life_tab(
    ui: &mut egui::Ui,
    c: &TabCtx,
    emoji: &mut super::emoji::Emoji,
    w: &mut Window,
    profile: Option<&AvatarProfile>,
    want_names: &mut HashSet<Uuid>,
    wanted_images: &mut HashSet<Uuid>,
    actions: &mut Vec<ProfileAction>,
    pick_picture: &mut Option<(PictureSlot, Uuid)>,
) {
    let p = c.p;
    let Some(pr) = profile else {
        loading(ui, p);
        return;
    };
    if !pr.fl_image.is_nil() {
        wanted_images.insert(pr.fl_image);
    }
    ui.horizontal_top(|ui| {
        let r = widgets::picture(
            ui,
            p,
            c.images.get(&pr.fl_image),
            Vec2::splat(200.0),
            "user-filled",
            aurora_i18n::tr!("ui-profile-rl-picture"),
        );
        if c.own {
            if r.on_hover_text(aurora_i18n::tr!("ui-profile-click-change-image")).clicked() {
                *pick_picture = Some((PictureSlot::FirstLife, pr.fl_image));
            }
        } else if !pr.fl_image.is_nil() && r.on_hover_text(aurora_i18n::tr!("ui-profile-aurora-big-photo")).clicked() {
            w.open_photo(PictureSlot::FirstLife, pr.fl_image);
        }
        if c.own {
            ui.add_space(70.0);
            ui.vertical(|ui| {
                ui.add_space(45.0);
                let size = Vec2::new(120.0, 20.0);
                ui.add_enabled(false, egui::Button::new(aurora_i18n::tr!("ui-profile-load-image")).min_size(size))
                    .on_disabled_hover_text(aurora_i18n::tr!("ui-profile-coming-soon"));
                if ui
                    .add(egui::Button::new(aurora_i18n::tr!("ui-profile-change-image")).min_size(size))
                    .clicked()
                {
                    *pick_picture = Some((PictureSlot::FirstLife, pr.fl_image));
                }
                if ui
                    .add_enabled(
                        !pr.fl_image.is_nil(),
                        egui::Button::new(aurora_i18n::tr!("ui-profile-remove-image")).min_size(size),
                    )
                    .clicked()
                {
                    actions.push(ProfileAction::Save {
                        target: w.id,
                        data: llsd_map! { "fl_image_id" => Uuid::nil() },
                    });
                }
                ui.horizontal(|ui| {
                    ui.add_space(50.0);
                    preview_toggle(ui, p, &mut w.fl_preview);
                });
            });
        }
    });
    ui.add_space(10.0);
    let h = (ui.available_height() - if c.own { 44.0 } else { 16.0 }).max(60.0);
    let width = ui.available_width() - 8.0;
    text_area(
        ui,
        p,
        emoji,
        c.world,
        want_names,
        &mut w.fl_about,
        c.own && !w.fl_preview,
        Vec2::new(width, h),
        65_000,
        egui::Id::unique(("fl_about", w.id)),
    );
    if c.own {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if save_buttons(ui, p, &mut w.fl_about) {
                actions.push(ProfileAction::Save {
                    target: w.id,
                    data: llsd_map! { "fl_about_text" => w.fl_about.text.clone() },
                });
            }
        });
    }
}

/// panel_profile_notes.xml: private notes, stored by the server.
fn notes_tab(ui: &mut egui::Ui, c: &TabCtx, w: &mut Window, profile: Option<&AvatarProfile>, actions: &mut Vec<ProfileAction>) {
    let p = c.p;
    ui.label(
        RichText::new(aurora_i18n::tr!("ui-profile-take-notes-about-this-person-nobody-else-can-see"))
            .size(12.0)
            .strong()
            .color(p.ink),
    );
    ui.add_space(4.0);
    if profile.is_none() {
        loading(ui, p);
        return;
    }
    let size = Vec2::new(ui.available_width() - 8.0, (ui.available_height() - 44.0).max(60.0));
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt(("notes", w.id))
        .max_width(size.x)
        .max_height(size.y)
        .min_scrolled_height(size.y)
        .show(ui, |ui| {
            // beside the scroll bar's strip once the notes are longer
            let width = ui.available_width();
            let field = ui.add_sized(
                [width, size.y],
                egui::TextEdit::multiline(&mut w.notes.text).desired_width(width).char_limit(65_530),
            );
            crate::ui::widgets::text_drag_autoscroll(ui, &field);
        });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if save_buttons(ui, p, &mut w.notes) {
            actions.push(ProfileAction::Save {
                target: w.id,
                data: llsd_map! { "notes" => w.notes.text.clone() },
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Rights window: a box ticked in one frame and OK clicked in a later
    /// one send the change, the right to modify our objects asked first.
    #[test]
    fn the_rights_window_sends_what_was_ticked() {
        let friend = Uuid::from_u128(1);
        let sent = |given, edited| {
            rights_actions(friend, given, edited)
                .into_iter()
                .map(|action| match action {
                    ProfileAction::Net(NetCommand::GrantUserRights { friend: to, rights }) if to == friend => (rights, None),
                    ProfileAction::ModifyRights { friend: to, rights, grant } if to == friend => (rights, Some(grant)),
                    _ => panic!("another action"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(sent(1, 1), []);
        assert_eq!(sent(1, 0), [(0, None)], "the online status taken back");
        assert_eq!(sent(1, 5), [(5, Some(true))], "the objects: asked, not sent");
        assert_eq!(sent(5, 1), [(1, Some(false))]);
        assert_eq!(sent(1, 7), [(3, None), (7, Some(true))], "the map at once, the objects asked");
    }

    /// Ticking a box, then OK in the frames after it, as a user does.
    #[test]
    fn ok_in_the_rights_window_compares_with_what_the_friend_has() {
        use crate::ui::widgets::elide_tests::Frames;
        use egui::{Event, Modifiers, PointerButton};

        let p = crate::theme::Theme::default().palette();
        let friend = Uuid::from_u128(1);
        let mut frames = Frames::new();
        let mut edited = Some(1);
        let mut actions = Vec::new();
        for label in [aurora_i18n::tr!("ui-profile-see-when-i-am-online"), aurora_i18n::tr!("common-ok")] {
            let mut draw = |ui: &mut egui::Ui| {
                if let Some(rights) = edited {
                    edited = rights_dialog(ui.ctx(), &p, friend, "Jane Doe", 1, rights, &mut actions);
                }
            };
            for _ in 0..3 {
                frames.run(Vec::new(), &mut draw);
            }
            let at = frames
                .run(Vec::new(), &mut draw)
                .iter()
                .find(|t| t.source == label)
                .expect("the control's text")
                .rect
                .center();
            for pressed in [true, false] {
                let click = Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                frames.run(vec![Event::PointerMoved(at), click], &mut draw);
            }
        }
        assert_eq!(edited, None, "OK closed the window");
        assert!(matches!(
            actions[..],
            [ProfileAction::Net(NetCommand::GrantUserRights { rights: 0, .. })]
        ));
    }

    #[test]
    fn profile_rich_text_copies_colour_emoji() {
        use crate::ui::widgets::elide_tests::Frames;
        use egui::{Event, Key, Modifiers, PointerButton};

        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let p = crate::theme::Theme::default().palette();
        let mut emoji = super::super::emoji::Emoji::load();
        assert!(emoji.has('😀') && emoji.has('🐺'), "the colour emoji font is loaded");
        for text in ["Before 😀 after 🐺 end", "Before 😀 after\n\nAnother 🐺 line"] {
            let mut frames = Frames::new();
            let mut names = HashSet::new();
            let mut draw = |ui: &mut egui::Ui| rich(ui, &p, &mut emoji, &world, &mut names, text);
            frames.run(Vec::new(), &mut draw);
            let texts = frames.run(Vec::new(), &mut draw);
            let at = texts
                .iter()
                .find(|t| t.source.starts_with("Before"))
                .expect("profile text")
                .rect
                .center();
            for pressed in [true, false] {
                frames.run(
                    vec![
                        Event::PointerMoved(at),
                        Event::PointerButton {
                            pos: at,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    &mut draw,
                );
            }
            frames.run(
                vec![Event::Key {
                    key: Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                }],
                &mut draw,
            );
            let (_, output) = frames.run_with_output(vec![Event::Copy], &mut draw);
            assert!(
                output
                    .commands
                    .iter()
                    .any(|c| matches!(c, egui::OutputCommand::CopyText(s) if s == text)),
                "copy must retain the entire profile including emoji and paragraph breaks: {text:?}, got {:?}",
                output.commands
            );
        }
    }

    /// New with picks already listed: the draft is listed in the same
    /// frame, so the selection stays on it instead of going back to the
    /// first pick (#4685).
    #[test]
    fn new_pick_stays_selected_beside_existing_picks() {
        let picks = vec![
            (Uuid::from_u128(1), "Beach".to_string()),
            (Uuid::from_u128(2), "Workshop".to_string()),
        ];
        let draft = PickEdit {
            name: "New pick".into(),
            ..PickEdit::default()
        };
        let items = pick_items(&picks, Some(&draft));
        assert_eq!(items.last(), Some(&(Uuid::nil(), "New pick".to_string())));
        assert_eq!(listed_pick_sel(Some(Uuid::nil()), &items), Some(Uuid::nil()));
        // without the draft (dropped or saved), the first pick is shown
        let items = pick_items(&picks, None);
        assert_eq!(listed_pick_sel(Some(Uuid::nil()), &items), Some(Uuid::from_u128(1)));
        assert_eq!(listed_pick_sel(Some(Uuid::from_u128(2)), &items), Some(Uuid::from_u128(2)));
        assert_eq!(listed_pick_sel(None, &[]), None);
    }

    /// One frame of our classic Picks tab with two picks, New clicked
    /// (the demo's click, on the button's own path): the draft is selected
    /// and kept, not replaced by the first pick (#4685).
    #[test]
    fn classic_new_pick_beside_existing_picks_is_selected() {
        use crate::ui::widgets::elide_tests::Frames;
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(4685);
        world.profiles.merge_picks(
            world.agent_id,
            vec![(Uuid::from_u128(1), "Beach".into()), (Uuid::from_u128(2), "Workshop".into())],
        );
        let p = crate::theme::Theme::default().palette();
        let mut emoji = super::super::emoji::Emoji::load();
        let images = HashMap::new();
        let c = TabCtx {
            p: &p,
            world: &world,
            images: &images,
            own: true,
        };
        let mut w = Window::new(world.agent_id);
        w.tab = TAB_PICKS;
        w.demo_new_pick = true;
        let mut actions = Vec::new();
        Frames::new().run(Vec::new(), &mut |ui: &mut egui::Ui| {
            picks_tab(
                ui,
                &c,
                &mut emoji,
                &mut w,
                &mut HashSet::new(),
                &mut HashSet::new(),
                &mut actions,
                &mut None,
            );
        });
        assert!(!w.demo_new_pick, "New was clicked");
        assert_eq!(w.pick_sel, Some(Uuid::nil()));
        assert!(w.pick_edit.as_ref().is_some_and(|(e, _)| e.id.is_nil()), "the draft is kept");
    }

    fn place_pick() -> NewPick {
        NewPick::of_parcel(
            &ParcelSummary {
                id: Uuid::from_u128(71),
                name: "Lighthouse".into(),
                desc: "By the sea".into(),
                sim_name: "Aurora Demo".into(),
                snapshot: Uuid::from_u128(72),
                ..Default::default()
            },
            DVec3::new(256_010.0, 256_020.0, 30.0),
        )
    }

    /// "Create pick" of a place: our profile opens on its Picks tab with the
    /// place filled in, and nothing is sent before Save.
    #[test]
    fn a_pick_asked_from_a_place_starts_unsaved_on_the_picks_tab() {
        for classic in [false, true] {
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let me = Uuid::from_u128(4685);
            world.agent_id = me;
            let mut ui = ProfileUi::default();
            ui.create_pick(&mut world, place_pick());
            let w = &mut ui.windows[0];
            assert!(w.id == me && w.open && w.tab == TAB_PICKS);
            // our picks are not known yet: the limit cannot be checked
            assert!(w.start_asked_pick(&world, classic, std::time::Instant::now()));
            assert!(w.pick_edit.is_none());
            world.profiles.merge_picks(me, vec![(Uuid::from_u128(1), "Beach".into())]);
            for id in world.profiles.take_requests() {
                world.profiles.insert(AvatarProfile {
                    id,
                    picks: vec![(Uuid::from_u128(1), "Beach".into())],
                    ..Default::default()
                });
            }
            let w = &mut ui.windows[0];
            assert!(w.start_asked_pick(&world, classic, std::time::Instant::now()));
            let (edit, base) = w.pick_edit.clone().expect("the draft");
            assert!(edit.id.is_nil() && edit != base);
            assert_eq!(w.pick_sel, Some(Uuid::nil()));
            assert_eq!(w.editing, !classic);
            assert_eq!((edit.name.as_str(), edit.desc.as_str()), ("Lighthouse", "By the sea"));
            assert_eq!((edit.parcel, edit.snapshot), (Uuid::from_u128(71), Uuid::from_u128(72)));
            assert_eq!(edit.pos, DVec3::new(256_010.0, 256_020.0, 30.0));
            assert!(edit.location.is_some_and(|text| text.contains("Lighthouse, Aurora Demo")));
            // Save sends that parcel, not a nil one the simulator would
            // replace by the agent's
            let mut actions = Vec::new();
            assert!(w.save_pick(&mut actions));
            assert!(
                matches!(&actions[0], ProfileAction::Net(NetCommand::PickUpdate(pick)) if pick.parcel == Uuid::from_u128(71) && !pick.id.is_nil())
            );
        }
    }

    #[test]
    fn a_pick_asked_from_a_place_waits_for_unsaved_work_and_stops_at_the_limit() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let me = Uuid::from_u128(4685);
        world.agent_id = me;
        let picks = |n: u128| (1..=n).map(|i| (Uuid::from_u128(i), format!("Pick {i}"))).collect::<Vec<_>>();
        assert!(!can_create_pick(&world), "our picks are not known");
        world.profiles.merge_picks(me, picks(9));
        let mut w = Window::new(me);
        // another pick being written is kept, the new one comes after it
        let unsaved = PickEdit {
            name: "Unsaved".into(),
            ..Default::default()
        };
        w.pick_edit = Some((unsaved, PickEdit::default()));
        let now = std::time::Instant::now();
        w.new_pick = Some((place_pick(), now));
        assert!(w.start_asked_pick(&world, false, now));
        assert_eq!(w.pick_edit.as_ref().unwrap().0.name, "Unsaved");
        w.pick_edit = None;
        assert!(w.start_asked_pick(&world, false, now));
        assert_eq!(w.pick_edit.take().unwrap().0.name, "Lighthouse");
        // the account's limit (10 without a login answer)
        assert!(can_create_pick(&world));
        world.profiles.merge_picks(me, picks(10));
        assert!(!can_create_pick(&world));
        w.new_pick = Some((place_pick(), now));
        assert!(!w.start_asked_pick(&world, false, now), "it says so");
        assert!(w.pick_edit.is_none() && w.new_pick.is_none());
        world.profiles.merge_picks(me, picks(1));
        // closed before it started: nothing waits for the next opening
        w.new_pick = Some((place_pick(), now));
        w.open = false;
        assert!(w.start_asked_pick(&world, false, now));
        assert!(w.new_pick.is_none());
        // RLVa @showloc, on then off
        world.rlva.configure(true);
        let mut say = |message: &str| {
            assert!(world.rlva.receive(&aurora_net::ChatMessage {
                from_name: "RLVa fixture".into(),
                source_id: Uuid::from_u128(900),
                owner_id: me,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: message.into(),
            }));
            can_create_pick(&world)
        };
        assert!(!say("@showloc=n"));
        assert!(say("@showloc=y"));
        // a parcel without a name takes the region's
        let nameless = ParcelSummary {
            sim_name: "Aurora Demo".into(),
            ..Default::default()
        };
        assert_eq!(NewPick::of_parcel(&nameless, DVec3::ZERO).name, "Aurora Demo");
    }

    #[test]
    fn classic_profile_double_click_opens_member_and_nonmember_groups() {
        use crate::ui::widgets::elide_tests::{Frames, painted};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(4516);
        let p = crate::theme::Theme::default().palette();
        let mut emoji = super::super::emoji::Emoji::load();
        let images = HashMap::new();
        for (resident, member) in [(world.agent_id, true), (Uuid::from_u128(4517), false)] {
            let id = Uuid::from_u128(resident.as_u128() + 10);
            let name = "Builders";
            world.profiles.merge_groups(
                resident,
                vec![aurora_net::profile::ProfileGroup {
                    id,
                    name: name.into(),
                    insignia: Uuid::nil(),
                }],
            );
            if member {
                world.groups.groups.push(aurora_net::GroupMembership {
                    id,
                    name: name.into(),
                    insignia: Uuid::nil(),
                    powers: 0,
                    accept_notices: false,
                    list_in_profile: true,
                    contribution: 0,
                });
            }
            let c = TabCtx {
                p: &p,
                world: &world,
                images: &images,
                own: resident == world.agent_id,
            };
            let mut w = Window::new(resident);
            let mut actions = Vec::new();
            let mut draw = |ui: &mut egui::Ui| {
                second_life_tab(
                    ui,
                    &c,
                    &mut emoji,
                    &images,
                    &mut w,
                    "Resident",
                    &mut HashSet::new(),
                    &mut HashSet::new(),
                    &mut actions,
                    &mut None,
                );
            };
            let mut frames = Frames::new();
            frames.run(Vec::new(), &mut draw);
            let texts = frames.run(Vec::new(), &mut draw);
            let pos = painted(&texts, name).rect.center();
            for pressed in [true, false, true, false] {
                frames.run(
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    &mut draw,
                );
            }
            assert_eq!(
                super::super::group_profile::take_open_request(&frames.ctx),
                Some(id),
                "member {member}"
            );
            assert!(!actions.iter().any(|a| matches!(a, ProfileAction::GroupChat(_))));
        }
    }

    #[test]
    fn classic_pick_and_classified_pictures_open_the_read_only_preview() {
        use crate::ui::widgets::elide_tests::Frames;
        let p = crate::theme::Theme::default().palette();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let snapshot = Uuid::from_u128(3869);
        let pick = PickInfo {
            id: Uuid::from_u128(3870),
            parcel: Uuid::from_u128(3871),
            snapshot,
            ..Default::default()
        };
        world.profiles.picks.insert(pick.id, pick.clone());
        world.profiles.parcels.insert(
            pick.parcel,
            aurora_net::ParcelSummary {
                id: pick.parcel,
                ..Default::default()
            },
        );
        let classified = aurora_net::ClassifiedInfo {
            snapshot,
            ..Default::default()
        };
        let mut emoji = super::super::emoji::Emoji::load();
        let images = HashMap::new();
        let c = TabCtx {
            p: &p,
            world: &world,
            images: &images,
            own: false,
        };
        for is_pick in [true, false] {
            let mut frames = Frames::new();
            let mut w = Window::new(Uuid::from_u128(3868));
            let mut names = HashSet::new();
            let mut wanted = HashSet::new();
            let mut actions = Vec::new();
            let mut draw = |ui: &mut egui::Ui| {
                let mut child = ui
                    .new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(egui::pos2(40.0, 40.0), Vec2::new(300.0, 700.0))));
                if is_pick {
                    pick_detail(
                        &mut child,
                        &c,
                        &mut emoji,
                        &mut w,
                        pick.id,
                        &mut names,
                        &mut wanted,
                        &mut actions,
                        &mut None,
                    );
                } else {
                    classified_detail(
                        &mut child,
                        &c,
                        &mut emoji,
                        &mut w,
                        &classified,
                        &mut names,
                        &mut wanted,
                        &mut actions,
                    );
                }
            };
            frames.run(Vec::new(), &mut draw);
            let pos = egui::pos2(100.0, 100.0);
            for pressed in [true, false] {
                frames.run(
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    &mut draw,
                );
            }
            let photo = w.photo.expect("click opens the preview");
            assert_eq!(photo.asset, snapshot);
            assert!(matches!(
                (is_pick, photo.slot),
                (true, PictureSlot::Pick(_)) | (false, PictureSlot::Classified(_))
            ));
            assert!(actions.is_empty(), "viewing a photo sends no command");
        }
    }

    /// The picture of our own pick opens the picker, like Firestorm's
    /// pick_snapshot, and the choice goes into that pick's draft only (#7048).
    #[test]
    fn classic_own_pick_picture_opens_the_picker_for_that_pick_only() {
        use crate::ui::widgets::elide_tests::Frames;
        let p = crate::theme::Theme::default().palette();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(7048);
        let old = Uuid::from_u128(1);
        let pick = PickInfo {
            id: Uuid::from_u128(2),
            creator: world.agent_id,
            parcel: Uuid::from_u128(3),
            snapshot: old,
            ..Default::default()
        };
        world.profiles.picks.insert(pick.id, pick.clone());
        world.profiles.parcels.insert(pick.parcel, Default::default());
        let mut emoji = super::super::emoji::Emoji::load();
        let images = HashMap::new();
        let c = TabCtx {
            p: &p,
            world: &world,
            images: &images,
            own: true,
        };
        let mut frames = Frames::new();
        let mut w = Window::new(world.agent_id);
        let mut asked = None;
        let pos = egui::pos2(100.0, 100.0);
        let press = |pressed| {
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
        for events in [Vec::new(), press(true), press(false)] {
            frames.run(events, &mut |ui: &mut egui::Ui| {
                let area = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), Vec2::new(300.0, 700.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
                let (mut names, mut wanted, mut actions) = (HashSet::new(), HashSet::new(), Vec::new());
                pick_detail(
                    &mut child,
                    &c,
                    &mut emoji,
                    &mut w,
                    pick.id,
                    &mut names,
                    &mut wanted,
                    &mut actions,
                    &mut asked,
                );
            });
        }
        let (slot, current) = asked.expect("the click asks for the picker");
        assert!(matches!(slot, PictureSlot::Pick(id) if id == world.agent_id));
        assert_eq!(current, old);
        assert!(w.photo.is_none(), "no read-only preview over it");

        // the picker stays with its pick and closes once the draft moved on
        let ctx = egui::Context::default();
        let draft = w.pick_edit.clone().expect("our pick is edited in a copy");
        let mut ui = ProfileUi {
            windows: vec![w],
            ..Default::default()
        };
        let open = |ui: &mut ProfileUi| {
            ui.windows[0].pick_edit = Some(draft.clone());
            ui.open_picker(slot, old);
            ui.close_stale_picker(&ctx);
            assert!(ui.picker.open, "still its pick");
        };
        open(&mut ui);
        let chosen = Uuid::from_u128(8);
        assert!(ui.picture_chosen(chosen, world.agent_id).is_none(), "sent with Save pick only");
        assert_eq!(ui.windows[0].pick_edit.as_ref().unwrap().0.snapshot, chosen);
        ui.close_stale_picker(&ctx);
        assert!(ui.picker.open, "our own choice keeps the picker open");
        ui.windows[0].pick_edit.as_mut().unwrap().0.id = Uuid::from_u128(9);
        ui.close_stale_picker(&ctx);
        assert!(!ui.picker.open, "another pick is selected");
        open(&mut ui);
        ui.windows[0].pick_edit.as_mut().unwrap().0.snapshot = Uuid::from_u128(9);
        ui.close_stale_picker(&ctx);
        assert!(!ui.picker.open, "Cancel put another picture back");
        open(&mut ui);
        ui.windows[0].pick_edit = None;
        ui.close_stale_picker(&ctx);
        assert!(!ui.picker.open, "the draft is gone");
    }

    /// Save and Cancel end the edit the image picker was opened for, also when
    /// they leave the pick's picture as it is: the picker closes with it. The
    /// classic window's own buttons are clicked, then the Aurora window's bar.
    #[test]
    fn save_and_cancel_close_the_image_picker_of_a_pick_with_the_same_picture() {
        use crate::ui::widgets::elide_tests::Frames;
        let p = crate::theme::Theme::default().palette();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(7048);
        let pick = PickInfo {
            id: Uuid::from_u128(2),
            creator: world.agent_id,
            parcel: Uuid::from_u128(3),
            snapshot: Uuid::from_u128(1),
            name: "Old name".into(),
            ..Default::default()
        };
        world.profiles.picks.insert(pick.id, pick.clone());
        world.profiles.parcels.insert(pick.parcel, Default::default());
        let mut emoji = super::super::emoji::Emoji::load();
        let images = HashMap::new();
        let c = TabCtx {
            p: &p,
            world: &world,
            images: &images,
            own: true,
        };
        let ctx = egui::Context::default();
        // the picker open on our pick, whose name alone was then changed
        let edited = || {
            let mut w = Window::new(world.agent_id);
            w.follow_pick(&pick);
            let mut ui = ProfileUi {
                windows: vec![w],
                ..Default::default()
            };
            ui.open_picker(PictureSlot::Pick(world.agent_id), pick.snapshot);
            ui.windows[0].pick_edit.as_mut().unwrap().0.name = "New name".into();
            ui.close_stale_picker(&ctx);
            assert!(ui.picker.open, "typing in the pick keeps its picker");
            ui
        };
        let closed = |ui: &mut ProfileUi, name: &str, by: &str| {
            let (e, base) = ui.windows[0].pick_edit.clone().expect("the pick is still shown");
            assert!(e == base && e.name == name && e.snapshot == pick.snapshot, "{by} did its work");
            ui.close_stale_picker(&ctx);
            assert!(!ui.picker.open, "{by} ends the edit");
        };

        for (label, name) in [
            (aurora_i18n::tr!("ui-profile-save-pick"), "New name"),
            (aurora_i18n::tr!("common-cancel"), "Old name"),
        ] {
            let mut ui = edited();
            let mut frames = Frames::new();
            let mut frame = |events: Vec<egui::Event>| {
                frames.shapes(events, |root: &mut egui::Ui| {
                    let area = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), Vec2::new(300.0, 700.0));
                    let mut child = root.new_child(egui::UiBuilder::new().max_rect(area));
                    pick_detail(
                        &mut child,
                        &c,
                        &mut emoji,
                        &mut ui.windows[0],
                        pick.id,
                        &mut HashSet::new(),
                        &mut HashSet::new(),
                        &mut Vec::new(),
                        &mut None,
                    );
                })
            };
            frame(Vec::new());
            let pos = frame(Vec::new())
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + Vec2::new(3.0, 5.0)),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no button {label}"));
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            closed(&mut ui, name, label);
        }

        let mut ui = edited();
        assert!(save_all(&mut ui.windows[0], None, &mut Vec::new()));
        closed(&mut ui, "New name", "the bar's Save");
        let mut ui = edited();
        aurora::revert(&mut ui.windows[0]);
        closed(&mut ui, "Old name", "the bar's Cancel");
    }

    /// A profile asked for from a place that names its resident (a group's
    /// founder, a conversation) opens under RLVa's `@shownames`; one asked
    /// for from the world around us does not (issue #3547).
    #[test]
    fn a_profile_asked_from_a_place_that_names_the_resident_opens_under_shownames() {
        let ctx = egui::Context::default();
        let id = Uuid::from_u128(0x35475);
        request_open_in(&ctx, NameScope::Roster, id);
        assert_eq!(take_open_request_in(&ctx), Some((NameScope::Roster, id)));
        request_open(&ctx, id);
        assert_eq!(take_open_request_in(&ctx), Some((NameScope::World, id)));
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.rlva.configure(true);
        world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Privacy fixture".into(),
            source_id: Uuid::from_u128(1),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@shownames=n".into(),
        }));
        let mut ui = ProfileUi::default();
        ui.open_in(&mut world, NameScope::World, id);
        assert!(ui.windows.is_empty(), "the world's name is hidden");
        ui.open_in(&mut world, NameScope::Roster, id);
        assert_eq!(ui.windows.len(), 1, "a group's founder opens");
    }

    /// Inventory released on another resident's profile gives it to them, in
    /// both styles, wherever on the window; never on our own, nor beside it
    /// (#991).
    #[test]
    fn inventory_dropped_on_a_residents_profile_window_gives_it() {
        use crate::ui::inventory::InvDrag;
        let p = crate::theme::Theme::default().palette();
        let mut emoji = super::super::emoji::Emoji::load();
        let browser = crate::media::browser_settings(std::path::Path::new("."), "fr", &Default::default());
        let web = WebContext {
            paths: None,
            browser: &browser,
            cookie: None,
            profile_base: None,
        };
        let (pics, images) = (HashMap::new(), HashMap::new());
        let item = Uuid::from_u128(8100);
        let other = Uuid::from_u128(0xF00D);
        for classic in [false, true] {
            for (to, gives) in [(other, true), (Uuid::from_u128(0xA6E7), false)] {
                let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
                world.agent_id = Uuid::from_u128(0xA6E7);
                let mut ui = ProfileUi::default();
                ui.open(&mut world, to);
                let ctx = egui::Context::default();
                // a frame's actions, and where the window then stands
                let mut frame = |events: Vec<egui::Event>| {
                    let mut want_names = HashSet::new();
                    let mut actions = Vec::new();
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
                            events,
                            ..Default::default()
                        },
                        |ui_| {
                            actions = ui.show(
                                ui_.ctx(),
                                &p,
                                &mut emoji,
                                &pics,
                                &images,
                                &mut world,
                                &mut want_names,
                                &web,
                                classic,
                                true,
                            )
                        },
                    );
                    output.textures_delta.clear();
                    (actions, ui.demo_window_rect(&ctx))
                };
                let mut rect = None;
                for _ in 0..3 {
                    rect = frame(Vec::new()).1;
                }
                let rect = rect.expect("the profile window");
                let beside = egui::pos2(rect.left() / 2.0, rect.center().y);
                for (pos, on_window) in [(beside, false), (rect.center(), true), (rect.left_top() + Vec2::splat(4.0), true)] {
                    egui::DragAndDrop::set_payload(&ctx, InvDrag(item));
                    let mut events = vec![egui::Event::PointerMoved(pos)];
                    assert!(!frame(events.clone()).0.iter().any(|a| matches!(a, ProfileAction::Give { .. })));
                    events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: Default::default(),
                    });
                    let given = frame(events)
                        .0
                        .into_iter()
                        .any(|a| matches!(a, ProfileAction::Give { to: t, items } if t == to && items == [item]));
                    assert_eq!(given, gives && on_window, "classic {classic}, to {to}, at {pos:?}");
                    egui::DragAndDrop::clear_payload(&ctx);
                }
            }
        }
    }

    #[test]
    fn the_picks_button_opens_our_profile_on_picks_and_closes_it_there() {
        let ctx = egui::Context::default();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let me = Uuid::from_u128(1);
        world.agent_id = me;
        for classic in [false, true] {
            let win_id = if classic { format!("profile-{me}") } else { aurora::window_id(me) };
            let mut ui = ProfileUi::default();
            ui.toggle_picks(&ctx, &mut world, classic);
            assert!(ui.picks_shown(me), "classic {classic}: opens on Picks");
            // another tab shown: the button switches to Picks, the window stays
            ui.windows[0].tab = TAB_SL;
            ui.toggle_picks(&ctx, &mut world, classic);
            assert!(ui.picks_shown(me), "classic {classic}: switches to Picks");
            // minimized on Picks: it expands rather than closes
            crate::ui::widgets::minimize_floater(&ctx, &win_id);
            ui.toggle_picks(&ctx, &mut world, classic);
            assert!(ui.picks_shown(me), "classic {classic}: a minimized profile expands");
            ctx.data_mut(|d| d.insert_persisted(egui::Id::unique((win_id.as_str(), "minimized")), false));
            // shown on Picks: a second press closes it
            ui.toggle_picks(&ctx, &mut world, classic);
            assert!(!ui.picks_shown(me) && !ui.windows[0].open, "classic {classic}: closes");
            // unsaved edits: the profile stays, raised with its question
            ui.toggle_picks(&ctx, &mut world, classic);
            ui.windows[0].raise = false;
            ui.windows[0].notes.text = "edited".into();
            ui.toggle_picks(&ctx, &mut world, classic);
            let w = &ui.windows[0];
            assert!(w.open && w.confirm_close && w.raise, "classic {classic}: asks, in front");
        }
    }

    #[test]
    fn classic_profile_map_button_honors_remote_friends_received_rights() {
        use crate::ui::context::{CtxAction, take_requests};
        use crate::ui::widgets::elide_tests::{Frames, painted};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = Uuid::from_u128(7);
        world.social.friends.push(super::super::super::world::social::Friend {
            id,
            online: true,
            rights_given: 3,
            rights_has: 0,
        });
        let p = crate::theme::Theme::default().palette();
        let w = Window::new(id);
        let mut actions = Vec::new();
        let mut frames = Frames::new();
        for (received, online) in [(0, true), (3, true), (0, true), (3, false)] {
            world.social.friends[0].rights_has = received;
            world.social.friends[0].online = online;
            let mut point = egui::Pos2::ZERO;
            for _ in 0..2 {
                let texts = frames.run(Vec::new(), |ui| action_buttons(ui, &p, &world, &w, true, &mut actions));
                point = painted(&texts, aurora_i18n::tr!("ui-profile-show-on-map-2")).rect.center();
            }
            for pressed in [true, false] {
                frames.run(
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    |ui| action_buttons(ui, &p, &world, &w, true, &mut actions),
                );
            }
            let requests = take_requests(&frames.ctx);
            assert_eq!(requests.len(), usize::from(received != 0 && online));
            assert!(requests.iter().all(|a| matches!(a, CtxAction::ShowOnMap(target) if *target == id)));
            assert!(actions.is_empty());
        }
    }

    /// LLPanelProfileSecondLife::updateButtons (indra/newview/llpanelprofile.cpp)
    /// leaves Pay enabled under @pay: the click reaches the pay window's
    /// opening, which is what refuses (`App::open_pay`).
    #[test]
    fn classic_profile_pay_button_stays_enabled_under_rlva_pay() {
        use crate::ui::context::{CtxAction, take_requests};
        use crate::ui::widgets::elide_tests::{Frames, painted};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.rlva.configure(true);
        let id = Uuid::from_u128(7);
        let p = crate::theme::Theme::default().palette();
        let w = Window::new(id);
        let mut actions = Vec::new();
        let mut frames = Frames::new();
        for restricted in [false, true] {
            if restricted {
                assert!(world.rlva.receive(&aurora_net::ChatMessage {
                    from_name: String::new(),
                    source_id: Uuid::from_u128(9000),
                    owner_id: Uuid::from_u128(1),
                    source_type: aurora_net::ChatSourceType::Object,
                    chat_type: aurora_net::ChatType::OwnerSay,
                    region: None,
                    position: glam::Vec3::ZERO,
                    message: "@pay=n".into(),
                }));
            }
            assert_eq!(world.rlva_can_pay(), !restricted);
            let mut point = egui::Pos2::ZERO;
            for _ in 0..2 {
                let texts = frames.run(Vec::new(), |ui| action_buttons(ui, &p, &world, &w, false, &mut actions));
                point = painted(&texts, aurora_i18n::tr!("common-pay")).rect.center();
            }
            for pressed in [true, false] {
                frames.run(
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    |ui| action_buttons(ui, &p, &world, &w, false, &mut actions),
                );
            }
            let requests = take_requests(&frames.ctx);
            assert!(
                matches!(requests.as_slice(), [CtxAction::PayResident(target)] if *target == id),
                "restricted {restricted}: {} request(s)",
                requests.len()
            );
            assert!(actions.is_empty());
        }
    }

    /// LLPanelProfileSecondLife::onCommitMenu (indra/newview/llpanelprofile.cpp):
    /// the button asks for the friendship of a stranger and for the removal
    /// of a friend; both go through the shared actions, which confirm first.
    #[test]
    fn classic_profile_friend_button_adds_a_stranger_and_removes_a_friend() {
        use crate::ui::context::{CtxAction, take_requests};
        use crate::ui::widgets::elide_tests::{Frames, painted};
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = Uuid::from_u128(7);
        let p = crate::theme::Theme::default().palette();
        let w = Window::new(id);
        let mut actions = Vec::new();
        let mut frames = Frames::new();
        for is_friend in [false, true] {
            let label = if is_friend {
                aurora_i18n::tr!("ui-profile-remove-friend")
            } else {
                aurora_i18n::tr!("ui-profile-add-friend")
            };
            let mut point = egui::Pos2::ZERO;
            for _ in 0..2 {
                let texts = frames.run(Vec::new(), |ui| action_buttons(ui, &p, &world, &w, is_friend, &mut actions));
                point = painted(&texts, label).rect.center();
            }
            for pressed in [true, false] {
                frames.run(
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    |ui| action_buttons(ui, &p, &world, &w, is_friend, &mut actions),
                );
            }
            let requests = take_requests(&frames.ctx);
            match requests.as_slice() {
                [CtxAction::RemoveFriend(target)] if is_friend => assert_eq!(*target, id),
                [CtxAction::AddFriend(target)] if !is_friend => assert_eq!(*target, id),
                other => panic!("friend {is_friend}: {} request(s)", other.len()),
            }
            assert!(actions.is_empty());
        }
    }

    #[test]
    fn edit_follows_the_server_until_changed() {
        let mut e = Edit::default();
        e.sync("a");
        assert_eq!((e.text.as_str(), e.dirty()), ("a", false));
        e.text = "ab".into();
        e.sync("c");
        assert_eq!((e.text.as_str(), e.base.as_str()), ("ab", "a"));
        e.text = "a".into();
        e.sync("c");
        assert_eq!(e.text, "c");
    }

    #[test]
    fn editing_pick_contents_preserves_the_saved_parcel_and_position() {
        let mut edit = PickEdit {
            id: Uuid::from_u128(41),
            parcel: Uuid::from_u128(42),
            pos: DVec3::new(300_001.0, 300_002.0, 30.0),
            ..Default::default()
        };
        edit.name = "Changed name".into();
        edit.desc = "Changed description".into();
        edit.snapshot = Uuid::from_u128(43);
        let saved = pick_of(&edit);
        assert_eq!(saved.parcel, Uuid::from_u128(42));
        assert_eq!(saved.pos_global, edit.pos);
        assert_eq!(saved.id, edit.id);
        assert_eq!(saved.snapshot, edit.snapshot);
    }

    /// #4916: the pick's text is limited in bytes, as the Legacy editors
    /// limit it, and cut on a character boundary: styled letters (4 bytes
    /// each) can no longer make a description the simulator refuses.
    #[test]
    fn pick_text_stops_at_the_legacy_byte_limits_on_a_character_boundary() {
        let styled = "\u{1D4D0}"; // MATHEMATICAL BOLD SCRIPT CAPITAL A, 4 bytes
        let mut name = styled.repeat(100);
        let mut desc = styled.repeat(PICK_DESC_MAX_BYTES);
        fit_pick_text(&mut name, &mut desc);
        assert!(
            desc.len() <= PICK_DESC_MAX_BYTES && desc.len() > PICK_DESC_MAX_BYTES - 4,
            "{}",
            desc.len()
        );
        assert!(
            name.len() <= PICK_NAME_MAX_BYTES && name.len() > PICK_NAME_MAX_BYTES - 4,
            "{}",
            name.len()
        );
        assert!(desc.chars().all(|c| c == '\u{1D4D0}') && name.chars().all(|c| c == '\u{1D4D0}'));
        // plain text within the limit is left alone
        let mut plain = "a".repeat(PICK_DESC_MAX_BYTES);
        assert!(!fit_utf8(&mut plain, PICK_DESC_MAX_BYTES));
        assert_eq!(plain.len(), PICK_DESC_MAX_BYTES);
        // whatever the editor let through, the update sent stays within it
        let edit = PickEdit {
            name: styled.repeat(100),
            desc: styled.repeat(PICK_DESC_MAX_BYTES),
            ..Default::default()
        };
        let sent = pick_of(&edit);
        assert!(sent.name.len() <= PICK_NAME_MAX_BYTES && sent.desc.len() <= PICK_DESC_MAX_BYTES);
    }

    /// #4916: a pick this window saved and the simulator never confirmed is
    /// shown as not confirmed, and an edit made since stays held while the
    /// parcel is unknown, after the timeout too: a nil `ParcelID` would make
    /// the simulator take the agent's current parcel (#2016).
    #[test]
    fn a_pick_not_confirmed_in_time_is_shown_so_and_its_edit_waits_for_the_parcel() {
        let id = Uuid::from_u128(4916);
        let t = std::time::Instant::now();
        let saved = Some((id, t));
        assert!(matches!(
            pick_wait_state(saved, id, t + std::time::Duration::from_secs(2)),
            PickWait::Saving(_)
        ));
        assert_eq!(pick_wait_state(saved, id, t + PICK_CONFIRM_WAIT), PickWait::Unconfirmed);
        // a pick this window did not just save keeps the neutral wait
        assert_eq!(pick_wait_state(None, id, t), PickWait::Location);
        assert_eq!(pick_wait_state(Some((Uuid::from_u128(1), t)), id, t), PickWait::Location);

        let mut w = Window::new(Uuid::from_u128(40));
        let info = PickInfo {
            id,
            pos_global: DVec3::new(256_001.0, 256_002.0, 30.0),
            ..Default::default()
        };
        w.follow_pick(&info);
        w.pick_edit.as_mut().unwrap().0.desc = "Edited while waiting".into();
        w.pick_saved_at = Some((id, std::time::Instant::now()));
        assert!(w.pick_save_waits(), "held back while the parcel can still come");
        // not confirmed in time and no reply: still held, and Save sends nothing
        w.pick_saved_at = Some((
            id,
            std::time::Instant::now() - PICK_CONFIRM_WAIT - std::time::Duration::from_secs(1),
        ));
        assert!(w.pick_save_waits(), "still held after the timeout");
        let mut actions = Vec::new();
        assert!(!w.save_pick(&mut actions));
        assert!(actions.is_empty(), "no PickInfoUpdate with a nil parcel: {} actions", actions.len());
        assert!(w.pick_edit.as_ref().unwrap().0.location.is_none(), "not turned into a move");
        // a late reply gives its parcel, which the next save carries
        let parcel = Uuid::from_u128(4917);
        w.follow_pick(&PickInfo { parcel, ..info.clone() });
        assert!(!w.pick_save_waits());
        assert!(w.save_pick(&mut actions));
        assert!(
            matches!(&actions[..], [ProfileAction::Net(NetCommand::PickUpdate(pick))]
                if pick.id == id && pick.parcel == parcel && pick.desc == "Edited while waiting" && pick.pos_global == info.pos_global),
            "one content update with the replied parcel, no relocation request: {} actions",
            actions.len()
        );
    }

    /// #4916: the pick editors limit their text in bytes at the insertion,
    /// as LLTextEditor::addChar refuses a keystroke past
    /// mMaxTextByteLength: typing into a full text keeps its end, and a
    /// paste is cut to whole characters that fit.
    #[test]
    fn a_full_pick_text_refuses_what_does_not_fit_and_keeps_its_end() {
        use egui::TextBuffer as _;
        use egui::text::CharIndex;
        // a full description ending on a word: a letter typed in the middle
        // is refused, nothing is cut at the end
        let mut desc = format!("{}END", "a".repeat(PICK_DESC_MAX_BYTES - 3));
        let full = desc.clone();
        let mut buf = ByteLimited::new(&mut desc, PICK_DESC_MAX_BYTES);
        assert_eq!(buf.insert_text("x", CharIndex(10)), 0);
        assert_eq!(buf.insert_text("é", CharIndex(10)), 0, "an accented letter is 2 bytes");
        assert_eq!(desc, full);
        // one byte left: a 2-byte letter does not fit, a plain one does
        let mut desc = "a".repeat(PICK_DESC_MAX_BYTES - 1);
        let mut buf = ByteLimited::new(&mut desc, PICK_DESC_MAX_BYTES);
        assert_eq!(buf.insert_text("é", CharIndex(5)), 0);
        assert_eq!(buf.insert_text("b", CharIndex(5)), 1);
        assert_eq!(desc.len(), PICK_DESC_MAX_BYTES);
        assert_eq!(&desc[5..6], "b");
        // a paste of Japanese (3 bytes each) into 10 free bytes: 3 whole
        // characters, inserted in the middle, the text after them kept
        let mut desc = format!("{}tail", "a".repeat(PICK_DESC_MAX_BYTES - 14));
        let mut buf = ByteLimited::new(&mut desc, PICK_DESC_MAX_BYTES);
        assert_eq!(buf.insert_text("日本語のテキスト", CharIndex(2)), 3);
        assert_eq!(desc.len(), PICK_DESC_MAX_BYTES - 1);
        assert!(desc.starts_with("aa日本語a") && desc.ends_with("tail"));
        // styled letters (4 bytes each) in the name: whole letters only
        let mut name = String::new();
        let mut buf = ByteLimited::new(&mut name, PICK_NAME_MAX_BYTES);
        let styled = "\u{1D4D0}".repeat(100);
        assert_eq!(buf.insert_text(&styled, CharIndex(0)), PICK_NAME_MAX_BYTES / 4);
        assert!(name.chars().all(|c| c == '\u{1D4D0}') && name.len() <= PICK_NAME_MAX_BYTES);
        // deleting still works on a text already past the limit (from the
        // grid), which takes nothing more
        let mut long = "a".repeat(PICK_DESC_MAX_BYTES + 10);
        let mut buf = ByteLimited::new(&mut long, PICK_DESC_MAX_BYTES);
        assert_eq!(buf.insert_text("b", CharIndex(0)), 0);
        buf.delete_char_range(CharIndex(0)..CharIndex(20));
        assert_eq!(long.len(), PICK_DESC_MAX_BYTES - 10);
    }

    #[test]
    fn relocating_a_pick_refreshes_its_parcel_and_keeps_newer_content_edits() {
        let owner = Uuid::from_u128(40);
        let mut w = Window::new(owner);
        let mut info = PickInfo {
            id: Uuid::from_u128(41),
            parcel: Uuid::from_u128(42),
            pos_global: DVec3::new(256_001.0, 256_002.0, 30.0),
            ..Default::default()
        };
        w.follow_pick(&info);
        w.asked.insert(info.id);
        let (edit, _) = w.pick_edit.as_mut().unwrap();
        edit.pos.x += 256.0;
        edit.parcel = Uuid::nil();
        edit.location = Some("Moved".into());
        let mut actions = Vec::new();
        w.save_pick(&mut actions);
        assert!(matches!(&actions[..], [ProfileAction::Net(NetCommand::PickUpdate(pick)),
            ProfileAction::Net(NetCommand::PickInfoRequest { creator, pick: id })]
            if pick.parcel.is_nil() && pick.pos_global.x == 256_257.0 && *creator == owner && *id == info.id));
        w.ask(
            info.id,
            NetCommand::PickInfoRequest {
                creator: owner,
                pick: info.id,
            },
            &mut actions,
        );
        assert_eq!(actions.len(), 2);

        let (edit, _) = w.pick_edit.as_mut().unwrap();
        edit.desc = "New description".into();
        let expected = edit.pos;
        actions.clear();
        assert!(!save_all(&mut w, None, &mut actions)); // Done or Save while waiting
        close_or_confirm(&mut w, false);
        w.answer_close(CloseChoice::Save, None, &mut actions);
        assert!(w.open && w.confirm_close && has_unsaved(&w) && actions.is_empty());
        w.answer_close(CloseChoice::Cancel, None, &mut actions);
        assert!(w.open && !w.confirm_close && w.pick_save_waits());
        info.pos_global = expected + DVec3::new(0.0, 0.0, 0.001);
        info.parcel = Uuid::from_u128(43);
        w.follow_pick(&info);
        assert!(actions.is_empty() && has_unsaved(&w)); // receiving is never saving
        close_or_confirm(&mut w, false);
        w.answer_close(CloseChoice::Save, None, &mut actions);
        assert!(!w.open && !w.confirm_close);
        assert!(matches!(&actions[..], [ProfileAction::Net(NetCommand::PickUpdate(pick))]
            if pick.parcel == info.parcel && pick.pos_global == info.pos_global && pick.desc == "New description"));

        let (edit, _) = w.pick_edit.as_mut().unwrap();
        edit.pos.y += 256.0;
        edit.parcel = Uuid::nil();
        edit.location = Some("Moved again".into());
        w.follow_pick(&info);
        let (edit, base) = w.pick_edit.as_ref().unwrap();
        assert!(edit.parcel.is_nil() && edit.location.is_some());
        assert_eq!(base.parcel, info.parcel);
        let mut blocked = Window::new(owner);
        let mut draft = PickEdit {
            id: info.id,
            ..Default::default()
        };
        blocked.pick_edit = Some((draft.clone(), draft.clone()));
        draft.desc = "Discard this".into();
        blocked.pick_edit.as_mut().unwrap().0 = draft;
        close_or_confirm(&mut blocked, false);
        actions.clear();
        blocked.answer_close(CloseChoice::Ignore, None, &mut actions);
        assert!(!blocked.open && !blocked.confirm_close && actions.is_empty());
    }

    #[test]
    fn new_picks_get_an_id() {
        let e = PickEdit {
            name: "Plage".into(),
            ..Default::default()
        };
        let p = pick_of(&e);
        assert!(!p.id.is_nil());
        assert!(p.enabled);
        assert_eq!(p.name, "Plage");
    }
}
