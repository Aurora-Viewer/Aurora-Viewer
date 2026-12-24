// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/rlvdefines.h, newview/rlvhelper.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Legacy Viewer's behaviour dictionary, in registration order: the list
//! @getcommand walks. Port of RlvBehaviourDictionary::RlvBehaviourDictionary
//! and getCommands (indra/newview/rlvhelper.cpp, originally LGPL 2.1).
//!
//! Only dictionary entries are listed: the @setdebug_/@getdebug_ and
//! @setenv_/@getenv_ names, @setrot and the local modifiers
//! (`setoverlay_alpha`, `setsphere_mode`…) remain invisible and never
//! appear in a @getcommand reply.

/// RLV_TYPE_ADDREM, RLV_TYPE_FORCE and RLV_TYPE_REPLY (indra/newview/rlvdefines.h).
pub(super) const ADD: u8 = 0b0011;
pub(super) const FORCE: u8 = 0b0100;
pub(super) const REPLY: u8 = 0b1000;
/// RlvBehaviourInfo::BHVR_STRICT: also listed with "_sec".
const STRICT: u8 = 0b1_0000;
/// RlvBehaviourInfo::BHVR_EXPERIMENTAL: left out by addEntry when
/// RLVaExperimentalCommands is off.
const EXPERIMENTAL: u8 = 0b10_0000;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum VersionKind {
    Life,
    Love,
    Numeric,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Route {
    World,
    Viewer,
    Modifier(&'static str),
    Tween,
    Version(VersionKind),
    Overlay,
    OverlayAlpha,
}

#[derive(Copy, Clone)]
struct Row {
    name: &'static str,
    flags: u8,
    route: Route,
}

const fn world(name: &'static str, flags: u8) -> Row {
    Row {
        name,
        flags,
        route: Route::World,
    }
}
const fn viewer(name: &'static str, flags: u8) -> Row {
    Row {
        name,
        flags,
        route: Route::Viewer,
    }
}
const fn modifier(name: &'static str, base: &'static str) -> Row {
    Row {
        name,
        flags: FORCE,
        route: Route::Modifier(base),
    }
}
const fn version(name: &'static str, kind: VersionKind) -> Row {
    Row {
        name,
        flags: REPLY,
        route: Route::Version(kind),
    }
}

impl Row {
    fn visible(self) -> bool {
        self.route != Route::OverlayAlpha
    }

    fn accepts(self, c: &super::Command) -> bool {
        use super::Param;
        let form = match c.param {
            Param::Reply(_) => REPLY,
            Param::Force => FORCE,
            Param::Add | Param::Remove => ADD,
            Param::Clear => return false,
        };
        self.flags & form != 0 && (!c.strict || self.flags & STRICT != 0)
    }
}

// Extensions are accepted but never enumerated by @getcommand.
const EXTENSIONS: &[Row] = &[
    world("setrot", FORCE),
    viewer("setdebug_avatarsex", FORCE),
    viewer("setdebug_renderresolutiondivisor", FORCE),
    viewer("getdebug_aspectratio", REPLY),
    viewer("getdebug_avatarsex", REPLY),
    viewer("getdebug_renderresolutiondivisor", REPLY),
    viewer("getdebug_restrainedloveforbidgivetorlv", REPLY),
    viewer("getdebug_restrainedlovenosetenv", REPLY),
    viewer("getdebug_windlightuseatmosshaders", REPLY),
    modifier("setoverlay_texture", "setoverlay"),
    modifier("setoverlay_tint", "setoverlay"),
    modifier("setsphere_mode", "setsphere"),
    modifier("setsphere_origin", "setsphere"),
    modifier("setsphere_color", "setsphere"),
    modifier("setsphere_distmin", "setsphere"),
    modifier("setsphere_distmax", "setsphere"),
    modifier("setsphere_distextend", "setsphere"),
    modifier("setsphere_param", "setsphere"),
    modifier("setsphere_tween", "setsphere"),
    modifier("setsphere_valuemin", "setsphere"),
    modifier("setsphere_valuemax", "setsphere"),
];

// Discovery preserves registration order. For execution a name may carry
// a restriction and a separate queued form. Only queued forms need a host.
fn handler(name: &str) -> Option<&'static Row> {
    use std::{collections::HashMap, sync::LazyLock};
    static INDEX: LazyLock<HashMap<&'static str, Row>> = LazyLock::new(|| {
        let mut index = HashMap::new();
        for &row in ENTRIES.iter().chain(EXTENSIONS) {
            let current = index.entry(row.name).or_insert(row);
            current.flags |= row.flags;
            if row.route != Route::World {
                current.route = row.route;
            }
        }
        index
    });
    INDEX.get(name)
}
pub(super) fn supports(name: &str, flag: u8) -> bool {
    handler(name).is_some_and(|row| row.flags & flag != 0)
}
pub(super) fn strict(name: &str) -> bool {
    supports(name, STRICT)
}
pub(super) fn experimental(name: &str) -> bool {
    supports(name, EXPERIMENTAL)
}
pub(super) fn route(name: &str) -> Route {
    handler(name).map_or_else(
        || {
            if name.starts_with("getdebug_") {
                Route::Viewer
            } else {
                Route::World
            }
        },
        |r| r.route,
    )
}
pub(super) fn queued(name: &str, force: bool) -> bool {
    let flag = if force { FORCE } else { REPLY };
    handler(name).is_some_and(|r| r.flags & flag != 0 && matches!(r.route, Route::World | Route::Viewer | Route::Version(_)))
        || super::environment::supports(name, force)
        || (!force && name.strip_prefix("getdebug_").is_some_and(|suffix| !suffix.is_empty()))
}
pub(super) fn version_kind(name: &str) -> Option<VersionKind> {
    // Normal command parsing has already folded case. Only the raw
    // compatibility scan needs to handle a mixed-case command name.
    let folded;
    let key = if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
        folded = name.to_ascii_lowercase();
        folded.as_str()
    } else {
        name
    };
    match route(key) {
        Route::Version(kind) => Some(kind),
        _ => None,
    }
}

pub(super) enum Resolution {
    Standard,
    Version(VersionKind),
    Overlay,
    OverlayAlpha,
    UnsetRemoval,
    Invalid,
}

pub(super) fn resolve(command: &super::Command) -> Resolution {
    let Some(row) = handler(&command.behaviour) else {
        return Resolution::Standard;
    };
    if matches!(row.route, Route::World | Route::Viewer | Route::Modifier(_) | Route::Tween) {
        return Resolution::Standard;
    }
    if !row.accepts(command) || (row.route == Route::Overlay && !command.option.is_empty()) {
        return if command.param == super::Param::Remove && row.route != Route::OverlayAlpha {
            Resolution::UnsetRemoval
        } else {
            Resolution::Invalid
        };
    }
    match row.route {
        Route::World | Route::Viewer | Route::Modifier(_) | Route::Tween => Resolution::Standard,
        Route::Version(kind) => Resolution::Version(kind),
        Route::Overlay => Resolution::Overlay,
        Route::OverlayAlpha => Resolution::OverlayAlpha,
    }
}

/// The entries of RlvBehaviourDictionary's constructor, one per addEntry, with
/// their parameter type and flags (a processor's type comes from its base:
/// RlvBehaviourProcessor and the toggles are ADDREM, RlvForceProcessor FORCE,
/// RlvReplyProcessor REPLY).
const ENTRIES: &[Row] = &[
    world("acceptpermission", ADD),
    world("accepttp", ADD | STRICT),
    world("accepttprequest", ADD | STRICT),
    world("addattach", ADD),
    world("addoutfit", ADD),
    world("allowidle", ADD | EXPERIMENTAL),
    world("alwaysrun", ADD),
    world("attachthis", ADD),
    world("attachallthis", ADD),
    world("attachthis_except", ADD),
    world("attachallthis_except", ADD),
    world("buy", ADD),
    world("chatwhisper", ADD),
    world("chatnormal", ADD),
    world("chatshout", ADD),
    world("detach", ADD),
    world("detachthis", ADD),
    world("detachallthis", ADD),
    world("detachthis_except", ADD),
    world("detachallthis_except", ADD),
    world("edit", ADD),
    world("editattach", ADD),
    world("editobj", ADD),
    world("editworld", ADD),
    world("viewtransparent", ADD | EXPERIMENTAL),
    world("viewwireframe", ADD | EXPERIMENTAL),
    world("emote", ADD),
    world("fartouch", ADD),
    world("fly", ADD),
    world("interact", ADD),
    world("jump", ADD),
    world("notify", ADD),
    world("pay", ADD),
    world("permissive", ADD),
    world("recvchat", ADD | STRICT),
    world("recvchatfrom", ADD | STRICT),
    world("recvemote", ADD | STRICT),
    world("recvemotefrom", ADD | STRICT),
    world("recvim", ADD | STRICT),
    world("recvimfrom", ADD | STRICT),
    world("redirchat", ADD),
    world("rediremote", ADD),
    world("remattach", ADD),
    world("remoutfit", ADD),
    world("rez", ADD),
    world("sendchannel", ADD | STRICT),
    world("sendchannel_except", ADD | STRICT | EXPERIMENTAL),
    world("sendchat", ADD),
    world("sendim", ADD | STRICT),
    world("sendimto", ADD | STRICT),
    world("sendgesture", ADD | EXPERIMENTAL),
    world("setdebug", ADD),
    world("setenv", ADD),
    world("setgroup", ADD),
    world("share", ADD | STRICT),
    world("sharedunwear", ADD),
    world("sharedwear", ADD),
    world("showhovertext", ADD),
    world("showhovertextall", ADD),
    world("showhovertexthud", ADD),
    world("showhovertextworld", ADD),
    world("showinv", ADD),
    world("showloc", ADD),
    world("showminimap", ADD),
    world("shownames", ADD | STRICT),
    world("shownametags", ADD | STRICT),
    world("shownearby", ADD | EXPERIMENTAL),
    world("showself", ADD | EXPERIMENTAL),
    world("showselfhead", ADD | EXPERIMENTAL),
    world("showworldmap", ADD),
    world("sit", ADD),
    world("sittp", ADD),
    world("standtp", ADD),
    world("startim", ADD | STRICT),
    world("startimto", ADD | STRICT),
    world("temprun", ADD),
    world("touchall", ADD),
    world("touchattach", ADD),
    world("touchattachother", ADD),
    world("touchattachself", ADD),
    world("touchfar", ADD),
    world("touchhud", ADD),
    world("touchme", ADD),
    world("touchthis", ADD),
    world("touchworld", ADD),
    world("tplm", ADD),
    world("tploc", ADD),
    world("tplocal", ADD | EXPERIMENTAL),
    world("tplure", ADD | STRICT),
    world("tprequest", ADD | STRICT),
    world("unsharedunwear", ADD),
    world("unsharedwear", ADD),
    world("unsit", ADD),
    world("viewnote", ADD),
    world("viewscript", ADD),
    world("viewtexture", ADD),
    world("setcam", ADD),
    world("setcam_avdist", ADD),
    world("setcam_avdistmin", ADD | EXPERIMENTAL),
    world("setcam_avdistmax", ADD | EXPERIMENTAL),
    world("setcam_origindistmin", ADD | EXPERIMENTAL),
    world("setcam_origindistmax", ADD | EXPERIMENTAL),
    world("setcam_eyeoffset", ADD),
    world("setcam_eyeoffsetscale", ADD),
    world("setcam_focusoffset", ADD),
    world("setcam_fovmin", ADD),
    world("setcam_fovmax", ADD),
    world("setcam_mouselook", ADD),
    world("setcam_textures", ADD),
    world("setcam_unlock", ADD),
    world("camavdist", ADD),
    world("camdistmin", ADD),
    world("camdistmax", ADD),
    world("camtextures", ADD),
    world("camzoommin", ADD),
    world("camzoommax", ADD),
    world("camunlock", ADD),
    Row {
        name: "setoverlay",
        flags: ADD,
        route: Route::Overlay,
    },
    Row {
        name: "setoverlay_alpha",
        flags: FORCE,
        route: Route::OverlayAlpha,
    },
    world("setoverlay_touch", ADD),
    Row {
        name: "setoverlay_tween",
        flags: FORCE,
        route: Route::Tween,
    },
    world("setsphere", ADD),
    world("attach", FORCE),
    world("attachall", FORCE),
    world("attachover", FORCE),
    world("attachallover", FORCE),
    world("attachthis", FORCE),
    world("attachallthis", FORCE),
    world("attachthisover", FORCE),
    world("attachallthisover", FORCE),
    world("detach", FORCE),
    world("detachall", FORCE),
    world("detachthis", FORCE),
    world("detachallthis", FORCE),
    world("remattach", FORCE),
    world("remoutfit", FORCE),
    world("addoutfit", FORCE),
    world("addoutfitall", FORCE),
    world("addoutfitover", FORCE),
    world("addoutfitallover", FORCE),
    world("addoutfitthis", FORCE),
    world("addoutfitallthis", FORCE),
    world("addoutfitthisover", FORCE),
    world("addoutfitallthisover", FORCE),
    world("attachoverorreplace", FORCE),
    world("attachalloverorreplace", FORCE),
    world("attachthisoverorreplace", FORCE),
    world("attachallthisoverorreplace", FORCE),
    viewer("adjustheight", FORCE),
    world("detachme", FORCE),
    world("fly", FORCE),
    viewer("setcam_focus", FORCE | EXPERIMENTAL),
    viewer("setcam_eyeoffset", FORCE),
    viewer("setcam_eyeoffsetscale", FORCE),
    viewer("setcam_focusoffset", FORCE),
    viewer("setcam_fov", FORCE | EXPERIMENTAL),
    viewer("setcam_mode", FORCE | EXPERIMENTAL),
    world("setgroup", FORCE),
    world("sit", FORCE),
    world("sitground", FORCE),
    world("tpto", FORCE),
    world("unsit", FORCE),
    world("findfolder", REPLY),
    world("findfolders", REPLY),
    world("getaddattachnames", REPLY | EXPERIMENTAL),
    world("getaddoutfitnames", REPLY | EXPERIMENTAL),
    world("getattach", REPLY),
    world("getattachnames", REPLY | EXPERIMENTAL),
    viewer("getcam_avdist", REPLY | EXPERIMENTAL),
    viewer("getcam_avdistmin", REPLY | EXPERIMENTAL),
    viewer("getcam_avdistmax", REPLY | EXPERIMENTAL),
    viewer("getcam_fov", REPLY | EXPERIMENTAL),
    viewer("getcam_fovmin", REPLY | EXPERIMENTAL),
    viewer("getcam_fovmax", REPLY | EXPERIMENTAL),
    viewer("getcam_textures", REPLY | EXPERIMENTAL),
    world("getcommand", REPLY),
    world("getgroup", REPLY),
    viewer("getheightoffset", REPLY),
    world("getinv", REPLY),
    world("getinvworn", REPLY),
    world("getoutfit", REPLY),
    world("getoutfitnames", REPLY | EXPERIMENTAL),
    world("getpath", REPLY),
    world("getpathnew", REPLY),
    world("getremattachnames", REPLY | EXPERIMENTAL),
    world("getremoutfitnames", REPLY | EXPERIMENTAL),
    world("getsitid", REPLY),
    world("getstatus", REPLY),
    world("getstatusall", REPLY),
    version("version", VersionKind::Life),
    version("versionnew", VersionKind::Love),
    version("versionnum", VersionKind::Numeric),
];

/// RlvBehaviourDictionary::getCommands: every entry whose type matches `kind`
/// (0, RLV_TYPE_UNKNOWN, matches all), in order and with the duplicates of a
/// name registered for several types; a strict entry adds its "_sec" name
/// right after it. `filter` is a substring match, as `std::string::find`.
pub(super) fn commands(filter: &str, kind: u8, experimental: bool) -> Vec<String> {
    let mut list = Vec::new();
    for row in ENTRIES {
        if !row.visible() {
            continue;
        }
        let Row { name, flags, .. } = *row;
        if !experimental && flags & EXPERIMENTAL != 0 {
            continue;
        }
        if kind != 0 && flags & kind == 0 {
            continue;
        }
        if name.contains(filter) {
            list.push(name.to_owned());
        }
        if flags & STRICT != 0 {
            let strict = format!("{name}_sec");
            if strict.contains(filter) {
                list.push(strict);
            }
        }
    }
    list
}

#[test]
fn rlva_catalogue_rows_are_unambiguous() {
    let mut seen = std::collections::BTreeSet::new();
    for row in ENTRIES {
        let name = row.name;
        assert!(seen.insert((name, row.flags & (ADD | FORCE | REPLY))), "{name}");
        let target = super::canonical(name);
        assert_eq!(super::canonical(target), target);
        let kind = version_kind(&name.to_ascii_uppercase());
        assert_eq!(
            kind,
            match row.route {
                Route::Version(k) => Some(k),
                _ => None,
            }
        );
    }
    assert_eq!(version_kind("version_sec"), None);
    assert_eq!(version_kind("versionnumber"), None);
    assert_eq!(commands("version", REPLY, true), ["version", "versionnew", "versionnum"]);
}

#[test]
fn rlva_catalogue_drives_all_forms_and_feature_gates() {
    let mut seen = std::collections::HashSet::new();
    for row in ENTRIES.iter().chain(EXTENSIONS) {
        assert!(seen.insert((row.name, row.flags & (ADD | FORCE | REPLY))));
        let indexed = handler(row.name).unwrap();
        assert_eq!(indexed.flags & row.flags, row.flags);
        if row.flags & (FORCE | REPLY) != 0 {
            assert_eq!(indexed.route, row.route);
        }
    }
    assert_eq!(ENTRIES.iter().filter(|row| row.visible()).count(), 191);
    assert_eq!(ENTRIES.iter().filter(|row| row.flags & STRICT != 0).count(), 19);
    assert_eq!(ENTRIES.iter().filter(|row| row.flags & EXPERIMENTAL != 0).count(), 29);
    assert!(queued("setrot", true));
    assert!(queued("getdebug_unknown", false));
    assert!(!queued("getdebug_", false));
    assert!(!queued("setoverlay_tween", true));
    assert_eq!(route("setoverlay_tween"), Route::Tween);
    assert_eq!(route("setcam_eyeoffset"), Route::Viewer);
    assert!(supports("setcam_eyeoffset", ADD));
    for row in EXTENSIONS {
        assert!(commands(row.name, 0, true).is_empty(), "{}", row.name);
    }
}
