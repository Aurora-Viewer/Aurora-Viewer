// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmessage/llclassifiedflags.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright 2005, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llavatarpropertiesprocessor.cpp,
//   newview/llavatarpropertiesprocessor.h, llmessage/llclassifiedflags.h,
//   newview/lldateutil.cpp, newview/lldateutil.h,
//   newview/llpanelplaceprofile.cpp, newview/llpanelplaceprofile.h,
//   newview/llpanelprofile.cpp, newview/llpanelprofile.h,
//   newview/llpanelprofileclassifieds.cpp, newview/llpanelprofilepicks.cpp,
//   newview/llpanelprofilepicks.h
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel) and Beq Janus (FS:Beq; both:
//     profiles over UDP kept for OpenSim)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Avatar profiles: the AgentProfile capability reply and the legacy
//! AvatarPropertiesReply, as LLAvatarPropertiesProcessor reads them
//! (`newview/llavatarpropertiesprocessor.cpp` in Firestorm, originally
//! LGPL 2.1), plus the civil-date helpers of `LLDate` / `LLDateUtil`.

use aurora_llsd::Llsd;
use uuid::Uuid;

/// AVATAR_* flags of LLAvatarData (llavatarpropertiesprocessor.h).
pub mod flags {
    pub const ALLOW_PUBLISH: u32 = 1 << 0;
    pub const IDENTIFIED: u32 = 1 << 2;
    pub const TRANSACTED: u32 = 1 << 3;
    pub const ONLINE: u32 = 1 << 4;
}

/// A group shown in a profile.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileGroup {
    pub id: Uuid,
    pub name: String,
    pub insignia: Uuid,
}

/// AvatarGroupsReply as the event queue carries it: the avatar and its groups.
/// OpenSim sends this reply through the event queue only
/// (LLClientView.SendAvatarGroupsReply), where Second Life sends the UDP
/// message; the fields are the template's, read as
/// LLAvatarPropertiesProcessor::processAvatarGroupsReply reads them
/// (indra/newview/llavatarpropertiesprocessor.cpp). None without an avatar id
/// or without a group list: only a list that is there, even empty, may
/// replace the groups known.
pub fn parse_avatar_groups(body: &Llsd) -> Option<(Uuid, Vec<ProfileGroup>)> {
    let avatar = body["AgentData"][0]["AvatarID"].as_uuid();
    if avatar.is_nil() || !matches!(body["GroupData"], Llsd::Array(_)) {
        return None;
    }
    let groups = body["GroupData"]
        .as_array()
        .iter()
        .filter(|g| !g["GroupID"].as_uuid().is_nil())
        .map(|g| ProfileGroup {
            id: g["GroupID"].as_uuid(),
            name: g["GroupName"].as_str().to_owned(),
            insignia: g["GroupInsigniaID"].as_uuid(),
        })
        .collect();
    Some((avatar, groups))
}

/// Everything a profile shows (LLAvatarData).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AvatarProfile {
    pub id: Uuid,
    pub sl_image: Uuid,
    pub fl_image: Uuid,
    pub partner: Uuid,
    pub sl_about: String,
    pub fl_about: String,
    /// Registration date, seconds since the Unix epoch (UTC).
    pub born: Option<f64>,
    /// `hide_age`; None when the server does not support it
    /// (isHideAgeSupportedByServer).
    pub hide_age: Option<bool>,
    /// "lifetime", "secondlifetime_premium"... (badges).
    pub customer_type: String,
    /// Our private notes about this avatar (None: not sent).
    pub notes: Option<String>,
    /// Online status; None when the server did not say (AVATAR_ONLINE_UNDEFINED).
    pub online: Option<bool>,
    /// `flags` bits.
    pub flags: u32,
    /// Account type index: 0 resident, 1 trial, 2 charter member, 3 Linden.
    pub caption_index: u8,
    /// Special account caption, shown instead of the type ("El Jefe!").
    pub caption_text: String,
    pub groups: Vec<ProfileGroup>,
    /// Picks (id, name).
    pub picks: Vec<(Uuid, String)>,
    /// Came from AvatarPropertiesReply (no groups, picks or notes).
    pub legacy: bool,
}

impl AvatarProfile {
    pub fn allow_publish(&self) -> bool {
        self.flags & flags::ALLOW_PUBLISH != 0
    }
}

/// A pick (PickInfoReply / PickInfoUpdate).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PickInfo {
    pub id: Uuid,
    pub creator: Uuid,
    pub parcel: Uuid,
    pub name: String,
    pub desc: String,
    pub snapshot: Uuid,
    pub sim_name: String,
    /// Global position, meters.
    pub pos_global: glam::DVec3,
    pub sort_order: i32,
    pub enabled: bool,
}

/// CLASSIFIED_FLAG_* (llclassifiedflags.h).
pub mod classified_flags {
    pub const MATURE: u8 = 1 << 1;
    pub const QUERY_INC_MATURE: u8 = 1 << 3;
    pub const AUTO_RENEW: u8 = 1 << 5;

    /// The flags a classified is saved with: pack_classified_flags_request
    /// (auto_renew, false, mature, false), as LLPanelProfileClassified::getFlags
    /// (llmessage/llclassifiedflags.cpp, originally LGPL 2.1).
    pub fn request(auto_renew: bool, mature: bool) -> u8 {
        let mut flags = 0;
        if mature {
            flags |= QUERY_INC_MATURE;
        }
        if auto_renew {
            flags |= AUTO_RENEW;
        }
        flags
    }

    /// is_cf_mature.
    pub fn is_mature(flags: u8) -> bool {
        flags & (MATURE | QUERY_INC_MATURE) != 0
    }
}

/// The least a new classified costs on Second Life
/// (MINIMUM_PRICE_FOR_LISTING of llpanelprofileclassifieds.cpp).
pub const MINIMUM_PRICE_FOR_LISTING: i32 = 50;

/// What the owner of a classified sees of its clicks (the SearchStatRequest
/// capability, LLPanelProfileClassified::handleSearchStatResponse): the
/// clicks from profiles and from the search, added up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClassifiedStats {
    pub teleport: i32,
    pub map: i32,
    pub profile: i32,
}

impl ClassifiedStats {
    pub fn from_llsd(v: &aurora_llsd::Llsd) -> ClassifiedStats {
        let n = |k: &str| v[k].as_i32();
        ClassifiedStats {
            teleport: n("teleport_clicks") + n("search_teleport_clicks"),
            map: n("map_clicks") + n("search_map_clicks"),
            profile: n("profile_clicks") + n("search_profile_clicks"),
        }
    }
}

/// A click on a classified, reported to the SearchStatTracking capability
/// (LLPanelProfileClassified::sendClickMessage).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassifiedClick {
    Profile,
    Map,
    Teleport,
}

impl ClassifiedClick {
    pub fn name(self) -> &'static str {
        match self {
            ClassifiedClick::Profile => "profile",
            ClassifiedClick::Map => "map",
            ClassifiedClick::Teleport => "teleport",
        }
    }
}

/// The body of a SearchStatTracking click report.
pub fn click_body(kind: ClassifiedClick, c: &ClassifiedInfo) -> aurora_llsd::Llsd {
    let mut body = aurora_llsd::Llsd::new_map();
    body.insert("type", kind.name());
    body.insert("from_search", false);
    body.insert("classified_id", c.id);
    body.insert("parcel_id", c.parcel);
    body.insert(
        "dest_pos_global",
        aurora_llsd::Llsd::Array(vec![
            aurora_llsd::Llsd::Real(c.pos_global.x),
            aurora_llsd::Llsd::Real(c.pos_global.y),
            aurora_llsd::Llsd::Real(c.pos_global.z),
        ]),
    );
    body.insert("region_name", c.sim_name.clone());
    body
}

/// A classified ad (ClassifiedInfoReply).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClassifiedInfo {
    pub id: Uuid,
    pub creator: Uuid,
    /// Unix seconds.
    pub creation_date: u32,
    pub expiration_date: u32,
    pub category: u32,
    pub name: String,
    pub desc: String,
    pub parcel: Uuid,
    pub snapshot: Uuid,
    pub sim_name: String,
    pub pos_global: glam::DVec3,
    pub parcel_name: String,
    pub flags: u8,
    pub price: i32,
}

/// A parcel seen from afar (ParcelInfoReply, LLParcelData): picks of a
/// profile, place details of a place link.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParcelSummary {
    pub id: Uuid,
    pub owner: Uuid,
    pub name: String,
    pub desc: String,
    pub actual_area: i32,
    pub billable_area: i32,
    /// 0x1 mature region, 0x2 adult region (LLPanelPlaceProfile::processParcelInfo).
    pub flags: u8,
    pub sim_name: String,
    pub global: glam::DVec3,
    pub snapshot: Uuid,
    /// Traffic (dwell).
    pub dwell: f32,
    pub sale_price: i32,
    pub auction_id: i32,
}

/// LLPanelProfilePick::createLocationText: the non-empty parts joined with
/// ", ", then "  (x, y, z)" in region coordinates (two spaces, like LL).
pub fn location_text(parts: &[&str], pos: glam::DVec3) -> String {
    let mut s = parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(", ");
    if !s.is_empty() {
        s.push(' ');
    }
    if pos != glam::DVec3::ZERO {
        let (x, y, z) = (pos.x.round() as i64, pos.y.round() as i64, pos.z.round() as i64);
        s.push_str(&format!(" ({}, {}, {z})", x.rem_euclid(256), y.rem_euclid(256)));
    }
    s
}

/// GET <AgentProfile>/<id> reply (requestAvatarPropertiesCoro). None when
/// the reply is about another avatar than the one asked for.
pub fn parse_agent_profile(requested: Uuid, v: &Llsd) -> Option<AvatarProfile> {
    if v["id"].as_uuid() != requested {
        return None;
    }
    let mut flags = 0;
    for (key, bit) in [
        ("allow_publish", flags::ALLOW_PUBLISH),
        ("identified", flags::IDENTIFIED),
        ("transacted", flags::TRANSACTED),
    ] {
        if v[key].as_bool() {
            flags |= bit;
        }
    }
    let online = (!v["online"].is_undef()).then(|| v["online"].as_bool());
    if online == Some(true) {
        flags |= flags::ONLINE;
    }
    let born = match &v["member_since"] {
        Llsd::Date(d) => Some(*d),
        Llsd::String(s) => parse_iso_date(s),
        _ => None,
    };
    // "charter_member" won't be present if "caption" is set
    let (caption_index, caption_text) = if v.has("charter_member") {
        (v["charter_member"].as_i32().clamp(0, 255) as u8, String::new())
    } else {
        (0, v["caption"].to_string_value())
    };
    Some(AvatarProfile {
        id: requested,
        sl_image: v["sl_image_id"].as_uuid(),
        fl_image: v["fl_image_id"].as_uuid(),
        partner: v["partner_id"].as_uuid(),
        sl_about: v["sl_about_text"].to_string_value(),
        fl_about: v["fl_about_text"].to_string_value(),
        born,
        hide_age: v.has("hide_age").then(|| v["hide_age"].as_bool()),
        customer_type: v["customer_type"].to_string_value(),
        notes: v.has("notes").then(|| v["notes"].to_string_value()),
        online,
        flags,
        caption_index,
        caption_text,
        groups: v["groups"]
            .as_array()
            .iter()
            .map(|g| ProfileGroup {
                id: g["id"].as_uuid(),
                name: g["name"].to_string_value(),
                insignia: g["image_id"].as_uuid(),
            })
            .filter(|g| !g.id.is_nil())
            .collect(),
        picks: v["picks"]
            .as_array()
            .iter()
            .map(|p| (p["id"].as_uuid(), p["name"].to_string_value()))
            .filter(|p| !p.0.is_nil())
            .collect(),
        legacy: false,
    })
}

/// CharterMember of AvatarPropertiesReply: one byte is the account type
/// index, a longer field the special caption (processAvatarPropertiesReply).
pub fn parse_charter_member(field: &[u8]) -> (u8, String) {
    match field.len() {
        0 => (0, String::new()),
        1 => (field[0], String::new()),
        _ => (0, aurora_msg::field_str(field)),
    }
}

/// "mm/dd/yyyy" in Pacific time, as BornOn is sent
/// (LLDateUtil::dateFromPDTString: midnight + 8 hours).
pub fn parse_pdt_date(s: &str) -> Option<f64> {
    let mut it = s.trim().split('/').map(|p| p.trim().parse::<i64>());
    let (m, d, y) = (it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((days_from_civil(y, m as u32, d as u32) * 86_400 + 8 * 3600) as f64)
}

/// "yyyy-mm-dd..." (an ISO date sent as a string).
fn parse_iso_date(s: &str) -> Option<f64> {
    let mut it = s.get(..10)?.split('-').map(|p| p.parse::<i64>());
    let (y, m, d) = (it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((days_from_civil(y, m as u32, d as u32) * 86_400) as f64)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// (year, month, day) of a day count since 1970-01-01 (LLDate::split, UTC).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

/// What AvatarPropertiesUpdate carries: the whole of our profile, which the
/// simulator takes as it is. A grid without `AgentProfile` (OpenSim) only
/// saves this way, so a change is laid over the profile we last received
/// (LLAvatarPropertiesProcessor::sendAvatarPropertiesUpdate).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OwnProfile {
    pub sl_image: Uuid,
    pub fl_image: Uuid,
    pub sl_about: String,
    pub fl_about: String,
    pub allow_publish: bool,
    pub profile_url: String,
}

impl OwnProfile {
    /// The profile with an `AgentProfile` change (the keys LLPanelProfile
    /// saves) laid over it; `None` when it holds a key the message cannot
    /// carry.
    pub fn with_change(&self, data: &aurora_llsd::Llsd) -> Option<OwnProfile> {
        let mut out = self.clone();
        for key in data.as_map()?.keys() {
            match key.as_str() {
                "sl_image_id" => out.sl_image = data[key.as_str()].as_uuid(),
                "fl_image_id" => out.fl_image = data[key.as_str()].as_uuid(),
                "sl_about_text" => out.sl_about = data[key.as_str()].to_string_value(),
                "fl_about_text" => out.fl_about = data[key.as_str()].to_string_value(),
                "allow_publish" => out.allow_publish = data[key.as_str()].as_bool(),
                "profile_url" => out.profile_url = data[key.as_str()].to_string_value(),
                _ => return None,
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_llsd::llsd_map;

    #[test]
    fn civil_round_trip() {
        for days in [-1000, 0, 11_016, 19_000, 20_735] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[test]
    fn pdt_date() {
        let t = parse_pdt_date("05/12/2007").expect("valid date");
        assert_eq!(civil_from_days((t / 86_400.0) as i64), (2007, 5, 12));
        assert_eq!(t as i64 % 86_400, 8 * 3600);
        assert!(parse_pdt_date("2007-05-12").is_none());
        assert!(parse_pdt_date("13/01/2007").is_none());
    }

    #[test]
    fn agent_profile_reply() {
        let id = Uuid::from_u128(7);
        let v = llsd_map! {
            "id" => Llsd::Uuid(id),
            "sl_about_text" => "Bonjour",
            "member_since" => Llsd::Date(1_178_928_000.0),
            "hide_age" => false,
            "online" => true,
            "transacted" => true,
            "charter_member" => 2,
            "notes" => "ma note",
            "groups" => Llsd::Array(vec![llsd_map! { "id" => Llsd::Uuid(Uuid::from_u128(9)), "name" => "Loups" }]),
            "picks" => Llsd::Array(vec![llsd_map! { "id" => Llsd::Uuid(Uuid::from_u128(3)), "name" => "Plage" }]),
        };
        let p = parse_agent_profile(id, &v).expect("same avatar");
        assert_eq!(p.sl_about, "Bonjour");
        assert_eq!(p.born, Some(1_178_928_000.0));
        assert_eq!(p.hide_age, Some(false));
        assert_eq!(p.online, Some(true));
        assert_eq!(p.flags, flags::TRANSACTED | flags::ONLINE);
        assert_eq!(p.caption_index, 2);
        assert_eq!(p.notes.as_deref(), Some("ma note"));
        assert_eq!(p.groups[0].name, "Loups");
        assert_eq!(p.picks, vec![(Uuid::from_u128(3), "Plage".to_owned())]);
        // no "online" key: unknown; no "hide_age": not supported
        let p = parse_agent_profile(id, &llsd_map! { "id" => Llsd::Uuid(id), "caption" => "El Jefe!" }).expect("same avatar");
        assert_eq!((p.online, p.hide_age), (None, None));
        assert_eq!(p.caption_text, "El Jefe!");
        // reply about someone else
        assert!(parse_agent_profile(Uuid::from_u128(8), &v).is_none());
    }

    /// OpenSim's AvatarGroupsReply (event queue): an empty list still names
    /// the avatar, so that the groups known are cleared.
    #[test]
    fn avatar_groups_from_the_event_queue() {
        let (avatar, group, insignia) = (Uuid::from_u128(7), Uuid::from_u128(9), Uuid::from_u128(11));
        let agent = || {
            Llsd::Array(vec![llsd_map! {
                "AgentID" => Llsd::Uuid(Uuid::from_u128(1)),
                "AvatarID" => Llsd::Uuid(avatar)
            }])
        };
        let body = llsd_map! {
            "AgentData" => agent(),
            "GroupData" => Llsd::Array(vec![
                llsd_map! {
                    "GroupTitle" => "Member",
                    "GroupID" => Llsd::Uuid(group),
                    "GroupName" => "Loups",
                    "GroupInsigniaID" => Llsd::Uuid(insignia)
                },
                llsd_map! { "GroupID" => Llsd::Uuid(Uuid::nil()), "GroupName" => "" },
            ])
        };
        let (who, groups) = parse_avatar_groups(&body).expect("an avatar");
        assert_eq!(who, avatar);
        assert_eq!(
            groups,
            vec![ProfileGroup {
                id: group,
                name: "Loups".into(),
                insignia
            }]
        );

        let none = llsd_map! { "AgentData" => agent(), "GroupData" => Llsd::Array(Vec::new()) };
        assert_eq!(parse_avatar_groups(&none), Some((avatar, Vec::new())));
        assert_eq!(parse_avatar_groups(&llsd_map! { "GroupData" => Llsd::Array(Vec::new()) }), None);
        // no list, or one that is not a list: not an empty one
        assert_eq!(parse_avatar_groups(&llsd_map! { "AgentData" => agent() }), None);
        assert_eq!(parse_avatar_groups(&llsd_map! { "AgentData" => agent(), "GroupData" => "" }), None);
    }

    #[test]
    fn location() {
        let p = glam::DVec3::new(256_000.0 + 128.4, 512.0 + 64.0, 22.6);
        assert_eq!(location_text(&["", "Plage", "Aurora"], p), "Plage, Aurora  (128, 64, 23)");
        assert_eq!(location_text(&["Plage"], glam::DVec3::ZERO), "Plage ");
    }

    #[test]
    fn charter_member_field() {
        assert_eq!(parse_charter_member(&[3]), (3, String::new()));
        assert_eq!(parse_charter_member(b"El Jefe!\0"), (0, "El Jefe!".to_owned()));
    }

    #[test]
    fn classified_flags_and_clicks() {
        use classified_flags::*;
        // pack_classified_flags_request(auto_renew, false, mature, false)
        assert_eq!(request(false, false), 0);
        assert_eq!(request(true, false), AUTO_RENEW);
        assert_eq!(request(false, true), QUERY_INC_MATURE);
        assert!(is_mature(request(true, true)) && is_mature(MATURE) && !is_mature(AUTO_RENEW));
        // the clicks of profiles and of the search are added up
        let reply = aurora_llsd::llsd_map! {
            "teleport_clicks" => 3, "search_teleport_clicks" => 9,
            "map_clicks" => 1, "search_map_clicks" => 3,
            "profile_clicks" => 7,
        };
        assert_eq!(
            ClassifiedStats::from_llsd(&reply),
            ClassifiedStats {
                teleport: 12,
                map: 4,
                profile: 7
            }
        );
        let c = ClassifiedInfo {
            id: Uuid::from_u128(1),
            sim_name: "Aurora".into(),
            pos_global: glam::DVec3::new(256_128.0, 256_128.0, 30.0),
            ..Default::default()
        };
        let body = click_body(ClassifiedClick::Teleport, &c);
        assert_eq!(body["type"].as_str(), "teleport");
        assert_eq!(body["region_name"].as_str(), "Aurora");
        assert!(!body["from_search"].as_bool());
        assert_eq!(body["dest_pos_global"][0].as_f64(), 256_128.0);
    }
}

#[cfg(test)]
mod own_profile_tests {
    use super::*;
    use aurora_llsd::llsd_map;

    fn own() -> OwnProfile {
        OwnProfile {
            sl_image: Uuid::from_u128(1),
            fl_image: Uuid::from_u128(2),
            sl_about: "Hello".into(),
            fl_about: "Real life".into(),
            allow_publish: true,
            profile_url: "https://example.invalid/me".into(),
        }
    }

    #[test]
    fn a_change_keeps_every_other_field_of_the_profile() {
        let changed = own().with_change(&llsd_map! { "sl_about_text" => "New text" }).unwrap();
        assert_eq!(
            changed,
            OwnProfile {
                sl_about: "New text".into(),
                ..own()
            }
        );
        let image = own().with_change(&llsd_map! { "fl_image_id" => Uuid::from_u128(9) }).unwrap();
        assert_eq!((image.fl_image, image.sl_image), (Uuid::from_u128(9), Uuid::from_u128(1)));
        let hidden = own().with_change(&llsd_map! { "allow_publish" => false }).unwrap();
        assert!(!hidden.allow_publish);
    }

    #[test]
    fn a_change_the_message_cannot_carry_is_refused() {
        assert!(own().with_change(&llsd_map! { "hide_age" => true }).is_none());
        assert!(
            own()
                .with_change(&llsd_map! { "sl_about_text" => "x", "hide_age" => true })
                .is_none()
        );
    }
}
