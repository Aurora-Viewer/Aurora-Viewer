// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llfloaterland.cpp, llinventory/llparcel.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The settings of Manage one by one: which fields and flag bits of the
//! parcel each one is (the panels of LLFloaterLand set them), its value in
//! words for "was …" and the review, the risk a new value carries, the
//! words it is found by, and what each section says about itself. Pure: the
//! pages (`sections.rs`) draw the controls.

use super::manage::Section;
use crate::world::land_stage::{Stage, field};
use aurora_net::{ParcelInfo, parcel_flags as pf};

/// One setting of Manage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Setting {
    Name,
    Description,
    Category,
    Picture,
    Group,
    InSearch,
    Rating,
    Access,
    Age,
    Payment,
    Passes,
    Routing,
    LandingPoint,
    SeeAvatars,
    Fly,
    Build,
    ObjectEntry,
    Scripts,
    Terrain,
    Safe,
    Push,
    AutoReturn,
    Voice,
    SoundLocal,
    AvatarSounds,
    Music,
    MediaUrl,
    MediaDesc,
    MediaType,
    MediaTexture,
    MediaScale,
    MediaSize,
    MediaLoop,
    Moap,
    Experiences,
    DayCycle,
    AllowDeed,
    Contribute,
    Sale,
}

/// Who may do something on the parcel (the Options tab's two boxes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Who {
    Everyone,
    Group,
    OnlyYou,
}

/// What the words of a setting need besides the parcel.
pub(super) struct Context<'a> {
    /// Names of the groups and buyers the parcel names.
    pub names: &'a std::collections::HashMap<uuid::Uuid, String>,
    pub sim_access: u8,
    /// Auto return (minutes), the day (hours) and the experience lists'
    /// sizes: kept apart from the parcel.
    pub clean_time: i32,
    pub day: (f32, f32),
    pub experiences: (usize, usize),
}

impl Context<'_> {
    fn name(&self, id: &uuid::Uuid) -> String {
        self.names
            .get(id)
            .cloned()
            .unwrap_or_else(|| aurora_i18n::tr!("common-loading").to_owned())
    }
}

fn on_off(on: bool) -> String {
    if on {
        aurora_i18n::tr!("ui-land-state-on")
    } else {
        aurora_i18n::tr!("ui-land-state-off")
    }
    .to_owned()
}

fn flag(p: &ParcelInfo, bit: u32) -> bool {
    p.flags & bit != 0
}

/// Who may build, bring objects in or run scripts (the "everyone" box
/// implies the group's).
pub(super) fn who(p: &ParcelInfo, all: u32, group: u32) -> Who {
    if flag(p, all) {
        Who::Everyone
    } else if flag(p, group) {
        Who::Group
    } else {
        Who::OnlyYou
    }
}

pub(super) fn who_words(w: Who) -> &'static str {
    match w {
        Who::Everyone => aurora_i18n::tr!("common-everyone"),
        Who::Group => aurora_i18n::tr!("common-group"),
        Who::OnlyYou => aurora_i18n::tr!("ui-land-m-only-you"),
    }
}

/// The access choice: 0 everyone, 1 the group and the list, 2 the list.
pub(super) fn access_choice(p: &ParcelInfo) -> usize {
    let a = super::access::AccessState::of(p, false);
    super::manage::access_choice(&a)
}

/// Minutes in words: "Off", "45 min", "2 h", "1 day".
pub(super) fn minutes_words(minutes: i32) -> String {
    if minutes <= 0 {
        aurora_i18n::tr!("ui-land-state-off").to_owned()
    } else if minutes % 1440 == 0 {
        aurora_i18n::tr!("ui-land-m-days", n = i64::from(minutes / 1440))
    } else if minutes % 60 == 0 {
        aurora_i18n::tr!("ui-land-m-hours", n = i64::from(minutes / 60))
    } else {
        aurora_i18n::tr!("ui-land-m-minutes", n = i64::from(minutes))
    }
}

/// Voice: 0 on, 1 this parcel only, 2 off.
pub(super) fn voice_choice(p: &ParcelInfo) -> usize {
    if !flag(p, pf::ALLOW_VOICE_CHAT) {
        2
    } else if flag(p, pf::USE_ESTATE_VOICE_CHAN) {
        0
    } else {
        1
    }
}

/// Avatar sounds: 0 everyone, 1 the group, 2 no one.
pub(super) fn avatar_sounds_choice(p: &ParcelInfo) -> usize {
    if p.any_av_sounds {
        0
    } else if p.group_av_sounds {
        1
    } else {
        2
    }
}

/// Teleport routing as the switch shows it: 0 landing point, 1 anywhere,
/// 2 blocked (LLParcel::ELandingType 1, 2, 0).
pub(super) fn routing_choice(p: &ParcelInfo) -> usize {
    match p.landing_type {
        1 => 0,
        0 => 2,
        _ => 1,
    }
}

fn excerpt(text: &str) -> String {
    let t = text.trim();
    if t.is_empty() {
        return aurora_i18n::tr!("ui-land-m-empty").to_owned();
    }
    let mut out: String = t.chars().take(40).collect();
    if t.chars().count() > 40 {
        out.push('…');
    }
    out
}

impl Setting {
    pub(super) const ALL: [Setting; 39] = [
        Setting::Name,
        Setting::Description,
        Setting::Category,
        Setting::Picture,
        Setting::Group,
        Setting::InSearch,
        Setting::Rating,
        Setting::Access,
        Setting::Age,
        Setting::Payment,
        Setting::Passes,
        Setting::Routing,
        Setting::LandingPoint,
        Setting::SeeAvatars,
        Setting::Fly,
        Setting::Build,
        Setting::ObjectEntry,
        Setting::Scripts,
        Setting::Terrain,
        Setting::Safe,
        Setting::Push,
        Setting::AutoReturn,
        Setting::Voice,
        Setting::SoundLocal,
        Setting::AvatarSounds,
        Setting::Music,
        Setting::MediaUrl,
        Setting::MediaDesc,
        Setting::MediaType,
        Setting::MediaTexture,
        Setting::MediaScale,
        Setting::MediaSize,
        Setting::MediaLoop,
        Setting::Moap,
        Setting::Experiences,
        Setting::DayCycle,
        Setting::AllowDeed,
        Setting::Contribute,
        Setting::Sale,
    ];

    pub(super) fn section(self) -> Section {
        use Setting::*;
        match self {
            Name | Description | Category | Picture | Group | InSearch | Rating => Section::General,
            Access | Age | Payment | Passes | Routing | LandingPoint | SeeAvatars => Section::Access,
            Fly | Build | ObjectEntry | Scripts | Terrain | Safe | Push => Section::Options,
            AutoReturn => Section::Objects,
            Voice | SoundLocal | AvatarSounds | Music | MediaUrl | MediaDesc | MediaType | MediaTexture | MediaScale | MediaSize
            | MediaLoop | Moap => Section::Media,
            Experiences => Section::Experiences,
            DayCycle => Section::Environment,
            AllowDeed | Contribute | Sale => Section::Ownership,
        }
    }

    pub(super) fn icon(self) -> &'static str {
        use Setting::*;
        match self {
            Name => "pencil-filled",
            Description | MediaDesc => "file-text-filled",
            Category => "layout-grid-filled",
            Picture | MediaTexture => "photo-filled",
            Group | AllowDeed => "users-group",
            InSearch => "search-filled",
            Rating => "star-filled",
            Access => "door-enter",
            Age => "id-filled",
            Payment => "credit-card-filled",
            Passes => "ticket-filled",
            Routing => "route",
            LandingPoint => "map-pin-filled",
            SeeAvatars => "eye-filled",
            Fly => "plane-tilt-filled",
            Build => "box",
            ObjectEntry => "package-import",
            Scripts => "code",
            Terrain => "mountain-filled",
            Safe => "heart-filled",
            Push => "hand-stop",
            AutoReturn => "clock-filled",
            Voice => "microphone-filled",
            SoundLocal => "volume",
            AvatarSounds => "users",
            Music => "music",
            MediaUrl => "world-filled",
            MediaType => "movie",
            MediaScale | MediaSize => "arrows-maximize",
            MediaLoop => "repeat",
            Moap => "eye-off",
            Experiences => "flask-filled",
            DayCycle => "sun-filled",
            Contribute => "coin-filled",
            Sale => "tag-filled",
        }
    }

    /// The name, in the Second Life viewer's terms where it has one.
    pub(super) fn name(self) -> &'static str {
        use Setting::*;
        match self {
            Name => aurora_i18n::tr!("ui-land-m-name"),
            Description => aurora_i18n::tr!("ui-land-overview-description"),
            Category => aurora_i18n::tr!("ui-land-m-category"),
            Picture => aurora_i18n::tr!("ui-land-options-land-picture"),
            Group => aurora_i18n::tr!("ui-land-manage-group"),
            InSearch => aurora_i18n::tr!("ui-land-m-in-search"),
            Rating => aurora_i18n::tr!("ui-land-m-rating"),
            Access => aurora_i18n::tr!("ui-land-m-who-comes-in"),
            Age => aurora_i18n::tr!("ui-land-manage-age"),
            Payment => aurora_i18n::tr!("ui-land-manage-payment"),
            Passes => aurora_i18n::tr!("ui-land-m-sell-passes"),
            Routing => aurora_i18n::tr!("ui-land-manage-routing"),
            LandingPoint => aurora_i18n::tr!("ui-land-manage-landing-point"),
            SeeAvatars => aurora_i18n::tr!("ui-land-manage-see-avatars"),
            Fly => aurora_i18n::tr!("ui-land-overview-fly"),
            Build => aurora_i18n::tr!("ui-land-manage-build"),
            ObjectEntry => aurora_i18n::tr!("ui-land-manage-object-entry"),
            Scripts => aurora_i18n::tr!("ui-land-manage-run-scripts"),
            Terrain => aurora_i18n::tr!("ui-land-power-edit"),
            Safe => aurora_i18n::tr!("ui-land-manage-safe"),
            Push => aurora_i18n::tr!("ui-land-overview-no-push"),
            AutoReturn => aurora_i18n::tr!("ui-land-manage-auto-return"),
            Voice => aurora_i18n::tr!("ui-land-m-voice"),
            SoundLocal => aurora_i18n::tr!("ui-land-sound-restrict-gesture-and-object-sounds-to-this-parcel"),
            AvatarSounds => aurora_i18n::tr!("ui-land-manage-avatar-sounds"),
            Music => aurora_i18n::tr!("ui-land-m-music-url"),
            MediaUrl => aurora_i18n::tr!("ui-land-m-media-url"),
            MediaDesc => aurora_i18n::tr!("ui-land-m-media-desc"),
            MediaType => aurora_i18n::tr!("ui-land-manage-type"),
            MediaTexture => aurora_i18n::tr!("ui-land-manage-replace-texture"),
            MediaScale => aurora_i18n::tr!("ui-land-media-automatic-scaling"),
            MediaSize => aurora_i18n::tr!("ui-land-manage-size"),
            MediaLoop => aurora_i18n::tr!("ui-land-media-looping"),
            Moap => aurora_i18n::tr!("ui-land-sound-hide-moap"),
            Experiences => aurora_i18n::tr!("ui-land-manage-experiences"),
            DayCycle => aurora_i18n::tr!("ui-land-m-day-cycle"),
            AllowDeed => aurora_i18n::tr!("ui-land-general-allow-deeding-to-group"),
            Contribute => aurora_i18n::tr!("ui-land-general-owner-contributes-when-deeding-land"),
            Sale => aurora_i18n::tr!("ui-land-m-for-sale"),
        }
    }

    /// More words a search finds it by, beyond its name and section.
    fn keywords(self) -> &'static str {
        use Setting::*;
        match self {
            Access | Age | Payment => aurora_i18n::tr!("ui-land-m-find-access"),
            Passes => aurora_i18n::tr!("ui-land-m-find-passes"),
            Routing | LandingPoint => aurora_i18n::tr!("ui-land-m-find-teleport"),
            Build | ObjectEntry | AutoReturn => aurora_i18n::tr!("ui-land-m-find-objects"),
            Safe | Push => aurora_i18n::tr!("ui-land-m-find-damage"),
            InSearch | Category | Rating => aurora_i18n::tr!("ui-land-m-find-search"),
            Music | Voice | SoundLocal | AvatarSounds => aurora_i18n::tr!("ui-land-m-find-sound"),
            MediaUrl | MediaDesc | MediaType | MediaTexture | MediaScale | MediaSize | MediaLoop | Moap => {
                aurora_i18n::tr!("ui-land-m-find-media")
            }
            Sale | AllowDeed | Contribute => aurora_i18n::tr!("ui-land-m-find-sale"),
            _ => "",
        }
    }

    /// The parcel fields and flag bits the setting is.
    pub(super) fn covers(self) -> (u64, u32) {
        use Setting::*;
        match self {
            Name => (field::NAME, 0),
            Description => (field::DESC, 0),
            Category => (field::CATEGORY, 0),
            Picture => (field::SNAPSHOT_ID, 0),
            Group => (field::GROUP_ID, 0),
            InSearch => (0, pf::SHOW_DIRECTORY),
            Rating => (0, pf::MATURE_PUBLISH),
            Access => (0, pf::USE_ACCESS_LIST | pf::USE_ACCESS_GROUP),
            Age => (0, pf::DENY_AGEUNVERIFIED),
            Payment => (0, pf::DENY_ANONYMOUS),
            Passes => (field::PASS_PRICE | field::PASS_HOURS, pf::USE_PASS_LIST),
            Routing => (field::LANDING_TYPE, 0),
            LandingPoint => (field::USER_LOCATION | field::USER_LOOK_AT, 0),
            SeeAvatars => (field::SEE_AVS, 0),
            Fly => (0, pf::ALLOW_FLY),
            Build => (0, pf::CREATE_OBJECTS | pf::CREATE_GROUP_OBJECTS),
            ObjectEntry => (0, pf::ALLOW_ALL_OBJECT_ENTRY | pf::ALLOW_GROUP_OBJECT_ENTRY),
            Scripts => (0, pf::ALLOW_OTHER_SCRIPTS | pf::ALLOW_GROUP_SCRIPTS),
            Terrain => (0, pf::ALLOW_TERRAFORM),
            Safe => (0, pf::ALLOW_DAMAGE),
            Push => (0, pf::RESTRICT_PUSHOBJECT),
            Voice => (0, pf::ALLOW_VOICE_CHAT | pf::USE_ESTATE_VOICE_CHAN),
            SoundLocal => (0, pf::SOUND_LOCAL),
            AvatarSounds => (field::ANY_AV_SOUNDS | field::GROUP_AV_SOUNDS, 0),
            Music => (field::MUSIC_URL, 0),
            MediaUrl => (field::MEDIA_URL, 0),
            MediaDesc => (field::MEDIA_DESC, 0),
            MediaType => (field::MEDIA_TYPE, 0),
            MediaTexture => (field::MEDIA_ID, 0),
            MediaScale => (field::MEDIA_AUTO_SCALE, 0),
            MediaSize => (field::MEDIA_WIDTH | field::MEDIA_HEIGHT, 0),
            MediaLoop => (field::MEDIA_LOOP, 0),
            Moap => (field::OBSCURE_MOAP, 0),
            AllowDeed => (0, pf::ALLOW_DEED_TO_GROUP),
            Contribute => (0, pf::CONTRIBUTE_WITH_DEED),
            Sale => (field::SALE_PRICE | field::AUTH_BUYER, pf::FOR_SALE | pf::SELL_PARCEL_OBJECTS),
            AutoReturn | Experiences | DayCycle => (0, 0),
        }
    }

    /// Whether the stage changes it.
    pub(super) fn changed(self, st: &Stage) -> bool {
        match self {
            Setting::AutoReturn => st.clean_time.is_some(),
            Setting::DayCycle => st.day.is_some(),
            Setting::Experiences => st.lists != 0,
            _ => {
                let (f, b) = self.covers();
                st.has(f, b)
            }
        }
    }

    /// Its value on `p`, in words.
    pub(super) fn words(self, p: &ParcelInfo, c: &Context) -> String {
        use Setting::*;
        match self {
            Name => p.name.clone(),
            Description => excerpt(&p.desc),
            Category => super::options::category_name(p.category)
                .unwrap_or(aurora_i18n::tr!("status-other"))
                .to_owned(),
            Picture | MediaTexture => {
                let id = if self == Picture { p.snapshot_id } else { p.media.media_id };
                if id.is_nil() {
                    aurora_i18n::tr!("ui-land-m-no-picture")
                } else {
                    aurora_i18n::tr!("ui-land-m-a-picture")
                }
                .to_owned()
            }
            Group => {
                if p.group_id.is_nil() {
                    aurora_i18n::tr!("status-none").to_owned()
                } else {
                    c.name(&p.group_id)
                }
            }
            InSearch => on_off(flag(p, pf::SHOW_DIRECTORY)),
            Rating => if super::options::mature_value(p, c.sim_access) {
                aurora_i18n::tr!("common-moderate")
            } else {
                aurora_i18n::tr!("common-general")
            }
            .to_owned(),
            Access => match access_choice(p) {
                0 => aurora_i18n::tr!("common-everyone"),
                1 => aurora_i18n::tr!("ui-land-overview-group-and-list"),
                _ => aurora_i18n::tr!("ui-land-overview-list-only"),
            }
            .to_owned(),
            Age => on_off(flag(p, pf::DENY_AGEUNVERIFIED)),
            Payment => on_off(flag(p, pf::DENY_ANONYMOUS)),
            Passes => {
                if flag(p, pf::USE_PASS_LIST) {
                    aurora_i18n::tr!(
                        "ui-land-m-pass-words",
                        price = super::money(p.pass_price),
                        hours = aurora_i18n::number_text(&format!("{:.1}", p.pass_hours))
                    )
                } else {
                    on_off(false)
                }
            }
            Routing => match routing_choice(p) {
                0 => aurora_i18n::tr!("ui-land-overview-arrival-fixed"),
                1 => aurora_i18n::tr!("ui-land-overview-arrival-anywhere"),
                _ => aurora_i18n::tr!("ui-land-overview-arrival-blocked"),
            }
            .to_owned(),
            LandingPoint => {
                let l = p.user_location;
                if l == glam::Vec3::ZERO {
                    aurora_i18n::tr!("status-none").to_owned()
                } else {
                    format!("{}, {}, {}", l.x.round(), l.y.round(), l.z.round())
                }
            }
            SeeAvatars => on_off(p.see_avatars),
            Fly => who_words(if flag(p, pf::ALLOW_FLY) { Who::Everyone } else { Who::OnlyYou }).to_owned(),
            Build => who_words(who(p, pf::CREATE_OBJECTS, pf::CREATE_GROUP_OBJECTS)).to_owned(),
            ObjectEntry => who_words(who(p, pf::ALLOW_ALL_OBJECT_ENTRY, pf::ALLOW_GROUP_OBJECT_ENTRY)).to_owned(),
            Scripts => who_words(who(p, pf::ALLOW_OTHER_SCRIPTS, pf::ALLOW_GROUP_SCRIPTS)).to_owned(),
            Terrain => who_words(if flag(p, pf::ALLOW_TERRAFORM) {
                Who::Everyone
            } else {
                Who::OnlyYou
            })
            .to_owned(),
            Safe => on_off(!flag(p, pf::ALLOW_DAMAGE)),
            Push => on_off(flag(p, pf::RESTRICT_PUSHOBJECT)),
            AutoReturn => minutes_words(c.clean_time),
            Voice => match voice_choice(p) {
                0 => aurora_i18n::tr!("ui-land-state-on"),
                1 => aurora_i18n::tr!("ui-land-m-parcel-only"),
                _ => aurora_i18n::tr!("ui-land-state-off"),
            }
            .to_owned(),
            SoundLocal => on_off(flag(p, pf::SOUND_LOCAL)),
            AvatarSounds => match avatar_sounds_choice(p) {
                0 => aurora_i18n::tr!("common-everyone"),
                1 => aurora_i18n::tr!("common-group"),
                _ => aurora_i18n::tr!("ui-land-m-no-one"),
            }
            .to_owned(),
            Music => excerpt(&p.music_url),
            MediaUrl => excerpt(&p.media_url),
            MediaDesc => excerpt(&p.media.desc),
            MediaType => super::media::widget(&p.media.mime).map_or_else(|| aurora_i18n::tr!("status-none").to_owned(), |w| w.1.to_owned()),
            MediaScale => on_off(p.media.auto_scale),
            MediaSize => format!("{} × {}", p.media.width, p.media.height),
            MediaLoop => on_off(p.media.looping),
            Moap => on_off(p.media.obscure_moap),
            Experiences => aurora_i18n::tr!(
                "ui-land-manage-experiences-count",
                allowed = c.experiences.0 as i64,
                blocked = c.experiences.1 as i64
            ),
            DayCycle => aurora_i18n::tr!(
                "ui-land-m-day-words",
                length = aurora_i18n::number_text(&format!("{:.1}", c.day.0)),
                offset = aurora_i18n::number_text(&format!("{:.1}", c.day.1))
            ),
            AllowDeed => on_off(flag(p, pf::ALLOW_DEED_TO_GROUP)),
            Contribute => on_off(flag(p, pf::CONTRIBUTE_WITH_DEED)),
            Sale => {
                if !flag(p, pf::FOR_SALE) {
                    aurora_i18n::tr!("ui-land-general-not-for-sale").to_owned()
                } else {
                    let to = if p.auth_buyer.is_nil() {
                        aurora_i18n::tr!("common-everyone").to_owned()
                    } else {
                        c.name(&p.auth_buyer)
                    };
                    aurora_i18n::tr!("ui-land-m-sale-words", price = super::money(p.sale_price), who = to)
                }
            }
        }
    }

    /// What a new value `p` puts at risk, said before it is saved (the
    /// review's orange lines). `was`: the value before.
    pub(super) fn risk(self, p: &ParcelInfo, was: &ParcelInfo, c: &Context) -> Option<String> {
        use Setting::*;
        let opened = |bit: u32| flag(p, bit) && !flag(was, bit);
        match self {
            Access if access_choice(p) == 0 && access_choice(was) != 0 => Some(aurora_i18n::tr!("ui-land-m-risk-access").to_owned()),
            Build if opened(pf::CREATE_OBJECTS) => Some(aurora_i18n::tr!("ui-land-m-risk-build").to_owned()),
            Scripts if opened(pf::ALLOW_OTHER_SCRIPTS) => Some(aurora_i18n::tr!("ui-land-m-risk-scripts").to_owned()),
            Terrain if opened(pf::ALLOW_TERRAFORM) => Some(aurora_i18n::tr!("ui-land-m-risk-terrain").to_owned()),
            Safe if opened(pf::ALLOW_DAMAGE) => Some(aurora_i18n::tr!("ui-land-m-risk-damage").to_owned()),
            InSearch if opened(pf::SHOW_DIRECTORY) => Some(aurora_i18n::tr!(
                "ui-land-m-risk-search",
                fee = super::money(super::options::DIRECTORY_FEE)
            )),
            AutoReturn if (1..15).contains(&c.clean_time) => Some(aurora_i18n::tr!("ui-land-m-risk-auto-return").to_owned()),
            Sale if flag(p, pf::FOR_SALE) => {
                let mut lines = vec![if p.auth_buyer.is_nil() {
                    aurora_i18n::tr!("ui-land-m-risk-sale-anyone", price = super::money(p.sale_price))
                } else {
                    aurora_i18n::tr!(
                        "ui-land-m-risk-sale-buyer",
                        who = c.name(&p.auth_buyer),
                        price = super::money(p.sale_price)
                    )
                }];
                if flag(p, pf::SELL_PARCEL_OBJECTS) {
                    lines.push(aurora_i18n::tr!("ui-land-m-risk-sale-objects").to_owned());
                }
                Some(lines.join(" "))
            }
            _ => None,
        }
    }

    /// Whether `query` finds it: the start of a word of its name, its
    /// section or its other words.
    pub(super) fn matches(self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return false;
        }
        let words = format!("{} {} {}", self.name(), self.section().label(), self.keywords()).to_lowercase();
        q.split_whitespace()
            .all(|part| words.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(part)))
    }
}

/// How many of the five abilities everyone has (the Options line).
pub(super) fn open_to_everyone(p: &ParcelInfo) -> usize {
    [
        pf::ALLOW_FLY,
        pf::CREATE_OBJECTS,
        pf::ALLOW_ALL_OBJECT_ENTRY,
        pf::ALLOW_OTHER_SCRIPTS,
        pf::ALLOW_TERRAFORM,
    ]
    .iter()
    .filter(|b| flag(p, **b))
    .count()
}

/// The section's state line under its name in the sidebar.
pub(super) fn state_line(sec: Section, p: &ParcelInfo, c: &Context, has_day: bool) -> String {
    match sec {
        Section::General => {
            if flag(p, pf::SHOW_DIRECTORY) {
                aurora_i18n::tr!("ui-land-m-state-in-search", category = Setting::Category.words(p, c))
            } else {
                aurora_i18n::tr!("ui-land-m-state-not-in-search").to_owned()
            }
        }
        Section::Access => Setting::Access.words(p, c),
        Section::Options => aurora_i18n::tr!("ui-land-m-state-options", n = open_to_everyone(p) as i64),
        Section::Objects => {
            if c.clean_time > 0 {
                aurora_i18n::tr!("ui-land-m-state-auto-return", time = minutes_words(c.clean_time))
            } else {
                aurora_i18n::tr!("ui-land-m-state-auto-return-off").to_owned()
            }
        }
        Section::Media => {
            let voice = if voice_choice(p) == 2 {
                aurora_i18n::tr!("ui-land-m-state-voice-off")
            } else {
                aurora_i18n::tr!("ui-land-m-state-voice-on")
            };
            if p.music_url.trim().is_empty() {
                voice.to_owned()
            } else {
                format!("{voice} · {}", aurora_i18n::tr!("ui-land-m-state-music"))
            }
        }
        Section::Experiences => Setting::Experiences.words(p, c),
        Section::Environment => if has_day {
            aurora_i18n::tr!("ui-land-m-state-own-day")
        } else {
            aurora_i18n::tr!("ui-land-manage-env-region")
        }
        .to_owned(),
        Section::Ownership => {
            if flag(p, pf::FOR_SALE) {
                aurora_i18n::tr!("ui-land-m-state-for-sale", price = super::money(p.sale_price))
            } else {
                aurora_i18n::tr!("ui-land-general-not-for-sale").to_owned()
            }
        }
    }
}

/// A fix "Worth a look" offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fix {
    /// Auto return after this many minutes.
    AutoReturn(i32),
    /// Only the owner (and officers) edit the terrain.
    OwnTerrain,
}

/// Something worth a look in a setup already in place, with its fix.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Worth {
    pub sections: &'static [Section],
    pub text: &'static str,
    pub fix: Fix,
}

/// What "Worth a look" points out on the parcel as shown.
pub(super) fn worth_a_look(p: &ParcelInfo, clean_time: i32) -> Vec<Worth> {
    let mut out = Vec::new();
    if flag(p, pf::CREATE_OBJECTS) && clean_time <= 0 {
        out.push(Worth {
            sections: &[Section::Options, Section::Objects],
            text: aurora_i18n::tr!("ui-land-m-worth-build"),
            fix: Fix::AutoReturn(60),
        });
    }
    if flag(p, pf::ALLOW_TERRAFORM) {
        out.push(Worth {
            sections: &[Section::Options],
            text: aurora_i18n::tr!("ui-land-m-worth-terrain"),
            fix: Fix::OwnTerrain,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(names: &std::collections::HashMap<uuid::Uuid, String>) -> Context<'_> {
        Context {
            names,
            sim_access: 21,
            clean_time: 0,
            day: (24.0, 0.0),
            experiences: (1, 1),
        }
    }

    /// Every setting has a name, an icon and a section; every field and
    /// flag bit a stage tracks belongs to one setting at most.
    #[test]
    fn every_setting_is_described_once() {
        let mut fields = 0u64;
        let mut bits = 0u32;
        for s in Setting::ALL {
            assert!(!s.name().is_empty(), "{s:?}");
            assert!(!s.icon().is_empty(), "{s:?}");
            let (f, b) = s.covers();
            assert_eq!(fields & f, 0, "{s:?} shares a field");
            assert_eq!(bits & b, 0, "{s:?} shares a bit");
            fields |= f;
            bits |= b;
        }
    }

    /// A staged change shows on the setting it belongs to.
    #[test]
    fn the_stage_says_which_settings_changed() {
        let p = ParcelInfo {
            local_id: 1,
            flags: pf::ALLOW_FLY,
            ..Default::default()
        };
        let mut st = Stage::default();
        st.update(&p, |u| u.flags &= !pf::ALLOW_FLY);
        st.set_clean_time(0, 60);
        let changed: Vec<Setting> = Setting::ALL.into_iter().filter(|s| s.changed(&st)).collect();
        assert_eq!(changed, vec![Setting::Fly, Setting::AutoReturn]);
    }

    #[test]
    fn words_and_risks() {
        let names = std::collections::HashMap::new();
        let c = ctx(&names);
        let was = ParcelInfo {
            flags: pf::CREATE_GROUP_OBJECTS,
            ..Default::default()
        };
        let now = ParcelInfo {
            flags: pf::CREATE_GROUP_OBJECTS | pf::CREATE_OBJECTS,
            ..Default::default()
        };
        assert_eq!(Setting::Build.words(&was, &c), aurora_i18n::tr!("common-group"));
        assert_eq!(Setting::Build.words(&now, &c), aurora_i18n::tr!("common-everyone"));
        assert!(Setting::Build.risk(&now, &was, &c).is_some());
        assert!(Setting::Build.risk(&was, &now, &c).is_none(), "closing is no risk");
        assert_eq!(minutes_words(0), aurora_i18n::tr!("ui-land-state-off"));
        assert_eq!(minutes_words(120), aurora_i18n::tr!("ui-land-m-hours", n = 2));
        assert_eq!(minutes_words(1440), aurora_i18n::tr!("ui-land-m-days", n = 1));
        assert_eq!(minutes_words(45), aurora_i18n::tr!("ui-land-m-minutes", n = 45));
    }

    /// The search finds a setting by the start of a word of its name, its
    /// section or its other words.
    #[test]
    fn the_search_matches_word_starts() {
        assert!(Setting::Fly.matches(&aurora_i18n::tr!("ui-land-overview-fly").to_lowercase()[..2]));
        assert!(Setting::Passes.matches(&aurora_i18n::tr!("ui-land-m-sell-passes")[..4]));
        assert!(!Setting::Fly.matches(""));
        assert!(!Setting::Fly.matches("zzzz"));
    }

    #[test]
    fn worth_a_look_points_at_open_building_without_auto_return() {
        let open = ParcelInfo {
            flags: pf::CREATE_OBJECTS,
            ..Default::default()
        };
        let w = worth_a_look(&open, 0);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].fix, Fix::AutoReturn(60));
        assert!(worth_a_look(&open, 60).is_empty());
        let terrain = ParcelInfo {
            flags: pf::ALLOW_TERRAFORM,
            ..Default::default()
        };
        assert_eq!(worth_a_look(&terrain, 0)[0].fix, Fix::OwnTerrain);
    }
}
