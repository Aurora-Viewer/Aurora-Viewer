// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llviewerparcelmgr.cpp, llinventory/llparcel.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Changes the Aurora About Land holds until "Review and save".
//!
//! The reference viewers send each change of About Land the moment a control
//! moves (LLViewerParcelMgr::sendParcelPropertiesUpdate with the whole
//! parcel). Residents asked for a way to look before anything happens, so
//! Aurora's Manage page stages them: a visible difference, noted in the AV plan.
//!
//! What goes out is still the Second Life viewer's message: one
//! ParcelPropertiesUpdate of the whole parcel, built from the parcel as it
//! is when "Save" is pressed, with only the fields and flag bits the
//! resident changed taken from the stage. A change another manager made
//! meanwhile to anything else is kept.

use aurora_net::land::ParcelUpdate;
use aurora_net::{ParcelInfo, RegionHandle};
use uuid::Uuid;

/// The fields of [`ParcelUpdate`] a stage tracks one by one (the flags are
/// tracked by bit; `local_id` is the target).
macro_rules! fields {
    ($($bit:ident = $n:literal => $f:ident),* $(,)?) => {
        /// One bit per staged field of [`ParcelUpdate`].
        pub mod field {
            $(pub const $bit: u64 = 1 << $n;)*
        }

        /// The fields where `a` and `b` differ.
        fn diff(a: &ParcelUpdate, b: &ParcelUpdate) -> u64 {
            let mut d = 0;
            $(if a.$f != b.$f { d |= field::$bit; })*
            d
        }

        /// Copy the fields of `mask` from `src` to `dst`.
        fn copy(dst: &mut ParcelUpdate, src: &ParcelUpdate, mask: u64) {
            $(if mask & field::$bit != 0 { dst.$f = src.$f.clone(); })*
        }
    };
}

fields! {
    SALE_PRICE = 0 => sale_price,
    NAME = 1 => name,
    DESC = 2 => desc,
    MUSIC_URL = 3 => music_url,
    MEDIA_URL = 4 => media_url,
    MEDIA_DESC = 5 => media_desc,
    MEDIA_TYPE = 6 => media_type,
    MEDIA_WIDTH = 7 => media_width,
    MEDIA_HEIGHT = 8 => media_height,
    MEDIA_AUTO_SCALE = 9 => media_auto_scale,
    MEDIA_LOOP = 10 => media_loop,
    MEDIA_CURRENT_URL = 11 => media_current_url,
    MEDIA_ID = 12 => media_id,
    MEDIA_ALLOW_NAVIGATE = 13 => media_allow_navigate,
    MEDIA_PREVENT_CAMERA_ZOOM = 14 => media_prevent_camera_zoom,
    MEDIA_URL_TIMEOUT = 15 => media_url_timeout,
    GROUP_ID = 16 => group_id,
    PASS_PRICE = 17 => pass_price,
    PASS_HOURS = 18 => pass_hours,
    CATEGORY = 19 => category,
    AUTH_BUYER = 20 => auth_buyer,
    SNAPSHOT_ID = 21 => snapshot_id,
    USER_LOCATION = 22 => user_location,
    USER_LOOK_AT = 23 => user_look_at,
    LANDING_TYPE = 24 => landing_type,
    SEE_AVS = 25 => see_avs,
    GROUP_AV_SOUNDS = 26 => group_av_sounds,
    ANY_AV_SOUNDS = 27 => any_av_sounds,
    OBSCURE_MOAP = 28 => obscure_moap,
}

/// Flag bits that make one choice together (voice, building, object entry,
/// scripts, access, the sale): one changed stages the whole group, so that
/// a manager's change to the other bit before "Save" cannot turn the choice
/// reviewed into another one. `Setting::covers` groups them the same way.
pub const BIT_GROUPS: [u32; 6] = {
    use aurora_net::parcel_flags as pf;
    [
        pf::ALLOW_VOICE_CHAT | pf::USE_ESTATE_VOICE_CHAN,
        pf::CREATE_OBJECTS | pf::CREATE_GROUP_OBJECTS,
        pf::ALLOW_ALL_OBJECT_ENTRY | pf::ALLOW_GROUP_OBJECT_ENTRY,
        pf::ALLOW_OTHER_SCRIPTS | pf::ALLOW_GROUP_SCRIPTS,
        pf::USE_ACCESS_LIST | pf::USE_ACCESS_GROUP,
        pf::FOR_SALE | pf::SELL_PARCEL_OBJECTS,
    ]
};

/// The fields that make one value together, the same way.
pub const FIELD_GROUPS: [u64; 6] = [
    field::PASS_PRICE | field::PASS_HOURS,
    field::USER_LOCATION | field::USER_LOOK_AT,
    field::ANY_AV_SOUNDS | field::GROUP_AV_SOUNDS,
    field::MEDIA_WIDTH | field::MEDIA_HEIGHT,
    field::SALE_PRICE | field::AUTH_BUYER,
    field::MEDIA_URL | field::MEDIA_CURRENT_URL,
];

/// The edit of the experience lists as a difference (added, removed, for
/// allowed then blocked): it is made again over whatever the selection
/// holds, the lists still loading after a reselect included, so another
/// manager's change is kept and a removal is never lost.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct XpDelta {
    pub add: [Vec<Uuid>; 2],
    pub remove: [Vec<Uuid>; 2],
}

impl XpDelta {
    /// Fold in the edit that turned `shown` into `now` (list `i`).
    /// An edit that takes back an earlier one (added then removed, or the
    /// reverse) cancels it and leaves nothing.
    pub fn fold(&mut self, i: usize, shown: &[Uuid], now: &[Uuid]) {
        for id in now.iter().filter(|id| !shown.contains(id)) {
            if self.remove[i].contains(id) {
                self.remove[i].retain(|x| x != id);
            } else if !self.add[i].contains(id) {
                self.add[i].push(*id);
            }
        }
        for id in shown.iter().filter(|id| !now.contains(id)) {
            if self.add[i].contains(id) {
                self.add[i].retain(|x| x != id);
            } else if !self.remove[i].contains(id) {
                self.remove[i].push(*id);
            }
        }
    }

    /// `now` with the edit made (list `i`).
    pub fn apply(&self, i: usize, now: &[Uuid]) -> Vec<Uuid> {
        let mut out: Vec<Uuid> = now.iter().filter(|id| !self.remove[i].contains(id)).copied().collect();
        out.extend(self.add[i].iter().filter(|id| !now.contains(id)));
        out
    }

    /// `now` with the edit taken back (list `i`).
    pub fn revert(&self, i: usize, now: &[Uuid]) -> Vec<Uuid> {
        let mut out: Vec<Uuid> = now.iter().filter(|id| !self.add[i].contains(id)).copied().collect();
        out.extend(self.remove[i].iter().filter(|id| !now.contains(id)));
        out
    }
}

/// The staged changes of one parcel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stage {
    /// The parcel the changes are for (region, local id).
    pub target: Option<(RegionHandle, i32)>,
    /// What each changed field and bit was when it was first changed.
    base: ParcelUpdate,
    /// The values staged for `fields` and `bits`.
    staged: ParcelUpdate,
    pub fields: u64,
    pub bits: u32,
    /// Auto return (ParcelSetOtherCleanTime, minutes): (was, now).
    pub clean_time: Option<(i32, i32)>,
    /// The parcel's day length and offset (hours): (was, now).
    pub day: Option<((f32, f32), (f32, f32))>,
    /// The experience lists before the first change of either (allowed,
    /// blocked), and the AL_* bits of the lists changed since.
    pub experiences: Option<(Vec<Uuid>, Vec<Uuid>)>,
    pub lists: u32,
    /// The edit of the experience lists, made again over a reload of the
    /// selection until it is saved or dropped, and the lists as last shown
    /// with it (what the next edit is measured from).
    pub xp_delta: XpDelta,
    pub xp_shown: Option<(Vec<Uuid>, Vec<Uuid>)>,
    /// An undo: the lists of `experiences` are sent, not the selection's.
    pub restore_lists: bool,
}

impl Stage {
    /// Nothing is waiting.
    pub fn is_empty(&self) -> bool {
        self.fields == 0 && self.bits == 0 && self.clean_time.is_none() && self.day.is_none() && self.lists == 0
    }

    /// Drop the changes when they were made for another parcel. A parcel
    /// not known yet (`None`: the same one selected again, About Land
    /// reopened, until its properties arrive) keeps them.
    pub fn follow(&mut self, target: Option<(RegionHandle, i32)>) {
        if target.is_some() && self.target != target {
            *self = Stage {
                target,
                ..Stage::default()
            };
        }
    }

    /// `real` with the staged fields and bits: what Manage shows and what
    /// "Save" sends.
    pub fn apply(&self, real: &ParcelUpdate) -> ParcelUpdate {
        let mut u = real.clone();
        copy(&mut u, &self.staged, self.fields);
        u.flags = (u.flags & !self.bits) | (self.staged.flags & self.bits);
        u
    }

    /// `real` with the values the changed fields and bits had before: what
    /// each "was …" says.
    pub fn was(&self, real: &ParcelUpdate) -> ParcelUpdate {
        let mut u = real.clone();
        copy(&mut u, &self.base, self.fields);
        u.flags = (u.flags & !self.bits) | (self.base.flags & self.bits);
        u
    }

    /// The parcel as Manage shows it.
    pub fn shown(&self, parcel: &ParcelInfo) -> ParcelInfo {
        let mut p = parcel.clone();
        if self.fields != 0 || self.bits != 0 {
            super::land::apply_update(&mut p, &self.apply(&ParcelUpdate::from_parcel(parcel)));
        }
        p
    }

    /// Stage what `f` changes on the parcel as shown. A field or bit set
    /// back to its old value is no longer a change.
    pub fn update(&mut self, real: &ParcelInfo, f: impl FnOnce(&mut ParcelUpdate)) {
        let mut f = Some(f);
        self.update_dyn(real, &mut |u| {
            if let Some(f) = f.take() {
                f(u);
            }
        });
    }

    /// `update` for every change: one copy, not one per closure (the
    /// interface's `widgets::dyn_body`).
    fn update_dyn(&mut self, real: &ParcelInfo, f: &mut dyn FnMut(&mut ParcelUpdate)) {
        let real_u = ParcelUpdate::from_parcel(real);
        let shown = self.apply(&real_u);
        let mut u = shown.clone();
        f(&mut u);
        let d = diff(&u, &shown);
        copy(&mut self.base, &real_u, d & !self.fields);
        self.fields |= d;
        copy(&mut self.staged, &u, d);
        // a group stays whole, each member with the value it had when the
        // group came in, as long as one member differs; it leaves as one
        let differ = diff(&self.staged, &self.base);
        let mut keep = differ;
        for g in FIELD_GROUPS {
            if differ & g != 0 {
                keep |= g & self.fields;
            }
        }
        self.fields &= keep;
        let db = u.flags ^ shown.flags;
        let new = db & !self.bits;
        self.base.flags = (self.base.flags & !new) | (real_u.flags & new);
        self.bits |= db;
        self.staged.flags = (self.staged.flags & !db) | (u.flags & db);
        let differ = self.staged.flags ^ self.base.flags;
        let mut keep = differ;
        for g in BIT_GROUPS {
            if differ & g != 0 {
                keep |= g & self.bits;
            }
        }
        self.bits &= keep;
        // a group with a change in it is staged whole (its other members
        // as they are now); one set back whole leaves
        for g in FIELD_GROUPS {
            let new = g & !self.fields;
            if self.fields & g != 0 && new != 0 {
                copy(&mut self.base, &real_u, new);
                copy(&mut self.staged, &u, new);
                self.fields |= g;
            }
        }
        for g in BIT_GROUPS {
            let new = g & !self.bits;
            if self.bits & g != 0 && new != 0 {
                self.base.flags = (self.base.flags & !new) | (real_u.flags & new);
                self.staged.flags = (self.staged.flags & !new) | (u.flags & new);
                self.bits |= g;
            }
        }
    }

    /// Put back the fields and bits of a setting.
    pub fn put_back(&mut self, fields: u64, bits: u32) {
        self.fields &= !fields;
        self.bits &= !bits;
    }

    /// Stage auto return (minutes); `current` is the parcel's.
    pub fn set_clean_time(&mut self, current: i32, minutes: i32) {
        let was = self.clean_time.map_or(current, |(was, _)| was);
        self.clean_time = (minutes != was).then_some((was, minutes));
    }

    /// Stage the day length and offset (hours); `current` is the parcel's.
    pub fn set_day(&mut self, current: (f32, f32), now: (f32, f32)) {
        let was = self.day.map_or(current, |(was, _)| was);
        self.day = (now != was).then_some((was, now));
    }

    /// This undo as it may still be sent, `real` being the parcel as it is
    /// now: without the sale once its terms are no longer those the save
    /// left. Two managers of an estate may both sell its land, and one's
    /// undo must not put back a price or a buyer over the other's. The other
    /// settings stay: the region answers some of them in its own way (a cut
    /// text, another stream), which is nobody's change.
    pub fn still_current(&self, real: &ParcelInfo) -> Stage {
        use aurora_net::parcel_flags as pf;
        const FIELDS: u64 = field::SALE_PRICE | field::AUTH_BUYER;
        const BITS: u32 = pf::FOR_SALE | pf::SELL_PARCEL_OBJECTS;
        let mut undo = self.clone();
        let now = ParcelUpdate::from_parcel(real);
        let sold = |u: &ParcelUpdate| u.flags & pf::FOR_SALE != 0;
        // (not for sale before and after: the price says nothing)
        let same =
            (!sold(&now) && !sold(&self.base)) || (diff(&now, &self.base) & FIELDS == 0 && (now.flags ^ self.base.flags) & BITS == 0);
        if !same {
            undo.put_back(FIELDS, BITS);
        }
        undo
    }

    /// An undo that was sent, to offer again if the region did not take it:
    /// only what goes in the parcel's update, which its next answer shows.
    pub fn keep_update_only(&mut self) {
        self.clean_time = None;
        self.day = None;
        self.lists = 0;
        self.experiences = None;
        self.restore_lists = false;
    }

    /// Whether the parcel `real` still has what the save left, so that the
    /// undo was not taken: neither put back, nor changed by someone else
    /// since, whose value the undo must not replace.
    pub fn undoes(&self, handle: aurora_net::RegionHandle, real: &ParcelInfo) -> bool {
        let now = ParcelUpdate::from_parcel(real);
        self.target == Some((handle, real.local_id))
            && diff(&now, &self.base) & self.fields == 0
            && (now.flags ^ self.base.flags) & self.bits == 0
    }

    /// The changes of the stage as an undo: the same fields and bits back
    /// to the values the save replaces, `real` (the parcel as it is just
    /// before the save, a change another manager made meanwhile included),
    /// and the day back to `day_now` (the parcel's, when known).
    pub fn inverse(&self, real: &ParcelInfo, day_now: Option<(f32, f32)>) -> Stage {
        let mut undo = Stage {
            target: self.target,
            ..Stage::default()
        };
        let before = ParcelUpdate::from_parcel(real);
        // the parcel after the save is the base of the undo
        undo.base = self.apply(&before);
        undo.staged = before;
        // only what Save changes (a value another manager already set is
        // not taken back), each group whole
        let mut fields = self.fields & diff(&undo.base, &undo.staged);
        for g in FIELD_GROUPS {
            if fields & g != 0 {
                fields |= g & self.fields;
            }
        }
        let mut bits = self.bits & (undo.base.flags ^ undo.staged.flags);
        for g in BIT_GROUPS {
            if bits & g != 0 {
                bits |= g & self.bits;
            }
        }
        undo.fields = fields;
        undo.bits = bits;
        undo.clean_time = self
            .clean_time
            .and_then(|(_, now)| (now != real.other_clean_time).then_some((now, real.other_clean_time)));
        undo.day = self.day.and_then(|(was, now)| {
            let back = day_now.unwrap_or(was);
            (back != now).then_some((now, back))
        });
        if self.lists != 0 {
            undo.experiences = self.experiences.clone();
            undo.lists = self.lists;
            undo.restore_lists = true;
        }
        undo
    }

    /// The music URL the stage sends, if it changes it.
    pub fn music_url(&self) -> Option<&str> {
        (self.fields & field::MUSIC_URL != 0).then_some(self.staged.music_url.as_str())
    }

    /// Whether any of `fields` / `bits` is staged.
    pub fn has(&self, fields: u64, bits: u32) -> bool {
        self.fields & fields != 0 || self.bits & bits != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::parcel_flags as pf;

    fn parcel() -> ParcelInfo {
        ParcelInfo {
            local_id: 4,
            name: "Lantern Cove".into(),
            flags: pf::ALLOW_FLY | pf::CREATE_GROUP_OBJECTS,
            landing_type: 1,
            ..Default::default()
        }
    }

    /// Only what was changed is sent: a change another manager made
    /// meanwhile to another field or bit stays.
    #[test]
    fn save_merges_by_changed_field_and_bit() {
        let mut real = parcel();
        let mut st = Stage::default();
        st.update(&real, |u| {
            u.flags &= !pf::ALLOW_FLY;
            u.landing_type = 2;
        });
        assert_eq!(st.fields, field::LANDING_TYPE);
        assert_eq!(st.bits, pf::ALLOW_FLY);
        // meanwhile: someone renames it and turns damage on
        real.name = "Harbour".into();
        real.flags |= pf::ALLOW_DAMAGE;
        let out = st.apply(&ParcelUpdate::from_parcel(&real));
        assert_eq!(out.name, "Harbour");
        assert_eq!(out.landing_type, 2);
        assert_eq!(out.flags & pf::ALLOW_FLY, 0);
        assert_ne!(out.flags & pf::ALLOW_DAMAGE, 0);
        assert_ne!(out.flags & pf::CREATE_GROUP_OBJECTS, 0);
        // what it was
        let was = st.was(&ParcelUpdate::from_parcel(&real));
        assert_eq!(was.landing_type, 1);
        assert_ne!(was.flags & pf::ALLOW_FLY, 0);
    }

    /// Setting a value back to what it was removes the change.
    #[test]
    fn a_change_set_back_is_no_change() {
        let real = parcel();
        let mut st = Stage::default();
        st.update(&real, |u| u.flags &= !pf::ALLOW_FLY);
        st.update(&real, |u| u.name = "New".into());
        assert!(!st.is_empty());
        st.update(&real, |u| u.flags |= pf::ALLOW_FLY);
        assert_eq!(st.bits, 0);
        st.update(&real, |u| u.name = "Lantern Cove".into());
        assert!(st.is_empty());
        // "Put back" of one setting
        st.update(&real, |u| {
            u.landing_type = 0;
            u.desc = "x".into();
        });
        st.put_back(field::LANDING_TYPE, 0);
        assert_eq!(st.fields, field::DESC);
        assert_eq!(st.shown(&real).landing_type, 1);
    }

    #[test]
    fn auto_return_and_day_keep_their_first_value() {
        let mut st = Stage::default();
        st.set_clean_time(0, 30);
        st.set_clean_time(0, 60);
        assert_eq!(st.clean_time, Some((0, 60)));
        st.set_clean_time(0, 0);
        assert!(st.is_empty());
        st.set_day((24.0, 0.0), (6.0, 0.0));
        assert_eq!(st.day, Some(((24.0, 0.0), (6.0, 0.0))));
    }

    /// Undo puts back exactly what the save changed.
    #[test]
    fn the_undo_is_the_inverse() {
        let real = parcel();
        let mut st = Stage::default();
        st.update(&real, |u| {
            u.flags &= !pf::ALLOW_FLY;
            u.desc = "Quiet".into();
        });
        st.set_clean_time(0, 60);
        let mut saved = real.clone();
        super::super::land::apply_update(&mut saved, &st.apply(&ParcelUpdate::from_parcel(&real)));
        let undo = st.inverse(&real, None);
        let back = undo.apply(&ParcelUpdate::from_parcel(&saved));
        assert_eq!(back.desc, "");
        assert_ne!(back.flags & pf::ALLOW_FLY, 0);
        assert_eq!(undo.clean_time, Some((60, 0)));
    }

    /// An experience added then removed, or removed then added back,
    /// leaves no edit: Discard and Undo never bring in one that was not
    /// there, nor take out one that was.
    #[test]
    fn opposite_experience_edits_cancel() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut d = XpDelta::default();
        d.fold(0, &[a], &[a, b]);
        d.fold(0, &[a, b], &[a]);
        assert_eq!(d, XpDelta::default());
        d.fold(0, &[a], &[]);
        d.fold(0, &[], &[a]);
        assert_eq!(d, XpDelta::default());
        assert_eq!(d.revert(0, &[a]), vec![a]);
        // one edit alone stays
        d.fold(0, &[a], &[]);
        assert_eq!(d.remove[0], vec![a]);
        assert_eq!(d.revert(0, &[]), vec![a]);
    }

    /// A value another manager already set before Save is not in the
    /// undo: a later change of theirs is not overwritten by it.
    #[test]
    fn the_undo_leaves_what_the_save_did_not_change() {
        let real = parcel();
        let mut st = Stage::default();
        st.update(&real, |u| {
            u.desc = "B".into();
            u.name = "N".into();
        });
        st.set_clean_time(0, 60);
        let mut now = real.clone();
        now.desc = "B".into();
        now.other_clean_time = 60;
        let undo = st.inverse(&now, None);
        assert_eq!(undo.fields, field::NAME);
        assert!(undo.clean_time.is_none());
        now.desc = "C".into();
        assert_eq!(undo.apply(&ParcelUpdate::from_parcel(&now)).desc, "C");
    }

    /// A group keeps the values its members had when it came in: an
    /// unrelated change after a refresh of the parcel does not move them,
    /// and the group leaves whole once set back.
    #[test]
    fn an_undo_leaves_another_managers_sale_alone() {
        use aurora_net::parcel_flags as pf;
        let real = parcel();
        let mut st = Stage::default();
        st.update(&real, |u| {
            u.flags |= pf::FOR_SALE;
            u.sale_price = 100;
            u.name = "Mine".into();
        });
        let undo = st.inverse(&real, None);
        let mut saved = st.shown(&real);
        assert_eq!(undo.still_current(&saved), undo, "nothing changed since");
        // another price, buyer or objects sold with it: the sale stays
        for theirs in [
            |p: &mut ParcelInfo| p.sale_price = 250,
            |p: &mut ParcelInfo| p.auth_buyer = Uuid::from_u128(5),
            |p: &mut ParcelInfo| p.flags ^= pf::SELL_PARCEL_OBJECTS,
            |p: &mut ParcelInfo| p.flags &= !pf::FOR_SALE,
        ] {
            let mut now = saved.clone();
            theirs(&mut now);
            let left = undo.still_current(&now).shown(&now);
            let sale = |p: &ParcelInfo| (p.sale_price, p.auth_buyer, p.flags);
            assert_eq!(sale(&left), sale(&now));
            assert_eq!(left.name, real.name, "the rest is taken back");
        }
        // a name the region cut is not another's change
        saved.name = "Min".into();
        assert_eq!(undo.still_current(&saved), undo);
        // a sale cancelled: the price left on a land not for sale says
        // nothing, but a new sale does
        let mut st = Stage::default();
        let mut sold = parcel();
        sold.flags |= pf::FOR_SALE;
        sold.sale_price = 100;
        st.update(&sold, |u| u.flags &= !pf::FOR_SALE);
        let undo = st.inverse(&sold, None);
        let mut now = st.shown(&sold);
        now.sale_price = 10_000;
        assert_eq!(undo.still_current(&now), undo);
        now.flags |= pf::FOR_SALE;
        assert!(undo.still_current(&now).is_empty());
    }

    #[test]
    fn a_group_keeps_its_first_values() {
        let mut real = parcel();
        real.media.width = 512;
        real.media.height = 512;
        let mut st = Stage::default();
        st.update(&real, |u| u.media_width = 1024);
        assert_ne!(st.fields & field::MEDIA_HEIGHT, 0, "the size is staged whole");
        // the server's height changes meanwhile
        real.media.height = 768;
        st.update(&real, |u| u.desc = "Quiet".into());
        st.update(&real, |u| u.media_width = 512);
        assert_eq!(st.fields & (field::MEDIA_WIDTH | field::MEDIA_HEIGHT), 0);
        assert_eq!(st.apply(&ParcelUpdate::from_parcel(&real)).media_height, 768);
    }

    /// The undo puts back what the save replaced: another manager's value
    /// of the same field, not the one seen while editing.
    #[test]
    fn the_undo_puts_back_what_the_save_replaced() {
        let real = parcel();
        let mut st = Stage::default();
        st.update(&real, |u| u.desc = "B".into());
        let mut now = real.clone();
        now.desc = "C".into();
        now.other_clean_time = 30;
        st.set_clean_time(0, 60);
        let undo = st.inverse(&now, None);
        assert_eq!(undo.apply(&ParcelUpdate::from_parcel(&now)).desc, "C");
        assert_eq!(undo.clean_time, Some((60, 30)));
    }

    /// One bit of a choice changed stages the whole choice: another
    /// manager's estate voice cannot turn "parcel only" into estate voice.
    #[test]
    fn a_choice_is_staged_whole() {
        let mut real = parcel();
        real.flags &= !(pf::ALLOW_VOICE_CHAT | pf::USE_ESTATE_VOICE_CHAN);
        let mut st = Stage::default();
        st.update(&real, |u| u.flags |= pf::ALLOW_VOICE_CHAT);
        let voice = pf::ALLOW_VOICE_CHAT | pf::USE_ESTATE_VOICE_CHAN;
        assert_eq!(st.bits & voice, voice);
        let mut other = real.clone();
        other.flags |= pf::USE_ESTATE_VOICE_CHAN;
        let sent = st.apply(&ParcelUpdate::from_parcel(&other));
        assert_eq!(sent.flags & voice, pf::ALLOW_VOICE_CHAT);
        // set back whole: no change left
        st.update(&real, |u| u.flags &= !pf::ALLOW_VOICE_CHAT);
        assert!(st.is_empty());
    }

    #[test]
    fn another_parcel_drops_the_changes() {
        let real = parcel();
        let mut st = Stage::default();
        st.follow(Some((1, 4)));
        st.update(&real, |u| u.desc = "x".into());
        st.follow(Some((1, 4)));
        assert!(!st.is_empty());
        // selected again, its properties on their way
        st.follow(None);
        assert!(!st.is_empty());
        st.follow(Some((1, 5)));
        assert!(st.is_empty());
    }
}
