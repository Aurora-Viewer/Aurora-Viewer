// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lggcontactsets.cpp, newview/lggcontactsets.h
//     Copyright (C) 2011 Greg Hendrickson (LordGregGreg Back)
//     originally LGPL 2.1 or later
//   newview/llhudnametag.cpp, newview/llhudnametag.h, newview/llhudobject.cpp,
//   newview/llhudobject.h, newview/llhudtext.cpp, newview/llhudtext.h,
//   newview/lltoolpie.cpp, newview/lltoolpie.h, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2002-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by minerjr (FS:minerjr, floating text background) and
//     Ansariel Hiller (FS:Ansariel, name tag typing and distance, name tag
//     complexity and floating text fading)
//   newview/rlvactions.cpp, newview/rlvactions.h, newview/rlvcommon.cpp,
//   newview/rlvcommon.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! World-space overlays: avatar name tags and prim hover text.

use crate::scene::Scene;
use crate::theme::Palette;
use crate::world::World;
use egui::{Align2, Color32, FontId, Pos2};
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use std::time::Instant;

/// Format complexity with the selected thousands separator.
pub fn group_digits(n: u32) -> String {
    aurora_i18n::integer(i64::from(n))
}

/// Complexity lines of the name tags.
pub struct TagComplexity<'a> {
    pub values: &'a HashMap<uuid::Uuid, u32>,
    pub areas: &'a HashMap<uuid::Uuid, f32>,
    /// Avatars shown as silhouettes (object indices).
    pub too_complex: &'a std::collections::HashSet<usize>,
    pub max: u32,
    pub max_area: f32,
    /// Only on avatars over the limit (FSTagShowTooComplexOnlyARW).
    pub only_too_complex: bool,
    /// On our own tag too (FSTagShowOwnARW).
    pub own: bool,
}

/// How far an avatar's name tag stands in front of its anchor, toward the
/// camera, when the scene is asked what it hides of it: the avatar's own
/// head, hair or hat never cut its name. LLHUDNameTag::updateVisibility
/// pulls the tag by the radius of the whole avatar, which lets the name of
/// someone standing a metre behind a wall show through it; half a metre
/// clears a head and keeps more names behind their walls.
pub const TAG_PULL: f32 = 0.5;

/// Where the name tag anchored at `head` stands for the scene's depth:
/// `TAG_PULL` toward `eye`, and never more than half way.
pub fn tag_point(head: Vec3, eye: Vec3) -> Vec3 {
    let to = eye - head;
    let d = to.length();
    if d < 1e-3 { head } else { head + to / d * TAG_PULL.min(d * 0.5) }
}

pub struct Projector {
    pub view_proj: Mat4,
    pub width: f32,
    pub height: f32,
    pub ppp: f32,
}

impl Projector {
    /// Construct inside the UI pass: egui applies pending zoom at its start.
    /// Sampling ppp before run_ui projects with the previous frame's zoom,
    /// then painting with the new zoom shifts every world-space label.
    pub fn for_ui(ctx: &egui::Context, view_proj: Mat4, size: [f32; 2]) -> Self {
        Self {
            view_proj,
            width: size[0],
            height: size[1],
            ppp: ctx.pixels_per_point(),
        }
    }

    /// World -> egui points (None if behind the camera / off-screen).
    pub fn project(&self, p: Vec3) -> Option<(Pos2, f32)> {
        let c = self.view_proj * p.extend(1.0);
        if c.w <= 0.05 {
            return None;
        }
        let ndc = c.truncate() / c.w;
        self.screen_point(ndc.x, ndc.y).map(|point| (point, c.w))
    }

    /// Centre on the avatar's projected root; use its stable height only
    /// for the vertical placement. Projecting the elevated anchor's x as
    /// well makes perspective shift the tag sideways with a pitched camera.
    /// Deliberate difference from LLVOAvatar::idleCalcNameTagPosition
    /// (indra/newview/llvoavatar.cpp): head motion never sets the centre.
    pub fn project_name_tag(&self, root: Vec3, anchor: Vec3) -> Option<Pos2> {
        let root = self.view_proj * root.extend(1.0);
        let anchor = self.view_proj * anchor.extend(1.0);
        if root.w <= 0.05 || anchor.w <= 0.05 {
            return None;
        }
        self.screen_point(root.x / root.w, anchor.y / anchor.w)
    }

    fn screen_point(&self, x: f32, y: f32) -> Option<Pos2> {
        if x.abs() > 1.2 || y.abs() > 1.2 {
            return None;
        }
        Some(Pos2::new(
            (x * 0.5 + 0.5) * self.width / self.ppp,
            (0.5 - y * 0.5) * self.height / self.ppp,
        ))
    }
}

/// An avatar name tag on screen (egui points): it takes the clicks like its
/// avatar (LLPipeline::lineSegmentIntersectInWorld picks the tags).
#[derive(Clone, Copy)]
pub struct NameTag {
    pub id: uuid::Uuid,
    pub rect: egui::Rect,
    /// The plane used by labels.wgsl: constant camera depth across the tag,
    /// rather than a sphere centred on its avatar's current position.
    pub at: Vec3,
    pub normal: Vec3,
    /// Where the resident's contact-set marker lands on the plate.
    pub marker_slot: Option<egui::Rect>,
}

impl NameTag {
    pub fn new(id: uuid::Uuid, rect: egui::Rect, at: Vec3, proj: &Projector) -> Self {
        Self {
            id,
            rect,
            at,
            normal: proj.view_proj.row(3).truncate().normalize_or_zero(),
            marker_slot: None,
        }
    }

    pub fn point(&self, (origin, direction): (Vec3, Vec3)) -> Option<Vec3> {
        let denominator = self.normal.dot(direction);
        if denominator.abs() < 1e-6 {
            return None;
        }
        let t = self.normal.dot(self.at - origin) / denominator;
        (t.is_finite() && t >= 0.0).then_some(origin + direction * t)
    }
}

/// Port of LLVOAvatar::idleUpdateNameTag/updateCharacter
/// (indra/newview/llvoavatar.cpp, originally LGPL 2.1): ten seconds by
/// default, fading over the final second, and a fresh interval after the
/// avatar leaves the view. Both tag styles share the clock and hit rules,
/// and where the tags that overlap slid to (`nameplate::declutter`).
/// Two Aurora additions, both off: our own tag kept (`name_tag_keep_own`),
/// and a tag shown again under the pointer (`name_tag_hover_reveal`).
#[derive(Default)]
pub struct NameTagVisibility {
    visible: HashMap<uuid::Uuid, (f64, bool)>,
    /// The avatar under the pointer (its body or what it wears), as the
    /// hover tips find it (`hover_tips::subject_at`), while
    /// `name_tag_hover_reveal` asks for it: the app sets it each frame.
    pub hovered: Option<uuid::Uuid>,
    config: Option<(uuid::Uuid, bool, bool, bool, bool, u32)>,
    declutter: super::nameplate::declutter::Declutter,
}

impl NameTagVisibility {
    pub fn clear(&mut self) {
        self.visible.clear();
        self.declutter.clear();
    }

    fn begin(&mut self, settings: &crate::settings::Settings, agent: uuid::Uuid) {
        let config = (
            agent,
            settings.show_own_name_tag,
            settings.show_friend_name_tags,
            settings.show_other_name_tags,
            settings.temporary_name_tags,
            settings.name_tag_show_seconds.to_bits(),
        );
        if self.config != Some(config) {
            self.clear();
            self.config = Some(config);
        }
        for (_, seen) in self.visible.values_mut() {
            *seen = false;
        }
    }

    fn alpha(&mut self, id: uuid::Uuid, now: f64, settings: &crate::settings::Settings) -> f32 {
        let own = self.config.is_some_and(|c| c.0 == id);
        if !settings.temporary_name_tags || (own && settings.name_tag_keep_own) {
            return 1.0;
        }
        let (since, seen) = self.visible.entry(id).or_insert((now, true));
        *seen = true;
        let show = f64::from(settings.name_tag_show_seconds);
        // hovered: at least its last second left, so that it fades over that
        // second once the pointer leaves (a fresh tag keeps its own time)
        if settings.name_tag_hover_reveal && self.hovered == Some(id) {
            *since = since.max(now - show + 1.0);
        }
        let remaining = show - (now - *since).max(0.0);
        remaining.clamp(0.0, 1.0) as f32
    }

    fn finish(&mut self) {
        self.visible.retain(|_, (_, seen)| *seen);
    }
}

/// LLVOAvatar::idleUpdateNameTag (indra/newview/llvoavatar.cpp) draws our own
/// tag on `RenderNameShowSelf && AvatarNameTagMode`: Avatar Name Tags on Off
/// hides every tag, ours included (#3855). Aurora's mode is Off when neither
/// the friends' nor the other residents' tags show
/// (`quick_prefs::NameTags::of`); the own tag's switch keeps its value and
/// applies again once one of them is back on.
fn name_tag_enabled(settings: &crate::settings::Settings, own: bool, friend: bool) -> bool {
    if own {
        settings.show_own_name_tag && (settings.show_friend_name_tags || settings.show_other_name_tags)
    } else if friend {
        settings.show_friend_name_tags
    } else {
        settings.show_other_name_tags
    }
}

/// Painter of what belongs to the world (name tags, floating texts, the
/// tracking beacon). Nothing of it may pass in front of an element of the
/// interface: it is painted on the layer egui draws first, before the bars
/// are laid out on that layer, and `aurora_render::end_world_labels` ends
/// it, so that the renderer draws it before the HUD attachments too.
pub fn world_painter(ctx: &egui::Context) -> egui::Painter {
    ctx.layer_painter(egui::LayerId::background())
}

/// The floating text `object` shows for `raw` (llSetText), as
/// LLHUDText::setString (indra/newview/llhudtext.cpp) sets it: nothing when
/// RlvActions::canShowHoverText refuses it (@showhovertext*), else the
/// places (RlvUtil::filterLocation) and the names (RlvUtil::filterNames,
/// which ends with filterMentions) hidden when it came, kept until it
/// changes or a restriction LLHUDText::refreshAllObjectText follows comes
/// or goes (`HoverTexts`).
pub fn hover_text(world: &World, object: uuid::Uuid, hud: bool, raw: &str) -> String {
    if !world.rlva.enabled() {
        return raw.to_owned();
    }
    if !world.rlva.hover_visible(object, hud) {
        return String::new();
    }
    world.rlva.hover_texts.get(&world.rlva, object, raw, |raw| {
        let names = world.rlva_hover_privacy.apply(raw);
        world.rlva_freeze_mentions(&names).into_owned()
    })
}

/// The first line of the floating text object `id` shows (`hover_text`),
/// for a panel that names an object by it; None when it shows none.
pub fn hover_text_title(world: &World, id: uuid::Uuid) -> Option<String> {
    let index = world.objects.index_of_uuid(&id)?;
    let o = world.objects.get(index)?;
    let text = hover_text(world, o.full_id, world.hud_root(index).is_some(), &o.text);
    Some(text.lines().next().unwrap_or("").to_owned()).filter(|line| !line.is_empty())
}

/// llSetText on our HUD attachments, without world-distance fading. Painted
/// after the world's labels and before the bars: over the HUD attachments,
/// under the interface.
pub fn draw_attachments(ctx: &egui::Context, world: &World, scene: &Scene) {
    let Some(view) = scene.lists.hud_view else { return };
    let own = world.objects.index_of_uuid(&world.agent_id);
    let ppp = ctx.pixels_per_point();
    let painter = ctx.layer_painter(egui::LayerId::background());
    let now = Instant::now();
    let mut labels = Vec::new();
    for (idx, o) in world.objects.texted() {
        if !world.rlva.hover_visible(o.full_id, true) {
            continue;
        }
        if o.text_color[3] == 0 || !scene.gpu.get(idx).is_some_and(|g| g.hud && g.owner_avatar == own) || world.hud_put_away(idx) {
            continue;
        }
        let Some((pos, _, _)) = Scene::object_transform(world, idx, now, 0) else {
            continue;
        };
        labels.push((idx, o, pos));
    }
    // LLHUDText::updateAll sorts HUD text by its +X distance, far first.
    labels.sort_by(|a, b| b.2.x.total_cmp(&a.2.x));
    for (idx, o, pos) in labels {
        let scale = world.hud_scale(idx);
        // HUD text is never frustum-culled: an off-screen anchor can still
        // have visible letters. Use the attachment geometry's projection.
        let [x, y] = view.pixel(pos + Vec3::Z * o.scale.z * scale * 0.6);
        let point = Pos2::new(x / ppp, y / ppp);
        if !point.is_finite() {
            continue;
        }
        let c = o.text_color;
        let color = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
        let text = hover_text(world, o.full_id, true, &o.text);
        super::floating_text::paint(&painter, text, point, 12.0 * scale, color, view.zoom, None);
    }
}

/// The name plate style of the avatar tags (`ui::nameplate`): what the
/// plates remember and what they read besides the world.
pub struct PlateFrame<'a> {
    pub plates: &'a mut super::nameplate::Plates,
    /// Profile pictures already loaded, by avatar.
    pub pictures: &'a HashMap<uuid::Uuid, egui::TextureHandle>,
    /// Avatars shown as silhouettes (object indices).
    pub too_complex: &'a std::collections::HashSet<usize>,
    /// Demo: an avatar whose plate is shown as too complex.
    pub demo_too_complex: Option<uuid::Uuid>,
    /// We type in the nearby chat (`ChatUi::local_typing`).
    pub own_typing: bool,
}

/// An object's floating text, as it will be painted.
struct ObjectText {
    /// Its object, which frame generation follows from frame to frame
    /// (`aurora_render::world_label_of`).
    id: uuid::Uuid,
    distance: f32,
    /// Where it stands in the world, for the scene to hide it.
    at: Vec3,
    screen: Pos2,
    text: String,
    color: Color32,
    background: Option<Color32>,
    highlighted: bool,
}

/// Whether the floating text of `idx` is the hovered linkset's (`root`):
/// the root's, or every prim's when the root has none
/// (LLViewerObject::setTextIsHighlighted).
fn text_highlighted(world: &World, idx: usize, root: usize) -> bool {
    idx == root || (world.objects.get(root).is_some_and(|r| r.text.is_empty()) && world.objects.linkset_root(idx) == root)
}

/// Worn: an attachment's text never has a background (LLHUDText::renderText:
/// `getAttachmentState() == 0`).
fn worn(world: &World, idx: usize) -> bool {
    let objects = &world.objects;
    let root = objects.linkset_root(idx);
    objects
        .get(root)
        .and_then(|o| objects.parent_of(o))
        .and_then(|p| objects.get(p))
        .is_some_and(|p| p.is_avatar())
}

/// The background behind a floating text (FSHudTextShowBackground,
/// LLHUDText::renderText): black, or white behind a dark text (luma 0.4 or
/// less), at FSHudTextBackgroundOpacity times the text's fade. The
/// highlighted text's is opaque, or at that opacity when only the hovered
/// object has one.
pub fn floating_text_background(settings: &crate::settings::Settings, highlighted: bool, fade: f32, text: [u8; 4]) -> Option<Color32> {
    use crate::settings::FloatingTextBackground as Bg;
    let mode = settings.floating_text_background;
    let opacity = settings.floating_text_background_opacity;
    let alpha = match (mode, highlighted) {
        (Bg::Off, _) | (Bg::Hovered, false) => return None,
        (Bg::Hovered, true) => opacity,
        (Bg::All, true) => 1.0,
        (Bg::All, false) => opacity * fade,
    };
    let [r, g, b, _] = text.map(|v| v as f32 / 255.0);
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    // the Legacy Viewer's contrast rule: white behind a dark script text,
    // black behind a light one
    if 0.299 * r + 0.587 * g + 0.114 * b <= 0.4 {
        Some(Color32::from_white_alpha(a))
    } else {
        Some(Color32::from_black_alpha(a))
    }
}

/// A name tag's block: the tag and the chat bubble under it.
fn with_bubble(tag: egui::Rect, bubble: Option<&super::chat_bubbles::Bubble>) -> egui::Rect {
    bubble.map_or(tag, |b| {
        tag.union(egui::Rect::from_min_size(
            Pos2::new(tag.center().x - b.size.x * 0.5, tag.bottom() + super::chat_bubbles::GAP),
            b.size,
        ))
    })
}

/// Sorts the name tags far first, so that near ones draw on top. While the
/// overlapping ones slide apart, two about as far away keep their order: the
/// nearest stays on its avatar.
fn far_first<T>(
    settings: &crate::settings::Settings,
    state: &mut super::nameplate::declutter::Declutter,
    tags: &mut Vec<T>,
    of: impl Fn(&T) -> (uuid::Uuid, f32),
) {
    if settings.name_tag_declutter {
        state.far_first(tags, of);
    } else {
        tags.sort_by(|a, b| of(b).1.total_cmp(&of(a).1));
    }
}

/// Where the name tags that overlap slid to (`nameplate::declutter`), in
/// the order of `items`; none moves with the setting off.
fn declutter_offsets(
    settings: &crate::settings::Settings,
    state: &mut super::nameplate::declutter::Declutter,
    proj: &Projector,
    eye: Vec3,
    now: f64,
    items: &[super::nameplate::declutter::Item],
) -> Vec<egui::Vec2> {
    if !settings.name_tag_declutter {
        state.clear();
        return vec![egui::Vec2::ZERO; items.len()];
    }
    // shortcut: the whole window is the view, the bars over it included
    // (Firestorm keeps its tags off the menu and status bars); take
    // the bars out if a tag kept under one shows the need
    let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(proj.width, proj.height) / proj.ppp);
    state.update(items, screen, &super::nameplate::declutter::Options::of(settings), eye, now)
}

/// What a name plate says about the avatar `o`. The states are those of
/// LLVOAvatar::idleUpdateNameTagText (away, do not disturb, typing, muted,
/// friend); the names and the complexity are those of the classic tag.
fn plate_content(
    world: &World,
    idx: usize,
    o: &crate::world::objects::Object,
    in_voice: bool,
    complexity: Option<&TagComplexity<'_>>,
    too_complex: bool,
    settings: &crate::settings::Settings,
    own_typing: bool,
    agent_distance: f32,
) -> super::nameplate::Content {
    use super::nameplate::{Content, Detail, Distance, Presence, Role};
    use super::presence::Status;
    let id = o.full_id;
    let own = id == world.agent_id;
    // the source of the Conversations window's dot too (ui/presence.rs)
    // our own plate says "Invisible" first, as the top bar's dot does:
    // nothing in the world tells it, the residents around still see us
    let presence = match super::presence::of_avatar(world, &id) {
        _ if own && world.status.invisible.on => Presence::Invisible,
        Status::Busy => Presence::Busy,
        Status::Away => Presence::Away,
        _ => Presence::Online,
    };
    let names = &world.social.avatar_names;
    let (name, username, legacy) = match names.get(&id) {
        Some(n) => {
            let (main, user) = n.tag_lines(&names.options);
            (main, user, n.user_name_for_display(&names.options))
        }
        None => {
            let legacy = o.display_name().unwrap_or_else(|| aurora_i18n::tr!("status-loading-2").into());
            (legacy.clone(), None, legacy)
        }
    };
    let blocked = !own && world.is_avatar_blocked(&id);
    // RLVa @shownames: what tells who stands behind a hidden name goes with
    // it, as in LLVOAvatar::idleUpdateNameTagText (no group title, never a
    // friend) and LGGContactSets::colorize (no relation colour, no set).
    // Aurora's own picture, staff mark and set appearance follow the rule;
    // "Blocked" stays a status, as "(Muted)" does on the Legacy Viewer's tag.
    let named = world.rlva_can_name(id);
    let friend = !own && world.rlva_shown_friend(&id);
    // the same rule as the classic tag (FSTagShowARW and its two options)
    let detail = complexity.and_then(|tc| {
        let shown = (own && tc.own) || (!own && (!tc.only_too_complex || tc.too_complex.contains(&idx)));
        let c = *tc.values.get(&id).filter(|_| shown)?;
        let figure = group_digits(c);
        let mut full: String = aurora_i18n::tr!("common-complexity", value0 = figure.clone());
        let mut short = figure;
        let area = tc.areas.get(&id).copied().unwrap_or(0.0);
        let over_area = tc.max > 0 && tc.max_area > 0.0 && area > tc.max_area;
        if over_area {
            let area: String = aurora_i18n::tr!("ui-hud-area-m2", value0 = group_digits(area as u32));
            full = format!("{full} · {area}");
            short = format!("{short} · {area}");
        }
        Some(Detail {
            full,
            short,
            alert: !own && tc.max > 0 && (c > tc.max || over_area),
        })
    });
    Content {
        appearance: world.rlva_contact_appearance(&id).clone(),
        name,
        username,
        title: o.group_title().filter(|_| named && world.group_titles.shows(own)),
        detail,
        role: Role::of(own, named && blocked, named && super::colors::is_linden(&legacy), friend),
        presence,
        in_voice,
        // FSShowTypingStateInNameTag. Our own plate too, from our typing
        // rather than the animation (it may be off), like its microphone:
        // the Legacy Viewer's tag never shows ours (the human's choice,
        // 2026-10-19)
        typing: settings.typing_in_name_tags && if own { own_typing } else { world.is_typing_nearby(&id) },
        friend,
        too_complex: !own && too_complex,
        // LLVOAvatar::getVisualMuteSettings (indra/newview/llvoavatar.cpp)
        // distinguishes an explicit rendering choice from an automatic limit.
        render_never: !own && too_complex && settings.render_exception(&id) == 1,
        blocked,
        mark: crate::world::staff::mark_named(&id, &legacy).filter(|_| named),
        distance: Distance::of(agent_distance, own, settings.tag_distance, settings.tag_distance_colors),
    }
}

/// What the avatars' name tags show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvatarTags {
    /// As Preferences › Name tags say.
    Shown,
    /// World › Hide name tags: a resident's chat bubble still shows, under
    /// their name, as with the name tags turned off in Preferences
    /// (LLVOAvatar::idleUpdateNameTag: `visible_chat`).
    Bubbles,
    /// Immersive mode without name tags: no plate, no bubble.
    Hidden,
}

/// What the name tags show: each mode keeps its own switch, the immersive
/// one (#859) and World › Hide name tags (`show_name_tags`).
pub fn avatar_tags(immersive: bool, immersive_name_tags: bool, show_name_tags: bool) -> AvatarTags {
    match (immersive, immersive_name_tags, show_name_tags) {
        (true, true, _) | (false, _, true) => AvatarTags::Shown,
        (true, false, _) => AvatarTags::Hidden,
        (false, _, false) => AvatarTags::Bubbles,
    }
}

/// Where an object's floating text stands (LLHUDText): 0.6 x its height
/// above it, pulled towards the camera by its radius.
fn text_anchor(pos: Vec3, scale: Vec3, eye: Vec3) -> Vec3 {
    let top = pos + Vec3::new(0.0, 0.0, scale.z * 0.6);
    let radius = (scale * 0.5).length();
    let to = top - eye;
    if to.length() > radius + 0.3 {
        top - to.normalize() * radius
    } else {
        top
    }
}

/// Whether the object `idx` (`id`) has a label in the world at all: shown
/// by its parcel (`parcel_object_visible`), by the snapshot's isolation, and
/// not the animation editor's local copy. The name tags, the floating texts
/// and the bubbles above objects all ask it.
fn label_visible(world: &World, idx: usize, id: &uuid::Uuid) -> bool {
    world.parcel_object_visible(idx) && crate::snapshot::isolate::object_visible(world, idx) && !world.is_local_copy(id)
}

/// How opaque a floating text is `distance` metres from the camera
/// (LLHUDText: whole up to FSHudTextFadeDistance, then fading over
/// FSHudTextFadeRange); a highlighted text never fades.
fn text_fade(settings: &crate::settings::Settings, distance: f32, highlighted: bool) -> f32 {
    let (fade_distance, fade_range) = (settings.floating_text_fade_distance, settings.floating_text_fade_range);
    if !highlighted && distance > fade_distance {
        (1.0 - (distance - fade_distance) / fade_range).max(0.0)
    } else {
        1.0
    }
}

/// Where a speaking object's bubble goes (`object_bubble_spots`).
#[derive(Debug)]
struct BubbleSpot {
    /// The speaker (`World::object_bubble_chat`).
    id: uuid::Uuid,
    /// The prim whose text anchor the bubble stands on: the speaker's, or
    /// its root's. Several speakers of a linkset can share one.
    anchor: usize,
    /// When the speaker's newest line was said.
    newest: Instant,
    /// Where that prim's floating text stands (`text_anchor`), the foot.
    at: Vec3,
    distance: f32,
    /// The floating text `draw` paints there, which the bubble rises over.
    text: Option<String>,
    /// That text is hover-highlighted: `draw` paints it in front of the
    /// scene, and the bubble goes with it.
    highlighted: bool,
}

/// How far each bubble on one anchor rises over the one under it: the
/// newest speaker's against the text (or the anchor), the others stacked
/// above it, newer under older, as the lines of one bubble read. `spots`:
/// (anchor, newest line, bubble height); the result is in the same order.
fn stacked_lifts(spots: &[(usize, Instant, f32)]) -> Vec<f32> {
    let mut order: Vec<usize> = (0..spots.len()).collect();
    order.sort_by(|&a, &b| spots[a].0.cmp(&spots[b].0).then(spots[b].1.cmp(&spots[a].1)));
    let mut lifts = vec![0.0; spots.len()];
    let mut under: Option<(usize, f32)> = None;
    for k in order {
        let (anchor, _, height) = spots[k];
        let lift = match under {
            Some((a, top)) if a == anchor => top,
            _ => 0.0,
        };
        lifts[k] = lift;
        under = Some((anchor, lift + height + super::chat_bubbles::GAP));
    }
    lifts
}

/// The objects with a bubble to show, and where (`object_bubbles`). A child
/// prim without a visible text of its own speaks from under its root's when
/// the root has one (the vendor's script in a child, the text on the root:
/// as `text_highlighted` takes them together), at any distance so that the
/// bubble does not jump when that text fades out; else from its own place.
/// `show_own`: our own attachments too; `hovered`: the object under the
/// pointer, whose linkset's text `draw` highlights at any distance.
fn object_bubble_spots(
    world: &World,
    eye: Vec3,
    settings: &crate::settings::Settings,
    show_own: bool,
    hovered: Option<usize>,
    now: Instant,
) -> Vec<BubbleSpot> {
    let objects = &world.objects;
    let highlight_root = hovered
        .filter(|_| settings.floating_text_hover_highlight)
        .map(|idx| objects.linkset_root(idx));
    // a text `draw` paints (it skips one of alpha 0 and RLVa's hidden ones)
    let has_text =
        |o: &crate::world::objects::Object| !o.text.is_empty() && o.text_color[3] != 0 && world.rlva.hover_visible(o.full_id, false);
    let mut spots = Vec::new();
    for id in world.object_bubble_chat.speakers(now) {
        let Some(idx) = objects.index_of_uuid(&id) else {
            continue;
        };
        let Some(o) = objects.get(idx) else {
            continue;
        };
        if !label_visible(world, idx, &id) {
            continue;
        }
        let root = objects.linkset_root(idx);
        let ours = objects
            .get(root)
            .and_then(|r| objects.parent_of(r))
            .and_then(|a| objects.get(a))
            .is_some_and(|a| a.is_avatar() && a.full_id == world.agent_id);
        if ours && !show_own {
            continue;
        }
        let text_idx = match objects.get(root) {
            Some(r) if root != idx && !has_text(o) && has_text(r) => root,
            _ => idx,
        };
        let Some(t) = objects.get(text_idx) else {
            continue;
        };
        let Some((pos, _, hud)) = Scene::object_transform(world, text_idx, now, 0) else {
            continue;
        };
        if hud {
            continue;
        }
        let at = text_anchor(pos, t.scale, eye);
        let distance = at.distance(eye);
        // over the floating text while `draw` paints it: highlighted, or
        // not yet too faint for `floating_text::paint` (alpha under 3)
        let highlighted = highlight_root.is_some_and(|r| text_highlighted(world, text_idx, r));
        let shown = has_text(t) && (highlighted || f32::from(t.text_color[3]) * text_fade(settings, distance, false) >= 3.0);
        let Some(newest) = world.object_bubble_chat.lines(&id, now).last().map(|(l, _)| l.said) else {
            continue;
        };
        spots.push(BubbleSpot {
            id,
            anchor: text_idx,
            newest,
            at,
            distance,
            text: shown.then(|| hover_text(world, t.full_id, false, &t.text)),
            highlighted: shown && highlighted,
        });
    }
    spots
}

/// The chat bubbles above the objects that speak (Preferences › Chat,
/// `object_chat_bubbles`, off; `chat_bubbles::object_layout`), an Aurora
/// option: where the object's floating text stands, above that text while
/// it shows, far first (`object_bubble_spots`). `plate`: in glass, as under
/// the name plates; else the classic tags' flat card. Painted before
/// `draw`, so that the name tags and the floating texts stay over them; the
/// scene hides what it has in front of them, as it does a name tag.
#[allow(clippy::too_many_arguments)]
pub fn object_bubbles(
    ctx: &egui::Context,
    p: &Palette,
    world: &World,
    proj: &Projector,
    eye: Vec3,
    settings: &crate::settings::Settings,
    show_own: bool,
    hovered: Option<usize>,
    plate: bool,
) {
    let now = Instant::now();
    let painter = world_painter(ctx);
    let mut laid = Vec::new();
    for spot in object_bubble_spots(world, eye, settings, show_own, hovered, now) {
        let Some(bubble) = super::chat_bubbles::object_layout(&painter, p, world, &world.object_bubble_chat, now, spot.id, spot.distance)
        else {
            continue;
        };
        let Some((sp, _)) = proj.project(spot.at) else {
            continue;
        };
        let text = spot.text.as_ref().map_or(0.0, |t| {
            super::floating_text::height(ctx, t.clone(), super::floating_text::WORLD_SIZE)
        });
        laid.push((spot, Pos2::new(sp.x, sp.y - text - super::chat_bubbles::GAP), bubble));
    }
    if laid.is_empty() {
        return;
    }
    // speakers of one linkset on one anchor: stacked, not on top of each other
    let lifts = stacked_lifts(&laid.iter().map(|(s, _, b)| (s.anchor, s.newest, b.size.y)).collect::<Vec<_>>());
    let mut bubbles: Vec<_> = laid
        .into_iter()
        .zip(lifts)
        .map(|((spot, foot, bubble), lift)| {
            let top = Pos2::new(foot.x, foot.y - lift - bubble.size.y);
            (spot.highlighted, spot.distance, spot.at, spot.id, top, bubble)
        })
        .collect();
    // far first; those over a highlighted text last, in front of the scene
    // as that text is (`draw`: no depth test while highlighted)
    bubbles.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
    let now_s = ctx.input(|i| i.time);
    for (highlighted, _, at, speaker, top, bubble) in &bubbles {
        if *highlighted {
            aurora_render::world_label_at(ctx, None);
        } else {
            aurora_render::world_label_of(ctx, *at, &("object bubble", speaker));
        }
        super::chat_bubbles::paint(&painter, p, bubble, *top, 1.0, settings.chat_bubble_opacity, plate, now_s);
    }
    aurora_render::world_label_at(ctx, None);
}

/// `voice`: avatars in voice chat (level, speaking); absence means no voice.
/// `plates`: the avatars get name plates instead of the classic tags.
/// Each name tag and floating text is painted after the mark of where it
/// stands in the world (`aurora_render::world_label_at`): the scene hides
/// what is behind it, as in Firestorm.
/// Returns the avatar name tags, far first as drawn (the last one on top).
#[allow(clippy::too_many_arguments)]
pub fn draw(
    ctx: &egui::Context,
    p: &Palette,
    icons: &super::icons::Icons,
    world: &World,
    scene: &Scene,
    proj: &Projector,
    eye: Vec3,
    show_own: bool,
    avatar_tags: AvatarTags,
    settings: &crate::settings::Settings,
    visibility: &mut NameTagVisibility,
    voice: &HashMap<uuid::Uuid, (f32, bool)>,
    audio: &crate::settings::AudioSettings,
    voice_tags: &mut super::voice_tag::VoiceTags,
    complexity: Option<TagComplexity<'_>>,
    loading: Option<&HashMap<uuid::Uuid, f32>>,
    plates: Option<PlateFrame<'_>>,
    bubbles: Option<super::chat_bubbles::Frame<'_>>,
    hovered: Option<usize>,
) -> Vec<NameTag> {
    let painter = world_painter(ctx);
    // FSHudTextUseHoverHighlight: the linkset under the pointer
    // (LLToolPie::handleHover, LLViewerObject::setTextIsHighlighted)
    let highlight_root = hovered
        .filter(|_| settings.floating_text_hover_highlight)
        .map(|idx| world.objects.linkset_root(idx));
    let mut texts: Vec<ObjectText> = Vec::new();
    let now = Instant::now();
    let now_s = ctx.input(|i| i.time);
    visibility.begin(settings, world.agent_id);
    // (distance, anchor, lines, voice: (level, speaking), loading, avatar,
    // where it stands in the world, temporary fade, chat bubble)
    #[allow(clippy::type_complexity)]
    let mut tags: Vec<(
        f32,
        Pos2,
        Vec<(String, Color32, f32)>,
        Option<(f32, bool)>,
        Option<f32>,
        Option<uuid::Uuid>,
        Vec3,
        f32,
        Option<super::chat_bubbles::Bubble>,
    )> = Vec::new();
    // the bubbles under the plates, painted right after their plate
    let mut plate_bubbles: HashMap<uuid::Uuid, super::chat_bubbles::Bubble> = HashMap::new();
    let mut name_tags = Vec::new();
    let (plates, plate_frame) = match plates {
        Some(f) => (Some(f.plates), Some((f.pictures, f.too_complex, f.demo_too_complex, f.own_typing))),
        None => (None, None),
    };
    let mut plate_tags: Vec<super::nameplate::Tag<'_>> = Vec::new();
    // only the avatars and the objects with a text: a shop has thousands of
    // objects for a few dozen of these
    for (idx, o) in world.objects.avatars().chain(world.objects.texted()) {
        // (AURORA_PROFILE: the avatars' turns and the texts' apart)
        let _scope = crate::frame_profile::Scope::new(if o.is_avatar() { "tags_avatars" } else { "tags_texts" });
        // the animation editor's mirror of us has no name tag
        if !label_visible(world, idx, &o.full_id) || scene.hides_loading_label(world, idx) {
            continue;
        }
        if !o.is_avatar() && !world.rlva.hover_visible(o.full_id, scene.gpu.get(idx).is_some_and(|g| g.hud)) {
            continue;
        }
        if o.is_avatar() {
            // immersive mode without name tags: no plate, no bubble under it
            if avatar_tags == AvatarTags::Hidden {
                continue;
            }
            // RLVa @shownearby empties the lists of who is around, never the
            // tags: only @shownametags hides them (RlvActions::canShowNameTag
            // in LLVOAvatar::idleUpdateNameTag), and @shownames their names
            let own = o.full_id == world.agent_id;
            if own && !show_own {
                continue;
            }
            let Some((pos, _, _)) = Scene::object_transform(world, idx, now, 0) else {
                continue;
            };
            // the animation editor's couple partner, moved on screen: the
            // tag goes with the body (`World::couple_shift`)
            let pos = world
                .avatar_models
                .get(&o.full_id)
                .and_then(|model| world.couple_shift(o.full_id, *model))
                .map_or(pos, |shift| shift.transform_point3(pos));
            let d = pos.distance(eye);
            // from us, not from the camera: the RLVa limits and the tags'
            // distance (LLVOAvatar::idleUpdateNameTagText: gAgent's position)
            let agent_distance = pos.distance(world.agent.position);
            let rlva_tag = world.rlva.nametag_visible(o.full_id, world.agent_id, agent_distance);
            // a resident with a bubble shows it under their name whatever
            // the name tags' settings, their distance, their timer and
            // @shownametags (LLVOAvatar::idleUpdateNameTag, llvoavatar.cpp:
            // render_name = visible_chat || visible_typing || (fRlvShowAvTag && ...))
            let chatting = bubbles.as_ref().is_some_and(|b| super::chat_bubbles::shows(world, b, o.full_id, d));
            // a hidden name's tag follows the other residents' switch: the
            // friends' one would tell which strangers are friends
            let names = avatar_tags == AvatarTags::Shown && name_tag_enabled(settings, own, world.rlva_shown_friend(&o.full_id));
            if !chatting && (!rlva_tag || !names || d > settings.name_tag_distance) {
                continue;
            }
            let head = scene.name_tag_anchor(&o.full_id, pos);
            if !scene.portal_keeps_point(idx, head) {
                continue;
            }
            let Some(sp) = proj.project_name_tag(pos, head) else {
                continue;
            };
            let alpha = visibility.alpha(o.full_id, now_s, settings);
            let alpha = if chatting { 1.0 } else { alpha };
            if alpha <= 0.0 {
                continue;
            }
            let bubble = bubbles
                .as_ref()
                .filter(|_| chatting)
                .and_then(|b| super::chat_bubbles::layout(&painter, p, world, b, o.full_id, d));
            // the name tag rises above its bubble
            let lift = bubble.as_ref().map_or(0.0, |b| b.size.y + super::chat_bubbles::GAP);
            let at = tag_point(head, eye);
            if let Some((pictures, too_complex, demo_too_complex, own_typing)) = plate_frame {
                use super::nameplate::Picture;
                let id = o.full_id;
                let in_voice = voice.get(&id).copied();
                let too = too_complex.contains(&idx) || demo_too_complex == Some(id);
                // a picture is asked for until the profile says there is none
                let picture = match pictures.get(&id) {
                    // a profile picture names its resident as well as the
                    // name RLVa hides
                    _ if !world.rlva_can_name(id) => Picture::None,
                    Some(texture) => Picture::Loaded(texture),
                    None if world.profiles.get(&id).is_some_and(|pr| pr.sl_image.is_nil()) => Picture::None,
                    None => Picture::Wanted,
                };
                if let Some(bubble) = bubble {
                    plate_bubbles.insert(id, bubble);
                }
                plate_tags.push(super::nameplate::Tag {
                    id,
                    anchor: sp - egui::vec2(0.0, lift),
                    at,
                    distance: d,
                    // the distance fade of the classic tags
                    fade: (1.0 - (d - 40.0) / 24.0).clamp(0.35, 1.0) * alpha,
                    content: plate_content(
                        world,
                        idx,
                        o,
                        in_voice.is_some()
                            && audio.voice_visualizer_dot
                            && audio.world_voice_visualizer(id == world.agent_id, world.calls.active.is_some(), false),
                        complexity.as_ref(),
                        too,
                        settings,
                        own_typing,
                        agent_distance,
                    ),
                    voice: in_voice.filter(|_| audio.world_voice_visualizer(id == world.agent_id, world.calls.active.is_some(), false)),
                    loading: loading.and_then(|l| l.get(&id).copied()),
                    picture,
                });
                continue;
            }
            let mut lines = Vec::new();
            // status line first, as LLVOAvatar::idleUpdateNameTagText: "(Away, Blocked)"
            {
                use crate::world::status::{ANIM_AWAY, ANIM_DO_NOT_DISTURB};
                let anims = world.animations_of(&o.full_id);
                let playing = |id: uuid::Uuid| anims.iter().any(|a| a.id == id);
                let mut status = Vec::new();
                if playing(ANIM_AWAY) {
                    status.push(aurora_i18n::tr!("common-away"));
                }
                if playing(ANIM_DO_NOT_DISTURB) {
                    status.push(aurora_i18n::tr!("common-do-not-disturb"));
                }
                if world.is_avatar_blocked(&o.full_id) {
                    status.push(aurora_i18n::tr!("ui-hud-blocked"));
                }
                // FSShowTypingStateInNameTag, last, never on our own tag
                if settings.typing_in_name_tags && o.full_id != world.agent_id && world.is_typing_nearby(&o.full_id) {
                    status.push(aurora_i18n::tr!("radar-col-typing"));
                }
                if !status.is_empty() {
                    lines.push((format!("({})", status.join(", ")), p.muted, 11.0));
                }
            }
            // never the title of a resident whose name RLVa hides
            // (`render_title && fRlvShowAvName` in idleUpdateNameTagText)
            if let Some(t) = o
                .group_title()
                .filter(|_| world.rlva_can_name(o.full_id) && world.group_titles.shows(o.full_id == world.agent_id))
            {
                lines.push((t, p.muted, 11.0));
            }
            // LLVOAvatar::idleUpdateNameTagText: the display name, then the
            // username in small when one was chosen; getNameTagColor: match /
            // mismatch, Lindens by their legacy name (display names can lie)
            let names = &world.social.avatar_names;
            let (name, username, custom, legacy) = match names.get(&o.full_id) {
                Some(n) => {
                    let (main, user) = n.tag_lines(&names.options);
                    // (by the name itself, not by the stand-in RLVa shows
                    // for it: LLVOAvatar::getNameTagColor asks the cache)
                    let custom = names.options.use_display_names && names.raw(&o.full_id).is_some_and(|n| !n.is_default);
                    (main, user, custom, n.user_name_for_display(&names.options))
                }
                None => {
                    let legacy = o.display_name().unwrap_or_else(|| aurora_i18n::tr!("status-loading-2").into());
                    (legacy.clone(), None, false, legacy)
                }
            };
            let own = o.full_id == world.agent_id;
            let distance = super::nameplate::Distance::of(agent_distance, own, settings.tag_distance, settings.tag_distance_colors);
            let band = distance.map(|d| super::colors::range_color(p, Some(d.meters)));
            let col = match band {
                // FSTagShowDistanceColors, unless the name has its relation's color
                Some(band) if settings.tag_distance_colors && !super::colors::relation_tag(world, &o.full_id, &legacy) => band,
                _ => super::colors::tag_color(world, &o.full_id, &legacy, custom),
            };
            lines.push((name, col, 13.0));
            if let Some(u) = username {
                let dim = |v: u8| (v as f32 * 0.83) as u8;
                lines.push((
                    u,
                    Color32::from_rgba_unmultiplied(dim(col.r()), dim(col.g()), dim(col.b()), col.a()),
                    11.0,
                ));
            }
            // FSTagShowDistance: its own small line under the names, in the
            // color of its band, before the complexity
            if let (Some(d), Some(band)) = (distance.filter(|d| d.shown), band) {
                lines.push((d.text(), band, 11.0));
            }
            // complexity under the name (Firestorm FSTagShowARW): red as it
            // nears the limit, green fading past it; grey for ourselves or
            // without a limit; the surface area too when it is the reason
            if let Some(tc) = &complexity {
                let own = o.full_id == world.agent_id;
                let too = tc.too_complex.contains(&idx);
                if ((own && tc.own) || (!own && (!tc.only_too_complex || too)))
                    && let Some(&c) = tc.values.get(&o.full_id)
                {
                    let ratio_color = |v: f32, m: f32| {
                        let green = 1.0 - ((v - m) / m).clamp(0.0, 1.0);
                        let red = (v / m).min(1.0);
                        // theme-guard: content — Firestorm's complexity ramp (complexity_color: red and green levels)
                        Color32::from_rgb((red * 255.0) as u8, (green * 255.0) as u8, 0)
                    };
                    let col = if tc.max == 0 || own {
                        // theme-guard: content — Firestorm's complexity without a limit (LLColor4::grey1)
                        Color32::from_gray(190)
                    } else {
                        // the red–green ramp, daltonised for a colour blindness
                        crate::colorblind::adapt(ratio_color(c as f32, tc.max as f32), crate::colorblind::current())
                    };
                    lines.push((
                        aurora_i18n::tr!("common-complexity", value0 = group_digits(c).to_string()),
                        col,
                        11.0,
                    ));
                    let area = tc.areas.get(&o.full_id).copied().unwrap_or(0.0);
                    if tc.max > 0 && tc.max_area > 0.0 && area > tc.max_area {
                        lines.push((
                            aurora_i18n::tr!("ui-hud-area-m2", value0 = group_digits(area as u32).to_string()),
                            ratio_color(area, tc.max_area),
                            11.0,
                        ));
                    }
                }
            }
            let in_voice = voice.get(&o.full_id).copied();
            let progress = loading.and_then(|l| l.get(&o.full_id).copied());
            tags.push((
                d,
                sp - egui::vec2(0.0, lift),
                lines,
                in_voice,
                progress,
                Some(o.full_id),
                at,
                alpha,
                bubble,
            ));
        } else {
            let Some((pos, _, hud)) = Scene::object_transform(world, idx, now, 0) else {
                continue;
            };
            if hud {
                continue;
            }
            // LLHUDText: fade from FSHudTextFadeDistance over
            // FSHudTextFadeRange (8 m and 4 m), anchored 0.6 x height above
            // the object and pulled towards the camera by its radius; the
            // highlighted text neither fades nor goes away with the distance
            let (fade_distance, fade_range) = (settings.floating_text_fade_distance, settings.floating_text_fade_range);
            let c = o.text_color;
            if c[3] == 0 {
                continue;
            }
            let highlighted = highlight_root.is_some_and(|root| text_highlighted(world, idx, root));
            let anchor = text_anchor(pos, o.scale, eye);
            let d = anchor.distance(eye);
            if !highlighted && d > fade_distance + fade_range {
                continue;
            }
            let fade = text_fade(settings, d, highlighted);
            let Some((sp, _)) = proj.project(anchor) else {
                continue;
            };
            // LLHUDText::renderText: the highlighted text at full opacity
            let alpha = if highlighted { 255.0 } else { c[3] as f32 * fade };
            let background = floating_text_background(settings, highlighted, fade, c).filter(|_| !worn(world, idx));
            texts.push(ObjectText {
                id: o.full_id,
                distance: d,
                at: anchor,
                screen: sp,
                text: hover_text(world, o.full_id, false, &o.text),
                color: Color32::from_rgba_unmultiplied(c[0], c[1], c[2], alpha as u8),
                background,
                highlighted,
            });
        }
    }
    visibility.finish();
    let mut ts = Instant::now();
    // the filtered texts of the objects gone are forgotten
    let cached = world.rlva.hover_texts.count();
    if cached > 256 && cached > 2 * world.objects.texted().count() {
        world.rlva.hover_texts.retain(|id| world.objects.index_of_uuid(id).is_some());
    }
    // the floating texts under the name tags, far first; the highlighted
    // one last, over everything (LLHUDObject's hud_object_further_away)
    texts.sort_by(|a, b| b.distance.total_cmp(&a.distance));
    let (highlighted, texts): (Vec<_>, Vec<_>) = texts.into_iter().partition(|t| t.highlighted);
    for t in texts {
        aurora_render::world_label_of(ctx, t.at, &("floating text", t.id));
        super::floating_text::paint(
            &painter,
            t.text,
            t.screen,
            super::floating_text::WORLD_SIZE,
            t.color,
            1.0,
            t.background,
        );
    }
    ts = crate::frame_profile::step("tags_texts_paint", ts);
    // the classic tag is a small card of the theme
    let tag_radius = ctx.global_style().visuals.window_corner_radius;
    if plates.is_none() {
        far_first(settings, &mut visibility.declutter, &mut tags, |t| (t.5.unwrap_or_default(), t.0));
    }
    let opacity = bubbles.as_ref().map_or(0.0, |b| b.opacity);
    // measured before any is drawn: the ones that overlap slide apart
    let measured: Vec<(f32, Vec<_>)> = tags
        .iter()
        .map(|(d, _, lines, .., alpha, _)| {
            let fade = (1.0 - (d - 40.0) / 24.0).clamp(0.35, 1.0) * alpha;
            let galleys = lines
                .iter()
                .map(|(t, c, s)| super::bidi::no_wrap(painter.ctx(), t.clone(), FontId::proportional(*s), c.gamma_multiply(fade)))
                .collect();
            (fade, galleys)
        })
        .collect();
    let classic_rect = |sp: Pos2, galleys: &[std::sync::Arc<egui::Galley>]| {
        let total_h: f32 = galleys.iter().map(|g| g.size().y).sum();
        let max_w = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
        let w = max_w + 12.0 + super::voice_tag::TAG_EXTRA_WIDTH;
        egui::Rect::from_min_size(Pos2::new(sp.x - w * 0.5, sp.y - total_h - 3.0), egui::vec2(w, total_h + 6.0))
    };
    // (with the plates, every avatar has one and these are empty)
    let offsets = if plates.is_none() {
        let items: Vec<_> = tags
            .iter()
            .zip(&measured)
            .map(|(t, (_, galleys))| {
                let tag = classic_rect(t.1, galleys);
                super::nameplate::declutter::Item {
                    id: t.5.unwrap_or_default(),
                    rect: with_bubble(tag, t.8.as_ref()),
                    height: tag.height(),
                }
            })
            .collect();
        declutter_offsets(settings, &mut visibility.declutter, proj, eye, now_s, &items)
    } else {
        Vec::new()
    };
    for (i, ((_, sp, _, in_voice, progress, avatar, at, _, bubble), (fade, galleys))) in tags.into_iter().zip(measured).enumerate() {
        // the scene hides what it has in front of this point; frame
        // generation follows the avatar's tag from frame to frame
        match avatar {
            Some(id) => aurora_render::world_label_of(ctx, at, &("name tag", id)),
            None => aurora_render::world_label_at(ctx, Some(at)),
        }
        let sp = sp + offsets.get(i).copied().unwrap_or_default();
        let r = classic_rect(sp, &galleys);
        let mut y = r.top() + 3.0;
        let visualizer = audio.world_voice_visualizer(avatar == Some(world.agent_id), world.calls.active.is_some(), false);
        let no_voice = visualizer && in_voice.is_none();
        let voice_w = if no_voice { super::voice_tag::ICON_WIDTH } else { 0.0 };
        let text_x = sp.x + voice_w * 0.5;
        if let Some(id) = avatar {
            name_tags.push(NameTag::new(id, r, at, proj));
        }
        painter.rect_filled(
            r,
            tag_radius,
            Color32::from_rgba_unmultiplied(p.bar.r(), p.bar.g(), p.bar.b(), (190.0 * fade) as u8),
        );
        // still loading: thin progress bar along the bottom of the tag
        // (violet -> turquoise, like the loading screens)
        if let Some(f) = progress {
            let track = egui::Rect::from_min_max(
                Pos2::new(r.left() + 4.0, r.bottom() - 3.0),
                Pos2::new(r.right() - 4.0, r.bottom() - 1.0),
            );
            painter.rect_filled(track, super::widgets::TRACK_RADIUS, p.field.gamma_multiply(fade));
            let fill = egui::Rect::from_min_max(
                track.min,
                Pos2::new(track.left() + track.width() * f.clamp(0.02, 1.0), track.bottom()),
            );
            let (a, b) = (p.violet.gamma_multiply(fade), p.teal.gamma_multiply(fade));
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(fill.left_top(), a);
            mesh.colored_vertex(fill.right_top(), b);
            mesh.colored_vertex(fill.right_bottom(), b);
            mesh.colored_vertex(fill.left_bottom(), a);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(mesh);
        }
        if let Some(id) = avatar.filter(|_| visualizer) {
            voice_tags.paint(&painter, p, id, r, in_voice, now_s, fade);
            if audio.voice_visualizer_dot && in_voice.is_some() {
                painter.circle_filled(Pos2::new(r.left() + 12.0, r.center().y), 3.0, p.success.gamma_multiply(fade));
            }
        }
        if no_voice && let Some(icon) = icons.get("microphone-off") {
            let center = Pos2::new(r.left() + 6.0 + super::voice_tag::ICON_SIZE * 0.5, r.center().y);
            let icon_rect = egui::Rect::from_center_size(center, egui::Vec2::splat(super::voice_tag::ICON_SIZE));
            painter.image(
                icon.id(),
                icon_rect,
                egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                p.danger.gamma_multiply(fade),
            );
        }
        if let Some(b) = &bubble {
            let top = Pos2::new(sp.x, r.bottom() + super::chat_bubbles::GAP);
            super::chat_bubbles::paint(&painter, p, b, top, fade, opacity, false, now_s);
        }
        for g in galleys {
            let h = g.size().y;
            let pos = Pos2::new(text_x, y);
            let rect = Align2::CENTER_TOP.anchor_size(pos, g.size());
            // every line was laid out with its own color: nothing to fall back on
            painter.galley(rect.min, g, Color32::PLACEHOLDER);
            y += h;
        }
    }
    ts = crate::frame_profile::step("tags_classic_paint", ts);
    if let Some(plates) = plates {
        far_first(settings, &mut visibility.declutter, &mut plate_tags, |t| (t.id, t.distance));
        // a plate's size is known once drawn: the plates of the last frame
        // slide apart, a new one joins them once it has been drawn at rest
        let (index, items): (Vec<usize>, Vec<_>) = plate_tags
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                // laid out as `paint::plate` does: centred on the anchor,
                // above it; its size at rest (rounded to whole pixels as
                // drawn, the rectangle would feed back into the push)
                let size = plates.steady_size(t.id)?;
                let plate = egui::Rect::from_min_size(t.anchor - egui::vec2(size.x * 0.5, size.y), size);
                Some((
                    i,
                    super::nameplate::declutter::Item {
                        id: t.id,
                        rect: with_bubble(plate, plate_bubbles.get(&t.id)),
                        height: plate.height(),
                    },
                ))
            })
            .unzip();
        for (i, offset) in index
            .into_iter()
            .zip(declutter_offsets(settings, &mut visibility.declutter, proj, eye, now_s, &items))
        {
            plate_tags[i].anchor += offset;
        }
        let fades: HashMap<uuid::Uuid, f32> = if plate_bubbles.is_empty() {
            HashMap::new()
        } else {
            plate_tags.iter().map(|t| (t.id, t.fade)).collect()
        };
        plates.paint(&painter, p, icons, &plate_tags, now_s, |id, rect, at, marker_slot| {
            // right after its plate, before the nearer ones
            if let Some(b) = plate_bubbles.get(&id) {
                let top = Pos2::new(rect.center().x, rect.bottom() + super::chat_bubbles::GAP);
                let fade = fades.get(&id).copied().unwrap_or(1.0);
                super::chat_bubbles::paint(&painter, p, b, top, fade, opacity, true, now_s);
            }
            name_tags.push(NameTag {
                marker_slot,
                ..NameTag::new(id, rect, at, proj)
            })
        });
    }
    crate::frame_profile::step("tags_plates_paint", ts);
    // what else is painted for the world (the tracking beacon) stands nowhere
    aurora_render::world_label_at(ctx, None);
    // the highlighted text, in front of the scene too (LLHUDText::render:
    // no depth test while highlighted), timed with the other floating texts
    let highlighted_paint = crate::frame_profile::Scope::new("tags_texts_paint");
    for t in highlighted {
        super::floating_text::paint(
            &painter,
            t.text,
            t.screen,
            super::floating_text::WORLD_SIZE,
            t.color,
            1.0,
            t.background,
        );
    }
    drop(highlighted_paint);
    voice_tags.prune(now_s);
    name_tags
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hide name tags keeps the chat bubbles, as the Legacy Viewer does with
    /// its names off; immersive mode keeps its own switch, which hides both.
    #[test]
    fn each_mode_keeps_its_own_name_tag_switch() {
        assert_eq!(avatar_tags(false, false, true), AvatarTags::Shown);
        assert_eq!(avatar_tags(false, true, false), AvatarTags::Bubbles);
        assert_eq!(avatar_tags(true, false, true), AvatarTags::Hidden);
        assert_eq!(avatar_tags(true, true, false), AvatarTags::Shown);
    }

    #[test]
    fn plate_render_badges_distinguish_manual_limits_and_follow_setting_changes() {
        use super::super::nameplate::{Badge, Level, badges};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::tags::events()) {
            world.apply(event);
        }
        let (idx, avatar) = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .expect("a demo avatar");
        let mut settings = crate::settings::Settings::default();
        for mode in [0, 1, 2, 1, 0] {
            settings.set_render_exception(avatar.full_id, mode);
            for silhouette in [false, true] {
                let content = plate_content(&world, idx, avatar, false, None, silhouette, &settings, false, 5.0);
                let expected = if mode == 1 { Badge::RenderNever } else { Badge::TooComplex };
                for level in [Level::Full, Level::Compact] {
                    let shown: Vec<_> = badges(level, &content)
                        .iter()
                        .filter(|b| matches!(b, Badge::RenderNever | Badge::TooComplex))
                        .collect();
                    assert_eq!(shown, if silhouette { vec![expected] } else { vec![] });
                }
                assert_eq!(badges(Level::Far, &content).len(), 0);
            }
        }
        let (idx, avatar) = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id == world.agent_id)
            .expect("our demo avatar");
        settings.set_render_exception(avatar.full_id, 1);
        let own = plate_content(&world, idx, avatar, false, None, true, &settings, false, 0.0);
        assert!(!own.too_complex && !own.render_never, "our own avatar has no rendering-limit badge");
    }

    /// RLVa @shownames: a plate tells nothing of who stands behind a hidden
    /// name (LLVOAvatar::idleUpdateNameTagText: no title, never a friend).
    #[test]
    fn rlva_hidden_names_keep_title_friendship_and_contact_set_off_their_plate() {
        use super::super::nameplate::Role;
        use crate::world::contact_sets::{Appearance, Visuals};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::tags::events()) {
            world.apply(event);
        }
        let (idx, id) = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id && o.group_title().is_some() && !world.is_avatar_blocked(&o.full_id))
            .map(|(idx, o)| (idx, o.full_id))
            .expect("a demo avatar with a group title");
        if !world.social.is_friend(&id) {
            world.social.friends.push(crate::world::social::Friend {
                id,
                online: true,
                rights_given: 0,
                rights_has: 0,
            });
        }
        let sets = &mut world.contact_sets;
        sets.add_set("Team");
        sets.add_to_set(&[id], "Team", |_| true);
        sets.set_color("Team", [0.6, 0.2, 0.8, 1.0]);
        sets.set_visuals(
            "Team",
            Visuals {
                border: true,
                ..Default::default()
            },
        );
        world.rlva_configure(true);
        let settings = crate::settings::Settings::default();
        let content = |world: &World| {
            let avatar = world.objects.get(idx).expect("the demo avatar");
            plate_content(world, idx, avatar, false, None, false, &settings, false, 5.0)
        };
        let shown = content(&world);
        assert!(shown.friend && shown.title.is_some());
        assert_ne!(*shown.appearance, Appearance::default());
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Plate fixture".into(),
            source_id: uuid::Uuid::from_u128(4),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@shownames=n".into(),
        }));
        world.refresh_rlva_privacy();
        let hidden = content(&world);
        assert_ne!(hidden.name, shown.name);
        assert_eq!(
            (hidden.title, hidden.friend, hidden.role, hidden.mark),
            (None, false, Role::Resident, None)
        );
        assert_eq!(*hidden.appearance, Appearance::default());
        // ours is never hidden
        let (idx, avatar) = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id == world.agent_id)
            .expect("our demo avatar");
        assert_eq!(
            plate_content(&world, idx, avatar, false, None, false, &settings, false, 0.0).role,
            Role::Own
        );
    }

    #[test]
    fn name_tag_categories_follow_their_switches_and_off_hides_our_own() {
        for own in [false, true] {
            for friends in [false, true] {
                for others in [false, true] {
                    let settings = crate::settings::Settings {
                        show_own_name_tag: own,
                        show_friend_name_tags: friends,
                        show_other_name_tags: others,
                        ..Default::default()
                    };
                    // ours: its switch, while the residents' tags are not all off
                    assert_eq!(name_tag_enabled(&settings, true, false), own && (friends || others));
                    assert_eq!(name_tag_enabled(&settings, true, true), own && (friends || others));
                    assert_eq!(name_tag_enabled(&settings, false, true), friends);
                    assert_eq!(name_tag_enabled(&settings, false, false), others);
                }
            }
        }
    }

    #[test]
    fn temporary_name_tags_fade_once_and_restart_only_after_leaving_view() {
        let settings = crate::settings::Settings {
            temporary_name_tags: true,
            ..Default::default()
        };
        let agent = uuid::Uuid::from_u128(1);
        let avatar = uuid::Uuid::from_u128(2);
        let mut visibility = NameTagVisibility::default();
        for (now, expected) in [(100.0, 1.0), (109.0, 1.0), (109.5, 0.5), (110.0, 0.0), (130.0, 0.0)] {
            visibility.begin(&settings, agent);
            assert_eq!(visibility.alpha(avatar, now, &settings), expected);
            visibility.finish();
        }
        visibility.begin(&settings, agent);
        visibility.finish();
        assert!(visibility.visible.is_empty(), "off-screen and departed avatars are pruned");
        visibility.begin(&settings, agent);
        assert_eq!(visibility.alpha(avatar, 140.0, &settings), 1.0);
        visibility.finish();
    }

    #[test]
    fn temporary_name_tags_have_individual_clocks_and_live_setting_changes_restart_them() {
        let mut settings = crate::settings::Settings {
            temporary_name_tags: true,
            name_tag_show_seconds: 1.0,
            ..Default::default()
        };
        let agent = uuid::Uuid::from_u128(1);
        let a = uuid::Uuid::from_u128(2);
        let b = uuid::Uuid::from_u128(3);
        let mut visibility = NameTagVisibility::default();
        visibility.begin(&settings, agent);
        assert_eq!(visibility.alpha(a, 0.0, &settings), 1.0);
        visibility.finish();
        visibility.begin(&settings, agent);
        assert_eq!(visibility.alpha(a, 0.5, &settings), 0.5);
        assert_eq!(visibility.alpha(b, 0.5, &settings), 1.0);
        visibility.finish();
        settings.name_tag_show_seconds = 60.0;
        visibility.begin(&settings, agent);
        assert_eq!(visibility.alpha(a, 20.0, &settings), 1.0);
        visibility.finish();
        settings.temporary_name_tags = false;
        visibility.begin(&settings, agent);
        assert_eq!(visibility.alpha(a, 1000.0, &settings), 1.0);
        visibility.finish();
        assert!(visibility.visible.is_empty());
    }

    #[test]
    fn our_own_tag_can_stay_while_the_others_fade() {
        let mut settings = crate::settings::Settings {
            temporary_name_tags: true,
            ..Default::default()
        };
        let agent = uuid::Uuid::from_u128(1);
        let avatar = uuid::Uuid::from_u128(2);
        let mut visibility = NameTagVisibility::default();
        let at = |visibility: &mut NameTagVisibility, settings: &crate::settings::Settings, now: f64| {
            visibility.begin(settings, agent);
            let alphas = (visibility.alpha(agent, now, settings), visibility.alpha(avatar, now, settings));
            visibility.finish();
            alphas
        };
        assert_eq!(at(&mut visibility, &settings, 0.0), (1.0, 1.0));
        assert_eq!(at(&mut visibility, &settings, 30.0), (0.0, 0.0), "ours fades too by default");
        settings.name_tag_keep_own = true;
        assert_eq!(
            at(&mut visibility, &settings, 30.0),
            (1.0, 0.0),
            "ours shows again, the other one stays faded"
        );
    }

    #[test]
    fn a_hovered_tag_shows_again_and_fades_over_a_second_once_left() {
        let settings = crate::settings::Settings {
            temporary_name_tags: true,
            name_tag_hover_reveal: true,
            ..Default::default()
        };
        let agent = uuid::Uuid::from_u128(1);
        let avatar = uuid::Uuid::from_u128(2);
        let mut visibility = NameTagVisibility::default();
        let at = |visibility: &mut NameTagVisibility, now: f64, hovered: bool| {
            visibility.hovered = hovered.then_some(avatar);
            visibility.begin(&settings, agent);
            let alpha = visibility.alpha(avatar, now, &settings);
            visibility.finish();
            alpha
        };
        assert_eq!(at(&mut visibility, 0.0, false), 1.0);
        assert_eq!(at(&mut visibility, 20.0, false), 0.0);
        assert_eq!(at(&mut visibility, 21.0, true), 1.0);
        assert_eq!(at(&mut visibility, 40.0, true), 1.0, "full as long as it is hovered");
        assert_eq!(at(&mut visibility, 40.5, false), 0.5);
        assert_eq!(at(&mut visibility, 41.0, false), 0.0);
        // a fresh tag keeps its own time under the pointer
        let mut fresh = NameTagVisibility::default();
        assert_eq!(at(&mut fresh, 100.0, true), 1.0);
        assert_eq!(at(&mut fresh, 103.0, false), 1.0);
        assert_eq!(at(&mut fresh, 109.5, false), 0.5);
        // off: the pointer changes nothing
        let off = crate::settings::Settings {
            name_tag_hover_reveal: false,
            ..settings.clone()
        };
        let mut plain = NameTagVisibility {
            hovered: Some(avatar),
            ..Default::default()
        };
        plain.begin(&off, agent);
        assert_eq!(plain.alpha(avatar, 0.0, &off), 1.0);
        plain.finish();
        plain.begin(&off, agent);
        assert_eq!(plain.alpha(avatar, 20.0, &off), 0.0);
        plain.finish();
    }

    #[test]
    fn hidden_and_expired_name_tags_have_no_hit_rectangles_in_either_style() {
        use std::collections::HashSet;
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::tags::events()) {
            world.apply(event);
        }
        let scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = super::super::icons::Icons::default();
        let proj = Projector {
            view_proj: Mat4::from_scale(Vec3::splat(1.0 / 512.0)),
            width: 1600.0,
            height: 900.0,
            ppp: 1.0,
        };
        let empty = HashMap::new();
        let pictures = HashMap::new();
        let too_complex = HashSet::new();
        for classic in [false, true] {
            let mut visibility = NameTagVisibility::default();
            let mut plates = super::super::nameplate::Plates::default();
            let mut voice_tags = super::super::voice_tag::VoiceTags::default();
            let mut frame = |settings: &crate::settings::Settings, time| {
                let mut hits = Vec::new();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        time: Some(time),
                        ..Default::default()
                    },
                    |ui| {
                        hits = draw(
                            ui.ctx(),
                            &p,
                            &icons,
                            &world,
                            &scene,
                            &proj,
                            Vec3::new(128.0, 128.0, 5.0),
                            true,
                            AvatarTags::Shown,
                            settings,
                            &mut visibility,
                            &empty,
                            &settings.audio,
                            &mut voice_tags,
                            None,
                            None,
                            (!classic).then_some(PlateFrame {
                                plates: &mut plates,
                                pictures: &pictures,
                                too_complex: &too_complex,
                                demo_too_complex: None,
                                own_typing: false,
                            }),
                            None,
                            None,
                        );
                    },
                );
                output.textures_delta.clear();
                hits.into_iter().map(|tag| tag.id).collect::<HashSet<_>>()
            };
            let mut settings = crate::settings::Settings {
                name_tag_distance: 128.0,
                ..Default::default()
            };
            let all = frame(&settings, 0.0);
            assert!(all.contains(&world.agent_id), "fixture includes our tag");
            assert!(
                all.iter().any(|id| *id != world.agent_id && world.social.is_friend(id)),
                "fixture includes a friend"
            );
            assert!(
                all.iter().any(|id| *id != world.agent_id && !world.social.is_friend(id)),
                "fixture includes another resident"
            );
            for (own, friends, others) in [(false, true, true), (true, false, true), (true, true, false), (false, false, false)] {
                settings.show_own_name_tag = own;
                settings.show_friend_name_tags = friends;
                settings.show_other_name_tags = others;
                let expected: HashSet<_> = all
                    .iter()
                    .copied()
                    .filter(|id| name_tag_enabled(&settings, *id == world.agent_id, world.social.is_friend(id)))
                    .collect();
                assert_eq!(frame(&settings, 1.0), expected, "classic={classic}");
            }
            settings.show_own_name_tag = true;
            settings.show_friend_name_tags = true;
            settings.show_other_name_tags = true;
            settings.temporary_name_tags = true;
            assert_eq!(frame(&settings, 2.0), all);
            assert!(
                frame(&settings, 12.0).is_empty(),
                "expired tags cannot receive clicks, classic={classic}"
            );
        }
    }

    /// RLVa: @shownearby leaves the name tags alone, @shownames sends a
    /// friend's tag to the other residents' switch, @shownametags hides all
    /// but ours (RlvActions::canShowNameTag in LLVOAvatar::idleUpdateNameTag).
    #[test]
    fn rlva_shownearby_keeps_name_tags_that_shownametags_hides() {
        use std::collections::HashSet;
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::tags::events()) {
            world.apply(event);
        }
        let scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = super::super::icons::Icons::default();
        let proj = Projector {
            view_proj: Mat4::from_scale(Vec3::splat(1.0 / 512.0)),
            width: 1600.0,
            height: 900.0,
            ppp: 1.0,
        };
        let empty = HashMap::new();
        let frame = |world: &World, settings: &crate::settings::Settings| {
            let mut hits = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                hits = draw(
                    ui.ctx(),
                    &p,
                    &icons,
                    world,
                    &scene,
                    &proj,
                    Vec3::new(128.0, 128.0, 5.0),
                    true,
                    AvatarTags::Shown,
                    settings,
                    &mut NameTagVisibility::default(),
                    &empty,
                    &settings.audio,
                    &mut super::super::voice_tag::VoiceTags::default(),
                    None,
                    None,
                    None,
                    None,
                    None,
                );
            });
            output.textures_delta.clear();
            hits.into_iter().map(|tag| tag.id).collect::<HashSet<_>>()
        };
        let restrict = |world: &mut World, command: &str| {
            assert!(world.rlva.receive(&aurora_net::ChatMessage {
                from_name: "Tag fixture".into(),
                source_id: uuid::Uuid::from_u128(4),
                owner_id: world.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: command.into(),
            }));
            world.refresh_rlva_privacy();
        };
        let mut settings = crate::settings::Settings {
            name_tag_distance: 128.0,
            ..Default::default()
        };
        let all = frame(&world, &settings);
        let friends: HashSet<_> = all.iter().copied().filter(|id| world.social.is_friend(id)).collect();
        assert!(all.contains(&world.agent_id) && !friends.is_empty() && all.len() > friends.len() + 1);
        world.rlva_configure(true);
        restrict(&mut world, "@shownearby=n");
        assert!(world.rlva.has("shownearby"));
        assert_eq!(frame(&world, &settings), all, "@shownearby hides no name tag");
        settings.show_other_name_tags = false;
        let mut kept = friends.clone();
        kept.insert(world.agent_id);
        assert_eq!(frame(&world, &settings), kept);
        restrict(&mut world, "@shownames=n");
        assert_eq!(
            frame(&world, &settings),
            HashSet::from([world.agent_id]),
            "a hidden name is not shown as a friend's"
        );
        settings.show_other_name_tags = true;
        assert_eq!(frame(&world, &settings), all);
        restrict(&mut world, "@shownametags=n");
        assert_eq!(frame(&world, &settings), HashSet::from([world.agent_id]));
    }

    /// LLVOAvatar::idleUpdateNameTag's `visible_chat`: a resident who
    /// speaks shows their tag, raised above the bubble, with the name tags
    /// off, expired or out of their distance; up to 45 m only.
    #[test]
    fn a_bubble_shows_its_tag_whatever_the_name_tag_settings_and_raises_it() {
        use crate::world::bubble_chat::{BubbleChat, Utterance, Voice};
        use std::collections::HashSet;
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::tags::events()) {
            world.apply(event);
        }
        let scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = super::super::icons::Icons::default();
        let proj = Projector {
            view_proj: Mat4::from_scale(Vec3::splat(1.0 / 512.0)),
            width: 1600.0,
            height: 900.0,
            ppp: 1.0,
        };
        let eye = Vec3::new(128.0, 128.0, 5.0);
        let empty = HashMap::new();
        let pictures = HashMap::new();
        let too_complex = HashSet::new();
        let now = Instant::now();
        let distance = |id: &uuid::Uuid| {
            let idx = world.objects.index_of_uuid(id).expect("avatar");
            Scene::object_transform(&world, idx, now, 0).expect("placed").0.distance(eye)
        };
        for classic in [false, true] {
            let mut visibility = NameTagVisibility::default();
            let mut plates = super::super::nameplate::Plates::default();
            let mut voice_tags = super::super::voice_tag::VoiceTags::default();
            let mut frame = |settings: &crate::settings::Settings, chat: Option<&BubbleChat>, time| {
                let mut hits = Vec::new();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        time: Some(time),
                        ..Default::default()
                    },
                    |ui| {
                        hits = draw(
                            ui.ctx(),
                            &p,
                            &icons,
                            &world,
                            &scene,
                            &proj,
                            eye,
                            true,
                            AvatarTags::Shown,
                            settings,
                            &mut visibility,
                            &empty,
                            &settings.audio,
                            &mut voice_tags,
                            None,
                            None,
                            (!classic).then_some(PlateFrame {
                                plates: &mut plates,
                                pictures: &pictures,
                                too_complex: &too_complex,
                                demo_too_complex: None,
                                own_typing: false,
                            }),
                            chat.map(|chat| crate::ui::chat_bubbles::Frame {
                                chat,
                                typing: false,
                                own_typing: false,
                                opacity: 0.5,
                                now,
                            }),
                            None,
                        );
                    },
                );
                output.textures_delta.clear();
                hits.into_iter().map(|tag| (tag.id, tag.rect)).collect::<HashMap<_, _>>()
            };
            // the tags measured where their avatars put them: none slides
            // away from the others (`nameplate::declutter`)
            let mut settings = crate::settings::Settings {
                name_tag_distance: 128.0,
                name_tag_declutter: false,
                ..Default::default()
            };
            let all = frame(&settings, None, 0.0);
            let mut chat = BubbleChat::default();
            for id in all.keys() {
                chat.add(
                    *id,
                    Utterance {
                        text: "Hello".into(),
                        from: "Someone".into(),
                        voice: Voice::Normal,
                        said: now,
                    },
                );
            }
            let near: HashSet<_> = all.keys().copied().filter(|id| distance(id) < 45.0).collect();
            assert!(!near.is_empty() && near.len() < all.len(), "fixture: near and far residents");
            // the tags rise above their bubbles
            let raised = frame(&settings, Some(&chat), 1.0);
            for id in &near {
                assert!(raised[id].bottom() < all[id].bottom() - 10.0, "classic={classic}");
            }
            // the name tags off, then near enough only, then expired
            settings.show_own_name_tag = false;
            settings.show_friend_name_tags = false;
            settings.show_other_name_tags = false;
            assert!(frame(&settings, None, 2.0).is_empty());
            let shown: HashSet<_> = frame(&settings, Some(&chat), 3.0).into_keys().collect();
            assert_eq!(shown, near, "classic={classic}");
            settings = crate::settings::Settings {
                name_tag_distance: 1.0,
                temporary_name_tags: true,
                name_tag_declutter: false,
                ..Default::default()
            };
            let shown: HashSet<_> = frame(&settings, Some(&chat), 30.0).into_keys().collect();
            assert_eq!(shown, near, "classic={classic}");
        }
    }

    #[test]
    fn pending_ui_zoom_keeps_world_text_and_avatar_anchors_at_the_same_physical_pixels() {
        let mut old_drift: f32 = 0.0;
        for native in [1.0, 1.5, 2.0] {
            let ctx = egui::Context::default();
            let size = [1920.0, 1080.0];
            // Separate avatar root/height, plus text off-center on both sides.
            let root = Vec3::new(0.4, -0.2, 0.0);
            let head = Vec3::new(0.7, 0.6, 0.0);
            for zoom in [1.0, 1.01, 1.384, 1.39, 1.0, 0.75, 2.0, 1.0] {
                let previous_ppp = ctx.pixels_per_point();
                ctx.set_zoom_factor(zoom);
                let mut raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(size[0], size[1]) / previous_ppp)),
                    ..Default::default()
                };
                raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(native);
                let mut output = ctx.run_ui(raw, |ui| {
                    let proj = Projector::for_ui(ui.ctx(), Mat4::IDENTITY, size);
                    let ppp = ui.ctx().pixels_per_point();
                    assert!((ppp - native * zoom).abs() < 0.00001);
                    let physical = proj.project_name_tag(root, head).expect("visible avatar") * ppp;
                    assert!(physical.distance(Pos2::new(1344.0, 216.0)) < 0.001);
                    for (point, expected) in [
                        (Vec3::new(-0.6, 0.3, 0.0), Pos2::new(384.0, 378.0)),
                        (Vec3::new(0.8, -0.5, 0.0), Pos2::new(1728.0, 810.0)),
                    ] {
                        let physical = proj.project(point).expect("visible floating text").0 * ppp;
                        assert!(
                            physical.distance(expected) < 0.001,
                            "world text stays anchored at {native} DPI / {zoom} zoom"
                        );
                        let old = Projector { ppp: previous_ppp, ..proj };
                        old_drift = old_drift.max((old.project(point).expect("visible point").0 * ppp).distance(expected));
                    }
                });
                output.textures_delta.clear();
            }
        }
        assert!(old_drift > 10.0, "the pre-pass scale reproduces the reported jump");
    }

    #[test]
    fn name_tags_stay_centred_on_the_root_from_both_sides_and_at_any_height() {
        let root = Vec3::new(0.0, 0.8, 1.0);
        let mut old_offset: f32 = 0.0;
        for side in [-1.0, 1.0] {
            for distance in [3.0, 6.0, 12.0] {
                let eye = Vec3::new(side * distance, 0.0, 2.2);
                let view = glam::camera::rh::view::look_to_mat4(eye, Vec3::new(0.0, 0.0, 1.2) - eye, Vec3::Z);
                let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1);
                for ppp in [1.0, 1.5, 2.0] {
                    let proj = Projector {
                        view_proj: projection * view,
                        width: 1280.0,
                        height: 800.0,
                        ppp,
                    };
                    let root_screen = proj.project(root).expect("visible root").0;
                    for height in [0.5, 1.05, 1.6] {
                        let anchor = root + Vec3::Z * height;
                        let elevated = proj.project(anchor).expect("visible height").0;
                        let tag = proj.project_name_tag(root, anchor).expect("visible tag");
                        assert!((tag.x - root_screen.x).abs() < 1e-4);
                        assert_eq!(tag.y, elevated.y);
                        old_offset = old_offset.max((elevated.x - root_screen.x).abs());
                    }
                }
            }
        }
        assert!(old_offset > 10.0, "the old projection must reproduce a visible horizontal drift");
    }

    #[test]
    fn name_tag_visibility_uses_the_combined_screen_position() {
        let proj = Projector {
            view_proj: Mat4::IDENTITY,
            width: 1280.0,
            height: 800.0,
            ppp: 1.5,
        };
        // The root may be below the view while the label above it is visible.
        let root = Vec3::new(0.5, -2.0, 0.0);
        let anchor = Vec3::new(2.0, 0.5, 0.0);
        assert!(proj.project(root).is_none());
        assert!(proj.project(anchor).is_none());
        assert!(proj.project_name_tag(root, anchor).is_some());
        assert!(proj.project_name_tag(Vec3::new(2.0, 0.0, 0.0), anchor).is_none());
        assert!(proj.project_name_tag(root, Vec3::new(0.0, 2.0, 0.0)).is_none());

        let perspective = Projector {
            view_proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.6, 0.1),
            ..proj
        };
        assert!(perspective.project_name_tag(Vec3::Z, -Vec3::Z).is_none());
        assert!(perspective.project_name_tag(-Vec3::Z, Vec3::Z).is_none());
    }

    #[test]
    fn a_name_tag_stands_in_front_of_its_anchor_but_never_past_the_camera() {
        let eye = Vec3::new(0.0, 0.0, 2.0);
        let head = Vec3::new(10.0, 0.0, 2.0);
        assert!(tag_point(head, eye).distance(Vec3::new(10.0 - TAG_PULL, 0.0, 2.0)) < 1e-5);
        // the camera against the avatar: half way at most
        let near = Vec3::new(0.4, 0.0, 2.0);
        assert!(tag_point(near, eye).distance(Vec3::new(0.2, 0.0, 2.0)) < 1e-5);
        assert_eq!(tag_point(eye, eye), eye);
        // on the line of sight: the tag stays where it is on screen
        let up = Vec3::new(6.0, 3.0, 9.0);
        let pulled = tag_point(up, eye);
        assert!((pulled - eye).normalize().distance((up - eye).normalize()) < 1e-5);
    }

    #[test]
    fn the_floating_text_background_follows_the_legacy_contrast_and_opacity() {
        use crate::settings::{FloatingTextBackground as Bg, Settings};
        let white = [255, 255, 255, 255];
        let dark = [30, 30, 90, 255];
        let mut s = Settings::default();
        assert_eq!(floating_text_background(&s, true, 1.0, white), None, "off by default");
        s.floating_text_background = Bg::Hovered;
        assert_eq!(floating_text_background(&s, false, 1.0, white), None);
        assert_eq!(floating_text_background(&s, true, 1.0, white), Some(Color32::from_black_alpha(191)));
        s.floating_text_background = Bg::All;
        assert_eq!(
            floating_text_background(&s, false, 0.5, white),
            Some(Color32::from_black_alpha(96)),
            "faded with its text"
        );
        assert_eq!(
            floating_text_background(&s, true, 0.5, white),
            Some(Color32::from_black_alpha(255)),
            "the highlighted one is opaque"
        );
        // luminance 0.4 or less: white behind
        assert_eq!(floating_text_background(&s, false, 1.0, dark), Some(Color32::from_white_alpha(191)));
        s.floating_text_background_opacity = 0.0;
        assert_eq!(floating_text_background(&s, false, 1.0, white), Some(Color32::from_black_alpha(0)));
    }
}

#[cfg(test)]
#[path = "hud/privacy_tests.rs"]
mod privacy_tests;

#[cfg(test)]
#[path = "hud/object_bubble_tests.rs"]
mod object_bubble_tests;
