// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/fschathistory.cpp, newview/fschathistory.h, newview/llnetmap.cpp,
//   newview/llnetmap.h, newview/llviewerchat.cpp, newview/llviewerchat.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2001-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, mini-map colour under
//     @shownames), Kadah Coba (FS:KC, keyword colour) and Zi Ree (object IM
//     colour)
//     with changes by Ansariel Hiller (FS:Ansariel, name tag distance colours;
//     FIRE-3572, fade of chat from beyond the say range)
//     and Cinder Roxley (FS:CR, friend and Linden colours)
//   [Firestorm] newview/fsfloateraddtocontactset.cpp,
//   newview/fsfloatercontactsetconfiguration.cpp,
//   newview/fspanelcontactsets.cpp
//     (C) 2013 Cinder Roxley @ Second Life
//     Boost Software License 1.0
//   [Firestorm] newview/fsradarentry.cpp, newview/fsradarentry.h
//     Copyright (c) 2013 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/llavatarlistitem.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy (FS:PP, friend colours by contact set)
//   [Firestorm] newview/lggcontactsets.cpp, newview/lggcontactsets.h
//     Copyright (C) 2011 Greg Hendrickson (LordGregGreg Back)
//     originally LGPL 2.1 or later
//     with changes by PanteraPolnocy (friend colours by contact set)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Configurable colors (Firestorm color preferences): name tags, minimap
//! markers and chat rings, chat messages, senders and mentions. The logic
//! follows LLViewerChat::getChatColor and LLVOAvatar::getNameTagColor;
//! blocked residents come after friends (LGGContactSets::colorize).

use crate::settings::{ColorSettings, Rgba};
use crate::world::{ChatKind, ChatLine, Speaker, World};
use aurora_net::ChatType;
use egui::Color32;
use uuid::Uuid;

static GLOBAL: std::sync::RwLock<Option<ColorSettings>> = std::sync::RwLock::new(None);

/// Install the current colors (call when settings change).
pub fn set(c: &ColorSettings) {
    if let Ok(mut g) = GLOBAL.write() {
        *g = Some(*c);
    }
}

pub fn get() -> ColorSettings {
    GLOBAL.read().ok().and_then(|g| *g).unwrap_or_default()
}

/// A configured color as drawn: daltonised for the colour blindness chosen
/// in the preferences (`crate::colorblind::adapt`).
pub fn c(v: Rgba) -> Color32 {
    crate::colorblind::adapt(
        Color32::from_rgba_unmultiplied(v[0], v[1], v[2], v[3]),
        crate::colorblind::current(),
    )
}

/// A configured colour for text on the windows (chat lines, names, links):
/// `c`, then moved in lightness to read on a background chosen in
/// Preferences › Appearance (`crate::interface_colors::on_panel`). The
/// world's and the maps' colours keep `c`.
pub fn text(v: Rgba) -> Color32 {
    crate::interface_colors::on_panel(c(v))
}

/// Contact-set colours are stored in linear RGBA in the Legacy-compatible
/// file. Apply the existing colour-blind adaptation after conversion.
pub fn set_color(v: [f32; 4]) -> Color32 {
    crate::colorblind::adapt(
        Color32::from(egui::Rgba::from_rgba_unmultiplied(v[0], v[1], v[2], v[3])),
        crate::colorblind::current(),
    )
}

// The colours a contact set gives go through `World::rlva_contact_appearance`:
// none for a resident whose name RLVa hides
// (LGGContactSets::hasFriendColorThatShouldShow, lggcontactsets.cpp).

pub fn resident_name(world: &World, id: &Uuid, fallback: Color32) -> Color32 {
    world
        .rlva_contact_appearance(id)
        .ui_name
        .map(|v| crate::interface_colors::on_panel(set_color(v)))
        .unwrap_or(fallback)
}

/// A friend's name in a friends list: the name colour of their contact
/// sets (Aurora's own, whatever the option says), else, with `colorize`
/// (FSContactSetsColorizeFriends), the colour of their set (Firestorm's
/// LLAvatarListItem::setNameInternal under setUseContactSetColors,
/// indra/newview/llavatarlistitem.cpp), else `fallback`.
pub fn friend_name(world: &World, id: &Uuid, colorize: bool, fallback: Color32) -> Color32 {
    let set = (colorize && world.rlva_can_name(*id))
        .then(|| world.contact_sets.color_to_show(id, |id| world.social.is_friend(id)))
        .flatten()
        .map(|c| crate::colorblind::adapt(crate::ui::contacts::color32(c), crate::colorblind::current()))
        .map(crate::interface_colors::on_panel);
    resident_name(world, id, set.unwrap_or(fallback))
}

pub fn contact_chat_color(line: &ChatLine, world: &World) -> Option<Color32> {
    matches!(line.kind, ChatKind::Local(_) | ChatKind::Im | ChatKind::Own(_))
        .then(|| world.rlva_line_appearance(line).chat_text.map(set_color))
        .flatten()
        .map(crate::interface_colors::on_panel)
}

pub fn contact_sender_color(line: &ChatLine, world: &World) -> Option<Color32> {
    matches!(line.kind, ChatKind::Local(_) | ChatKind::Im | ChatKind::Own(_))
        .then(|| {
            let a = world.rlva_line_appearance(line);
            a.chat_name.or(a.ui_name).map(set_color)
        })
        .flatten()
        .map(crate::interface_colors::on_panel)
}

/// Linden Lab staff ("First Linden" / "first.linden").
pub fn is_linden(name: &str) -> bool {
    let n = name.trim();
    // (".linden" in any case without a lowercase copy: no other character
    // lowers to one of its letters, so its last 7 bytes are those)
    n.ends_with(" Linden") || n.len() >= 7 && n.get(n.len() - 7..).is_some_and(|tail| tail.eq_ignore_ascii_case(".linden"))
}

/// Linden by the legacy name of the cached avatar name when known (a
/// display name can say anything), else by the name given.
fn is_linden_avatar(world: &World, id: &Uuid, name: &str) -> bool {
    is_linden_avatar_by(world, id, || name)
}

/// `is_linden_avatar` with a name made only when the cache lacks one.
fn is_linden_avatar_by<S: AsRef<str>>(world: &World, id: &Uuid, name: impl FnOnce() -> S) -> bool {
    let names = &world.social.avatar_names;
    match names.get(id) {
        Some(n) => is_linden(&n.user_name_for_display(&names.options)),
        None => is_linden(name().as_ref()),
    }
}

fn is_friend(world: &World, id: &Uuid) -> bool {
    world.social.friends.has(id)
}

/// Who a resident is to us, as far as a colour may tell it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Relation {
    own: bool,
    linden: bool,
    friend: bool,
    blocked: bool,
}

/// The relation the colours of `id` show. `linden`: what its name says;
/// `im`: for a line of a private conversation. A resident whose name RLVa
/// hides is nobody in particular, or a colour would name them:
/// LGGContactSets::colorize (lggcontactsets.cpp) looks at nothing under
/// `rlv_shownames`, and keeps the friend colour in IMs alone.
fn relation(world: &World, id: &Uuid, linden: bool, im: bool) -> Relation {
    relation_of(world, id, world.rlva_speaker(*id), linden, im)
}

/// `relation` for someone `@shownames` left as `speaker`: right now, or
/// when their chat line arrived (the Legacy Viewer colours a line once).
fn relation_of(world: &World, id: &Uuid, speaker: Speaker, linden: bool, im: bool) -> Relation {
    let named = speaker != Speaker::Hidden;
    // A resident around us is Linden by their radar entry, which is not one
    // while `@shownames` is set, an exception's either
    // (`entry->getIsLinden()` in LGGContactSets::colorize;
    // FSRadarEntry::onAvatarNameCache clears `mIsLinden`).
    let linden = linden && speaker == Speaker::Named;
    Relation {
        own: *id == world.agent_id,
        linden: named && linden,
        friend: (named || im) && is_friend(world, id),
        blocked: named && world.is_avatar_blocked(id),
    }
}

/// The keyword colour of a line that holds a keyword while "Change the
/// colour" is on (Preferences › Chat › Keyword alerts). Ours and the debug
/// channel's never hold one (chatContainsKeyword); a conversation's lines
/// are IMs, the rest nearby chat.
pub fn keyword_color(line: &ChatLine) -> Option<Color32> {
    if matches!(
        line.kind,
        ChatKind::Own(_) | ChatKind::Object(ChatType::Debug) | ChatKind::Invite(_) | ChatKind::InventoryOffer(_) | ChatKind::Payment(_)
    ) {
        return None;
    }
    crate::keywords::color(&line.from, &line.text, line.kind != ChatKind::Im).map(text)
}

/// The colour a line takes over its sender's usual one: the keyword
/// colour, else its contact set's. LLViewerChat::getChatColor
/// (indra/newview/llviewerchat.cpp) colours a resident's line by contact set
/// (LGGContactSets::colorize, hasFriendColorThatShouldShow) and applies the
/// keyword colour last, so a keyword shows on a contact set's line too
/// (#3879).
pub fn keyword_or_contact_color(line: &ChatLine, world: &World) -> Option<Color32> {
    keyword_color(line).or_else(|| contact_chat_color(line, world))
}

/// `keyword_or_contact_color` for a line drawn with a history tone or not
/// (the conversation thread, its nearby cards and the bubbles): a history
/// line (`toned`) shows no keyword, and its contact set's colour still wins
/// over the tone; a live line takes the keyword first, then the set's.
pub fn keyword_or_contact_color_toned(line: &ChatLine, world: &World, toned: bool) -> Option<Color32> {
    (!toned)
        .then(|| keyword_color(line))
        .flatten()
        .or_else(|| contact_chat_color(line, world))
}

/// Text color of a chat line (LLViewerChat::getChatColor): the keyword
/// colour for a line that holds a keyword, else its contact set's, else the
/// sender's.
pub fn chat_color(line: &ChatLine, world: &World) -> Color32 {
    if let Some(color) = keyword_or_contact_color(line, world) {
        return color;
    }
    let k = get();
    let v = match line.kind {
        ChatKind::Own(_) => k.chat_mine,
        ChatKind::System | ChatKind::Invite(_) | ChatKind::InventoryOffer(_) | ChatKind::Payment(_) => k.chat_system,
        ChatKind::ObjectIm => k.chat_object_im,
        ChatKind::Object(t) => match t {
            ChatType::Debug => k.chat_errors,
            ChatType::OwnerSay => k.chat_owner,
            ChatType::Other(9) => k.chat_direct,
            _ => k.chat_objects,
        },
        ChatKind::Local(_) | ChatKind::Im => {
            let linden = is_linden_avatar(world, &line.source, &line.from);
            resident_message(
                &k,
                &relation_of(world, &line.source, line.speaker, linden, line.kind == ChatKind::Im),
            )
        }
    };
    text(v)
}

/// A resident's message colour by who they are to us (Preferences ›
/// Messages), in LGGContactSets::colorize's order for ContactSetType::CHAT
/// (lggcontactsets.cpp): a friend first, then an ignored resident, then a
/// Linden, else Others. A Linden on our friends list is a friend there.
fn resident_message(k: &ColorSettings, r: &Relation) -> Rgba {
    if r.friend {
        k.chat_friends
    } else if r.blocked {
        k.chat_muted
    } else if r.linden {
        k.chat_linden
    } else {
        k.chat_others
    }
}

/// The text of our own lines and bubble: Preferences › Messages › My
/// messages (`ColorSettings::chat_mine`, Firestorm's UserChatColor), readable
/// on the window's background.
pub fn own_chat_color() -> Color32 {
    text(get().chat_mine)
}

/// The text of the bubble above the head of the resident `id`, before its
/// contact set's colour: ours in My messages, another's in their message
/// colour by relation, as their lines in the chat (`chat_color`). `name`
/// is what the nearby chat calls them, for a Linden whose name the cache
/// does not hold yet (as `chat_color` takes the line's).
/// LLVOAvatar::idleUpdateNameTagText (indra/newview/llvoavatar.cpp) takes
/// UserChatColor or AgentChatColor, then LGGContactSets::colorize
/// (lggcontactsets.cpp) the friends', the ignored residents' and the
/// Lindens' colours for ContactSetType::CHAT, none of them while RLVa hides
/// the name (`relation`).
pub fn bubble_text_color(world: &World, id: &Uuid, name: &str) -> Color32 {
    if *id == world.agent_id {
        return own_chat_color();
    }
    text(resident_message(
        &get(),
        &relation(world, id, is_linden_avatar(world, id, name), false),
    ))
}

/// How opaque a nearby line is drawn: Preferences › Chat's factor for a
/// line said beyond the say range, whole otherwise. LLViewerChat::getChatColor
/// (indra/newview/llviewerchat.cpp) gives that factor as the line's alpha,
/// which FSChatHistory::appendMessage and the console apply to the whole
/// line, the sender's name included; so does Aurora, in every chat style.
pub fn beyond_range_alpha(line: &ChatLine) -> f32 {
    line_alpha(line, get().chat_beyond_range)
}

fn line_alpha(line: &ChatLine, factor: f32) -> f32 {
    if line.beyond_range { factor.clamp(0.0, 1.0) } else { 1.0 }
}

/// Text of a script error (ScriptErrorColor), the Aurora red by default:
/// the same in every style of the chat (#1263).
pub fn script_error_color() -> Color32 {
    text(get().chat_errors)
}

/// `AURORA_CHAT_NAME_COLORS=0|1`: "Color the names in chat by relation" for
/// this launch only, for captures; the settings file is never changed.
fn chat_names_override() -> Option<bool> {
    static OVERRIDE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *OVERRIDE.get_or_init(|| match std::env::var("AURORA_CHAT_NAME_COLORS").ok()?.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    })
}

/// The colour of a sender's name by who they are to us, while "Color the
/// names in chat by relation" is on (#4152): the name tags' colours, in the
/// plates' order (`nameplate::Role::of`), so that a resident reads the same
/// above their head and in the chat. None for anyone else, who keeps the
/// colour the line gives.
///
/// Neither reference viewer has it: Firestorm gives every resident's name
/// ChatNameColor (FSChatHistory::appendMessage, fschathistory.cpp) and
/// colours the message by relation or contact set; Alchemy can give the
/// others' names a colour each, not by relation
/// (ALAvatarGroups::getChatNameColor). A name RLVa hides gets no colour, in
/// an IM either, as with Firestorm's option
/// (LGGContactSets::hasFriendColorThatShouldShow, lggcontactsets.cpp).
fn relation_name_color(k: &ColorSettings, line: &ChatLine, world: &World) -> Option<Color32> {
    use super::nameplate::Role;
    if !k.relation_chat_names || !matches!(line.kind, ChatKind::Local(_) | ChatKind::Im | ChatKind::Own(_)) {
        return None;
    }
    let linden = is_linden_avatar(world, &line.source, &line.from);
    let r = relation_of(world, &line.source, line.speaker, linden, false);
    match Role::of(r.own || line.kind.is_own(), r.blocked, r.linden, r.friend) {
        Role::Resident => None,
        Role::Own => Some(k.tag_me),
        Role::Friend => Some(k.tag_friend),
        Role::Linden => Some(k.tag_linden),
        Role::Blocked => Some(k.tag_muted),
    }
    .map(text)
}

/// The colour of a sender's name when something gives it one: their contact
/// set, else the tone of a history line (`tone`), else their relation
/// (`relation_name_color`). Firestorm greys the names of the history too
/// (`message_from_log`, FSChatHistory::appendMessage,
/// indra/newview/fschathistory.cpp).
pub fn special_name_color(line: &ChatLine, world: &World, tone: Option<Color32>) -> Option<Color32> {
    let mut k = get();
    if let Some(on) = chat_names_override() {
        k.relation_chat_names = on;
    }
    special_name_color_in(&k, line, world, tone)
}

fn special_name_color_in(k: &ColorSettings, line: &ChatLine, world: &World, tone: Option<Color32>) -> Option<Color32> {
    contact_sender_color(line, world)
        .or(tone)
        .or_else(|| relation_name_color(k, line, world))
}

/// The colour of a sender's name: `special_name_color`, else the senders'
/// colour.
pub fn name_color(line: &ChatLine, world: &World, tone: Option<Color32>) -> Color32 {
    special_name_color(line, world, tone).unwrap_or_else(|| sender_color(line))
}

/// Color of a sender's name in the conversation headers, whoever they are.
pub fn sender_color(line: &ChatLine) -> Color32 {
    let k = get();
    match line.kind {
        ChatKind::Object(_) | ChatKind::ObjectIm => text(k.sender_object),
        _ => text(k.sender_avatar),
    }
}

/// Color of a distance to us: within the chat, within a shout, farther.
/// The radar's ranges and names, and the name tags' distance
/// (FSTagShowDistance, FSTagShowDistanceColors in LLVOAvatar::idleUpdateNameTagText,
/// indra/newview/llvoavatar.cpp). The Legacy Viewer's tags draw the bands
/// green, yellow and red (NameTagChatDistanceColor…); Aurora keeps the
/// radar's theme colors for both, so that a distance reads the same
/// everywhere. Its whisper band has the chat's color there too.
pub fn range_color(p: &crate::theme::Palette, range: Option<f32>) -> Color32 {
    range_color_in(p, range, crate::world::radar::chat_ranges())
}

pub fn range_color_in(p: &crate::theme::Palette, range: Option<f32>, r: crate::world::radar::ChatRanges) -> Color32 {
    match range {
        Some(d) if d <= r.say => p.success,
        Some(d) if d <= r.shout => p.ink,
        _ => p.muted,
    }
}

/// Whether `tag_color` gives a resident a color of its relation (Linden,
/// friend, blocked) rather than the match / mismatch one: the Legacy
/// Viewer's tags colored by distance keep such a color
/// (`special_color_override` in LLVOAvatar::idleUpdateNameTagText).
/// A marked resident keeps their mark's color too, their name hidden by
/// RLVa or not: `LLNetMap::hasAvatarMarkColor` is the one term of
/// `special_color_override` that tests no name.
pub fn relation_tag(world: &World, id: &Uuid, name: &str) -> bool {
    let r = relation(world, id, is_linden(name), false);
    world.avatar_marks.contains(id) || (get().relation_names && (r.linden || r.friend || r.blocked))
}

/// The colour of a resident's mark (`world::avatar_marks`) as the maps draw
/// it, daltonised like the other configured colours. None for a resident
/// whose name RLVa hides (`World::rlva_shown_mark`); the name tag keeps it
/// (`tag_color`).
pub fn mark_color(world: &World, id: &Uuid) -> Option<Color32> {
    world.rlva_shown_mark(id).map(|[r, g, b]| c([r, g, b, 255]))
}

/// `map_color` for the mouselook arrows, which keep the mark of a resident
/// whose name RLVa hides: LLViewerWindow::draw (llviewerwindow.cpp) ends
/// with LLNetMap::getAvatarMarkColor and tests no name, where the mini-map
/// draws the others' colour.
pub fn arrow_color(world: &World, id: &Uuid, name: &str) -> Color32 {
    match world.avatar_marks.get(id) {
        Some([r, g, b]) => c([r, g, b, 255]),
        None => map_color(world, id, name),
    }
}

/// Name tag color of an avatar (own, Linden, friend while the names are
/// colored by relation, else match / mismatch); a mark's color over all of
/// them, for a resident whose name RLVa hides as for any other
/// (LLVOAvatar::getNameTagColor, indra/newview/llvoavatar.cpp, ends with
/// LLNetMap::getAvatarMarkColor and tests no name: the relation and the
/// contact set are dropped before it, the mark is not).
pub fn tag_color(world: &World, id: &Uuid, name: &str, custom_display_name: bool) -> Color32 {
    if let Some([r, g, b]) = world.avatar_marks.get(id) {
        return text([r, g, b, 255]);
    }
    let k = get();
    let r = relation(world, id, is_linden(name), false);
    let by_relation = k.relation_names;
    let v = if by_relation && r.own {
        k.tag_me
    } else if by_relation && r.linden {
        k.tag_linden
    } else if by_relation && r.friend {
        k.tag_friend
    } else if by_relation && r.blocked {
        k.tag_muted
    } else if custom_display_name {
        k.tag_mismatch
    } else {
        k.tag_match
    };
    // on plates drawn in the windows' colours
    text(v)
}

/// Minimap marker color of an avatar: its mark first, then its contact
/// set's, then its relation's (LLNetMap::getAvatarColor: the mark is applied
/// last, over the contact sets). The others' colour for a resident whose
/// name RLVa hides, whoever it is and whatever mark it has (LLNetMap::draw,
/// llnetmap.cpp: `canShowName(…) ? color : map_avatar_color`).
pub fn map_color(world: &World, id: &Uuid, name: &str) -> Color32 {
    map_color_by(world, id, || name)
}

/// `map_color` with a name made only when the cache lacks one: the
/// mini-maps' dots, of which there are many each frame.
pub fn map_color_by<S: AsRef<str>>(world: &World, id: &Uuid, name: impl FnOnce() -> S) -> Color32 {
    if let Some(color) = mark_color(world, id) {
        return color;
    }
    if let Some(color) = world.rlva_contact_appearance(id).minimap {
        return set_color(color);
    }
    let k = get();
    let r = relation(world, id, is_linden_avatar_by(world, id, name), false);
    let v = if r.own {
        k.map_me
    } else if r.linden {
        k.map_linden
    } else if r.friend {
        k.map_friend
    } else if r.blocked {
        k.map_muted
    } else {
        k.map_other
    };
    c(v)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::world::Origin;

    fn line(kind: ChatKind, beyond_range: bool) -> ChatLine {
        ChatLine {
            time: std::time::SystemTime::UNIX_EPOCH,
            from: "Jane".into(),
            text: "hello".into(),
            kind,
            source: Uuid::from_u128(7),
            origin: Origin::Live,
            blocked: false,
            beyond_range,
            speaker: Default::default(),
            private_history: false,
        }
    }

    #[test]
    fn only_a_line_from_beyond_the_say_range_takes_the_factor() {
        // the Legacy default, for a resident's and an object's line
        assert_eq!(line_alpha(&line(ChatKind::Local(ChatType::Shout), true), 0.8), 0.8);
        assert_eq!(line_alpha(&line(ChatKind::Object(ChatType::Shout), true), 0.8), 0.8);
        // within range, or an IM (no position): whole
        assert_eq!(line_alpha(&line(ChatKind::Local(ChatType::Normal), false), 0.8), 1.0);
        assert_eq!(line_alpha(&line(ChatKind::Im, false), 0.3), 1.0);
        // the slider's ends, and a value out of them from a hand-edited file
        assert_eq!(line_alpha(&line(ChatKind::Local(ChatType::Normal), true), 1.0), 1.0);
        assert_eq!(line_alpha(&line(ChatKind::Local(ChatType::Normal), true), 0.0), 0.0);
        assert_eq!(line_alpha(&line(ChatKind::Local(ChatType::Normal), true), 1.7), 1.0);
        assert_eq!(line_alpha(&line(ChatKind::Local(ChatType::Normal), true), -0.5), 0.0);
    }

    #[test]
    fn the_factor_defaults_to_the_legacy_viewers() {
        assert_eq!(ColorSettings::default().chat_beyond_range, 0.8);
    }

    use crate::world::contact_sets::Visuals;

    const ME: Uuid = Uuid::from_u128(1);
    pub(crate) const FRIEND: Uuid = Uuid::from_u128(7);

    fn rlva(world: &mut World, command: &str) {
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Colour fixture".into(),
            source_id: Uuid::from_u128(4),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: command.into(),
        }));
    }

    /// A friend in a contact set that colours everything.
    pub(crate) fn world() -> World {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = ME;
        world.social.friends.push(crate::world::social::Friend {
            id: FRIEND,
            online: true,
            rights_given: 0,
            rights_has: 0,
        });
        let sets = &mut world.contact_sets;
        sets.add_set("Team");
        sets.add_to_set(&[FRIEND], "Team", |_| false);
        sets.set_color("Team", [0.6, 0.2, 0.8, 1.0]);
        sets.set_visuals(
            "Team",
            Visuals {
                ui_name: true,
                chat_name: true,
                chat_text: true,
                minimap: true,
                ..Default::default()
            },
        );
        world.rlva_configure(true);
        world
    }

    pub(crate) fn rlva_line(kind: ChatKind) -> ChatLine {
        ChatLine {
            time: std::time::SystemTime::now(),
            from: "Teagan Linden".into(),
            text: "Hello".into(),
            kind,
            source: FRIEND,
            origin: crate::world::Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        }
    }

    #[test]
    fn rlva_hidden_names_show_no_relation_but_a_friend_in_an_im() {
        let mut world = world();
        let friend = Relation {
            own: false,
            linden: true,
            friend: true,
            blocked: false,
        };
        assert_eq!(relation(&world, &FRIEND, true, false), friend);
        rlva(&mut world, "@shownames=n");
        let nobody = Relation {
            own: false,
            linden: false,
            friend: false,
            blocked: false,
        };
        assert_eq!(relation(&world, &FRIEND, true, false), nobody);
        assert_eq!(
            relation(&world, &FRIEND, true, true),
            Relation { friend: true, ..nobody },
            "the Legacy Viewer keeps the friend colour of IMs"
        );
        assert!(relation(&world, &ME, false, false).own, "our own name is never hidden");
        rlva(&mut world, &format!("@shownames:{FRIEND}=add"));
        assert_eq!(relation(&world, &FRIEND, true, false), friend, "an exception is named again");
    }

    /// The option of #4152: off, nobody's name takes a relation colour; on,
    /// the name tags' colours, for the residents' lines only.
    #[test]
    fn chat_names_take_the_name_tags_relation_colours() {
        let on = ColorSettings {
            relation_chat_names: true,
            ..Default::default()
        };
        assert!(!ColorSettings::default().relation_chat_names, "off by default");
        let mut world = world();
        let from = |kind, id: Uuid, name: &str| {
            let mut line = rlva_line(kind);
            line.source = id;
            line.from = name.into();
            line
        };
        let stranger = Uuid::from_u128(99);
        let local = ChatKind::Local(ChatType::Normal);
        let color = |world: &World, line: &ChatLine| relation_name_color(&on, line, world);
        let mine = from(ChatKind::Own(ChatType::Normal), ME, "Me");
        assert_eq!(color(&world, &mine), Some(text(on.tag_me)));
        for kind in [local, ChatKind::Im] {
            assert_eq!(color(&world, &from(kind, FRIEND, "Nova Example")), Some(text(on.tag_friend)));
            assert_eq!(color(&world, &from(kind, stranger, "Teagan Linden")), Some(text(on.tag_linden)));
            assert_eq!(color(&world, &from(kind, stranger, "Somebody Else")), None, "the senders' colour");
            assert_eq!(
                relation_name_color(&ColorSettings::default(), &from(kind, FRIEND, "Nova Example"), &world),
                None,
                "off"
            );
        }
        // an object's line keeps the objects' colour, a friend's object too
        for kind in [ChatKind::Object(ChatType::Normal), ChatKind::ObjectIm, ChatKind::System] {
            assert_eq!(relation_name_color(&on, &from(kind, FRIEND, "Nova Example"), &world), None);
        }
        // a blocked resident's, and a blocked friend's as on their plate
        for (id, name) in [(stranger, "Somebody Else"), (FRIEND, "Nova Example")] {
            let mute = crate::world::mutes::Mute {
                id,
                name: name.into(),
                kind: crate::world::mutes::MuteType::Agent,
                flags: 0,
            };
            world.mutes.add(mute, 0).expect("a resident can be blocked");
            assert_eq!(color(&world, &from(local, id, name)), Some(text(on.tag_muted)));
        }
        // a name RLVa hid when the line came stays plain, in an IM too
        rlva(&mut world, "@shownames=n");
        for kind in [local, ChatKind::Im] {
            let mut line = from(kind, FRIEND, "Teagan Linden");
            line.speaker = Speaker::Hidden;
            assert_eq!(relation_name_color(&on, &line, &world), None);
        }
    }

    /// A contact set's colour comes before the history's tone and the
    /// relation, and the tone before the relation.
    #[test]
    fn a_contact_set_and_the_history_come_before_the_relation() {
        let on = ColorSettings {
            relation_chat_names: true,
            ..Default::default()
        };
        let mut world = world();
        let set = crate::interface_colors::on_panel(set_color([0.6, 0.2, 0.8, 1.0]));
        let tone = Some(Color32::from_gray(90));
        // FRIEND is in the set, the other friend in none
        let other = Uuid::from_u128(99);
        world.social.friends.push(crate::world::social::Friend {
            id: other,
            online: true,
            rights_given: 0,
            rights_has: 0,
        });
        let mut line = rlva_line(ChatKind::Im);
        line.from = "Nova Example".into();
        assert_eq!(special_name_color_in(&on, &line, &world, tone), Some(set));
        assert_eq!(special_name_color_in(&on, &line, &world, None), Some(set));
        line.source = other;
        assert_eq!(special_name_color_in(&on, &line, &world, tone), tone);
        assert_eq!(special_name_color_in(&on, &line, &world, None), Some(text(on.tag_friend)));
        assert_eq!(
            special_name_color_in(&ColorSettings::default(), &line, &world, None),
            None,
            "off: the senders' colour"
        );
    }

    #[test]
    fn rlva_hidden_names_lose_their_contact_set_and_map_colours() {
        let mut world = world();
        let local = rlva_line(ChatKind::Local(ChatType::Normal));
        let set = set_color([0.6, 0.2, 0.8, 1.0]);
        let stranger = Uuid::from_u128(99);
        assert_eq!(map_color(&world, &FRIEND, "Teagan Linden"), set);
        assert!(contact_chat_color(&local, &world).is_some() && contact_sender_color(&local, &world).is_some());
        assert_ne!(resident_name(&world, &FRIEND, Color32::PLACEHOLDER), Color32::PLACEHOLDER);
        rlva(&mut world, "@shownames=n");
        // the dot of anyone else, whatever the name and the friendship say
        assert_eq!(
            map_color(&world, &FRIEND, "Teagan Linden"),
            map_color(&world, &stranger, "Somebody Else")
        );
        // a line that arrives now is plain; the one that came before keeps
        // its colours (the Legacy Viewer decides it with the line:
        // `mRlvNamesFiltered`)
        let arrives = |world: &World, kind| {
            let mut line = rlva_line(kind);
            use crate::world::names::NameScope;
            let scope = if kind == ChatKind::Im {
                NameScope::Roster
            } else {
                NameScope::World
            };
            world.rlva_freeze_line(scope, &mut line);
            line
        };
        let hidden: Vec<ChatLine> = [ChatKind::Local(ChatType::Normal), ChatKind::Im]
            .into_iter()
            .map(|kind| arrives(&world, kind))
            .collect();
        for line in &hidden {
            assert_eq!(line.speaker, Speaker::Hidden);
            assert_eq!(contact_chat_color(line, &world), None);
            assert_eq!(contact_sender_color(line, &world), None);
        }
        assert!(contact_chat_color(&local, &world).is_some());
        assert_eq!(resident_name(&world, &FRIEND, Color32::PLACEHOLDER), Color32::PLACEHOLDER);
        rlva(&mut world, &format!("@shownames:{FRIEND}=add"));
        assert_eq!(map_color(&world, &FRIEND, "Teagan Linden"), set);
        assert!(contact_chat_color(&arrives(&world, ChatKind::Local(ChatType::Normal)), &world).is_some());
        // the lines that came hidden stay plain
        for line in &hidden {
            assert_eq!(contact_chat_color(line, &world), None);
        }
    }

    /// The friends list of People (#4458): the set's own colour is an option
    /// (FSContactSetsColorizeFriends), its name colour always shows, and a
    /// name RLVa hides takes neither.
    #[test]
    fn a_friends_list_name_takes_the_colour_of_its_contact_set() {
        let mut world = world();
        let plain = Color32::PLACEHOLDER;
        let name = set_color([0.6, 0.2, 0.8, 1.0]);
        for colorize in [false, true] {
            assert_eq!(friend_name(&world, &FRIEND, colorize, plain), name, "the name colour of the set");
        }
        world
            .contact_sets
            .set_visuals("Team", crate::world::contact_sets::Visuals::default());
        assert_eq!(friend_name(&world, &FRIEND, false, plain), plain, "the option is off");
        let set = crate::ui::contacts::color32([0.6, 0.2, 0.8, 1.0]);
        assert_eq!(friend_name(&world, &FRIEND, true, plain), set, "the option is on");
        assert_eq!(friend_name(&world, &Uuid::from_u128(99), true, plain), plain, "in no set");
        rlva(&mut world, "@shownames=n");
        assert_eq!(friend_name(&world, &FRIEND, true, plain), plain, "a hidden name");
    }

    /// LLViewerChat::getChatColor applies the keyword colour after the
    /// contact set's (#3879): a keyword line of a contact set's member takes
    /// the keyword colour, in nearby chat and in an IM; the member's other
    /// lines keep the set's colour.
    #[test]
    fn a_keyword_colour_wins_over_a_contact_set_colour() {
        let world = world();
        let keyword = keyword_fixture();
        let set = contact_chat_color(&rlva_line(ChatKind::Local(ChatType::Normal)), &world).expect("the set colours chat");
        for kind in [ChatKind::Local(ChatType::Normal), ChatKind::Local(ChatType::Shout), ChatKind::Im] {
            let mut line = rlva_line(kind);
            assert_eq!(chat_color(&line, &world), set, "{kind:?}: no keyword, the set's colour");
            line.text = "meet at the Zephyr3879 stage".into();
            assert_eq!(keyword_or_contact_color(&line, &world), Some(text(keyword)), "{kind:?}");
            assert_eq!(chat_color(&line, &world), text(keyword), "{kind:?}: the keyword colour wins");
        }
        // our own line never holds a keyword (chatContainsKeyword) and keeps the set's colour
        let mut own = rlva_line(ChatKind::Own(ChatType::Normal));
        own.text = "zephyr3879".into();
        assert_eq!(keyword_or_contact_color(&own, &world), contact_chat_color(&own, &world));
    }

    /// The keyword matcher of the colour tests, and its colour. The matcher
    /// is global: every test that needs it sets these same settings, with a
    /// word no other test says, so tests running at once agree.
    pub(crate) fn keyword_fixture() -> [u8; 4] {
        let keyword = [255, 128, 0, 255];
        crate::keywords::set(&crate::keywords::KeywordSettings {
            on: true,
            in_chat: true,
            in_im: true,
            words: "zephyr3879".into(),
            change_color: true,
            color: keyword,
            ..Default::default()
        });
        keyword
    }

    /// The thread and the bubbles (`keyword_or_contact_color_toned`): a live
    /// keyword line of a set's member takes the keyword colour, the same
    /// line without the keyword the set's, and a history line the set's,
    /// never the keyword's.
    #[test]
    fn a_toned_line_keeps_its_set_colour_and_a_live_one_takes_the_keyword() {
        let world = world();
        let keyword = text(keyword_fixture());
        let mut line = rlva_line(ChatKind::Local(ChatType::Normal));
        let set = contact_chat_color(&line, &world).expect("the set colours chat");
        assert_eq!(keyword_or_contact_color_toned(&line, &world, false), Some(set));
        line.text = "meet at the Zephyr3879 stage".into();
        assert_eq!(keyword_or_contact_color_toned(&line, &world, false), Some(keyword));
        assert_eq!(keyword_or_contact_color_toned(&line, &world, true), Some(set));
    }

    /// LLVOAvatar::getNameTagColor ends with the mark whatever RLVa hides,
    /// and LLNetMap::draw gives a hidden resident the others' dot.
    #[test]
    fn rlva_hidden_names_keep_their_mark_on_the_name_tag_and_lose_it_on_the_map() {
        let mut world = world();
        let stranger = Uuid::from_u128(99);
        let unmarked = tag_color(&world, &stranger, "Somebody Else", false);
        world.avatar_marks.set(&[FRIEND], [186, 0, 31]);
        let mark = text([186, 0, 31, 255]);
        assert_eq!(tag_color(&world, &FRIEND, "Teagan Linden", false), mark);
        assert_eq!(mark_color(&world, &FRIEND), Some(c([186, 0, 31, 255])));
        rlva(&mut world, "@shownames=n");
        // the tag: the mark still, and no distance colour over it
        assert_eq!(tag_color(&world, &FRIEND, "Teagan Linden", false), mark);
        assert!(relation_tag(&world, &FRIEND, "Teagan Linden"));
        // the map: the dot of anyone else
        assert_eq!(mark_color(&world, &FRIEND), None);
        assert_eq!(
            map_color(&world, &FRIEND, "Teagan Linden"),
            map_color(&world, &stranger, "Somebody Else")
        );
        // no mark: a hidden friend's tag tells nothing, as before
        world.avatar_marks.clear(&[FRIEND]);
        assert_eq!(tag_color(&world, &FRIEND, "Teagan Linden", false), unmarked);
        assert!(!relation_tag(&world, &FRIEND, "Teagan Linden"));
    }

    /// The bubbles above heads take each resident's message colour by
    /// relation, as Firestorm's (LGGContactSets::colorize for
    /// ContactSetType::CHAT): they showed ours in the accent and everyone
    /// else's in the interface's text, whatever Preferences › Messages said.
    #[test]
    fn bubbles_take_the_message_colour_of_each_relation() {
        let mut world = world();
        let stranger = Uuid::from_u128(99);
        let ignored = Uuid::from_u128(98);
        world
            .mutes
            .add(
                crate::world::mutes::Mute {
                    id: ignored,
                    name: "Pest Example".into(),
                    kind: crate::world::mutes::MuteType::Agent,
                    flags: 0,
                },
                0,
            )
            .expect("a resident can be ignored");
        let k = get();
        assert_eq!(bubble_text_color(&world, &ME, "Me"), text(k.chat_mine));
        assert_eq!(bubble_text_color(&world, &FRIEND, "Nova Example"), text(k.chat_friends));
        assert_eq!(bubble_text_color(&world, &ignored, "Pest Example"), text(k.chat_muted));
        assert_eq!(bubble_text_color(&world, &stranger, "Jane Doe"), text(k.chat_others));
        // a Linden by the name the chat has, before the name cache answers;
        // a Linden friend is a friend first, as in Firestorm
        assert_eq!(bubble_text_color(&world, &stranger, "Teagan Linden"), text(k.chat_linden));
        assert_eq!(bubble_text_color(&world, &FRIEND, "Teagan Linden"), text(k.chat_friends));
        // a name RLVa hides is nobody in particular, ours excepted
        rlva(&mut world, "@shownames=n");
        assert_eq!(bubble_text_color(&world, &FRIEND, "Teagan Linden"), text(k.chat_others));
        assert_eq!(bubble_text_color(&world, &ME, "Me"), text(k.chat_mine));
    }

    /// The Linden test without a lowercase copy says what the copy said.
    #[test]
    fn a_linden_is_told_as_with_a_lowercase_copy() {
        let before = |name: &str| {
            let n = name.trim();
            n.ends_with(" Linden") || n.to_lowercase().ends_with(".linden")
        };
        for name in [
            "Teagan Linden",
            "teagan.linden",
            "Teagan.LINDEN ",
            "x.LinDen",
            ".linden",
            "linden",
            "Linden",
            " Linden",
            "Teagan linden",
            "Teagan Lindens",
            "\u{e9}.linden",
            "\u{e9}linden",
            "\u{130}.linden",
            ".lindEN\u{130}",
            "\u{212a}.linden",
            "\u{e9}\u{e9}\u{e9}\u{e9}",
            "",
            "   ",
        ] {
            assert_eq!(is_linden(name), before(name), "{name:?}");
        }
    }
}
