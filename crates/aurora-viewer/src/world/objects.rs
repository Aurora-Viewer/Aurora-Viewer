// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lldrawable.cpp, newview/lldrawable.h, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llviewerobjectlist.cpp,
//   newview/llviewerobjectlist.h, newview/llviewertextureanim.cpp,
//   newview/llviewertextureanim.h, newview/llvoavatar.cpp,
//   newview/llvoavatar.h, newview/llvovolume.cpp, newview/llvovolume.h,
//   newview/pipeline.cpp, llmath/xform.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, accented objects on the map)
//   newview/llviewerregion.cpp
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llprimitive/object_flags.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Object store: every prim, mesh and avatar known to the viewer.

use super::edit_echo::{SentEdits, Transform};
use super::motion::{self, Correction, ScaleCorrection};
use crate::fast_hash::FastMap;
use aurora_net::RegionHandle;
use aurora_net::build::TransformUpdate;
use aurora_net::objects::{ObjectUpdate, ParticleUpdate, TerseUpdate, TextureAnim};
use aurora_prim::{ExtraParams, TextureEntry, VolumeParams};
use aurora_render::tex_anim::{TexAnimParams, TexXform, clock_counter, frame_from_counter};
use glam::{Quat, Vec3, Vec4};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObjKey {
    pub region: RegionHandle,
    pub local_id: u32,
}

/// Local id of our avatar between the removal of the region it was in and
/// the first update from the one it arrived in (`ObjectStore::carry`). No
/// simulator is expected to give it to an object.
pub const CARRIED_LOCAL_ID: u32 = u32::MAX;

/// Private namespace for render-only Blender attachments, never a grid handle.
pub const PREVIEW_REGION: RegionHandle = u64::MAX;

/// Parent chains longer than this are cut: a guard against malformed or
/// cyclic data, not a real linkset depth (a linkset is flat).
pub const MAX_PARENT_DEPTH: u8 = 16;

/// Every texture entry of a prim in a `blinn_phong_faces` mask.
#[cfg(test)]
const ALL_TES: u64 = (1u64 << aurora_prim::te::MAX_TES) - 1;

#[cfg(test)]
mod identity_tests;
mod local_appearance;
pub use local_appearance::{LocalAppearance, LocalTextureSlot};
mod local_duplicates;

/// GPU-side state owned by the scene; kept here so it moves with the object.
#[derive(Debug, Default)]
#[allow(dead_code)] // geometry keys kept for diagnostics
pub struct RenderState {
    /// Client-only local mesh preview; server volume/scale remain authoritative.
    pub local_volume: Option<Box<VolumeParams>>,
    pub local_scale: Option<Vec3>,
    /// Natural dimensions of a centered static assembly fitted uniformly to
    /// this prim. Re-evaluated against damped size, never sent to the simulator.
    pub local_fit: Option<Vec3>,
    /// None applies to all faces, Some(face) overrides that face only.
    pub local_appearance: HashMap<Option<u8>, LocalAppearance>,
    /// A local mesh preview's own look, per face (a local material each,
    /// `Entry::local_mesh_materials`), under any local appearance dropped
    /// on the prim.
    pub local_mesh_materials: Option<std::sync::Arc<[Option<Uuid>]>>,
    /// Temporary material-inspector display mode, one bit per face (no
    /// simulator state changes). The Blinn-Phong tab hides only the faces it
    /// edits, so the PBR faces of the same prim keep rendering (#4467).
    pub blinn_phong_faces: u64,
    /// A floating root drawn riding the wind's sea (scene/water_ride.rs):
    /// placed every frame while it does, as what moves by itself.
    pub rides_water: bool,
    /// Geometry cache key currently bound (and its LOD).
    pub geom: Option<crate::scene::GeomKey>,
    /// Geometry requested but not ready yet.
    pub pending_geom: Option<crate::scene::GeomKey>,
    /// One record slot per face.
    pub records: Vec<u32>,
    /// Texture handles held by this object (for refcounting).
    pub textures: Vec<Uuid>,
    pub needs_records: bool,
    /// Only the Ignore Object bit of existing draw records needs an update.
    pub click_pick_dirty: bool,
    pub lod: u8,
    pub last_lod_check: u32,
    /// World bounds (render space): center, radius.
    pub center: Vec3,
    pub radius: f32,
    pub visible: bool,
}

/// Clock of an object's texture animation (LLViewerTextureAnim mTimer /
/// mLastTime): its raw frame counter at time `t` is
/// `phase + (t - start) * rate`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TexAnimClock {
    pub start: Instant,
    pub phase: f32,
}

impl TexAnimClock {
    /// Clock after an update carrying a texture animation block
    /// (LLVOVolume::processUpdateMessage, LLViewerTextureAnim::animateTextures):
    /// a new animation starts now; an existing non-smooth one restarts (its
    /// timer is reset on every such update, even unchanged: a known SL
    /// behaviour, e.g. llSetText restarts frame animations); a smooth one
    /// carries on from its accumulated counter, which an animation that is
    /// off keeps at 0.
    pub fn after_update(old: Option<(&TextureAnim, &TexAnimClock)>, new: &TextureAnim, now: Instant) -> TexAnimClock {
        let accumulated = match old {
            Some((a, c)) if a.mode & TextureAnim::ON != 0 => {
                let rate = if a.rate.is_finite() { a.rate } else { 0.0 };
                c.phase + now.saturating_duration_since(c.start).as_secs_f32() * rate
            }
            _ => 0.0,
        };
        TexAnimClock {
            start: now,
            phase: if new.mode & TextureAnim::SMOOTH != 0 && accumulated.is_finite() {
                accumulated
            } else {
                0.0
            },
        }
    }
}

/// Parameters of a texture animation, without its face.
pub fn tex_anim_params(a: &TextureAnim) -> TexAnimParams {
    TexAnimParams {
        mode: a.mode,
        size_x: a.size_x,
        size_y: a.size_y,
        start: a.start,
        length: a.length,
        rate: a.rate,
    }
    .sanitized()
}

/// Whether the animation shows one still frame (on, at rate 0): it is part
/// of the texture entry ([`Object::bake_still_frame`]), not drawn as an
/// animation.
pub fn is_still_frame(a: &TextureAnim) -> bool {
    let p = tex_anim_params(a);
    p.is_on() && p.rate == 0.0
}

/// Whether two still frames are the same one. Unless the animation is
/// smooth, a grid of 0 is read as sent from a compressed update and as 1 from
/// a full one (`TextureAnim::parse_message`): that alone does not make a new
/// frame.
pub fn same_still_frame(a: &TextureAnim, b: &TextureAnim) -> bool {
    let grid = |a: &TextureAnim| {
        let mut p = tex_anim_params(a);
        if a.mode & TextureAnim::SMOOTH == 0 {
            p.size_x = p.size_x.max(1);
            p.size_y = p.size_y.max(1);
        }
        p
    };
    is_still_frame(a) && is_still_frame(b) && a.face == b.face && grid(a) == grid(b)
}

/// The still frame of an object kept out of the world (derender.rs), whose
/// texture entry is kept as it was drawn.
#[derive(Debug, Clone)]
pub struct StillFrame {
    pub anim: TextureAnim,
    clock: TexAnimClock,
    /// `Object::still_over`.
    pub over: Option<Arc<TextureEntry>>,
}

impl StillFrame {
    /// One a later texture entry has replaced.
    pub fn replaced(anim: TextureAnim) -> StillFrame {
        StillFrame {
            anim,
            clock: TexAnimClock::after_update(None, &anim, Instant::now()),
            over: None,
        }
    }
}

/// A root an avatar sits on: the pose drawn at the last frame, and whether
/// it is damped there or drawn where its reports send it (settled, or
/// still: a seat at rest costs nothing a frame).
#[derive(Debug, Clone, Copy)]
struct Seat {
    drawn: (Vec3, Quat),
    damping: bool,
}

#[derive(Debug)]
pub struct Object {
    pub key: ObjKey,
    pub full_id: Uuid,
    /// Read from the object cache, and not sent by the region since
    /// (`NetEvent::SavedObjects`): the region has named its local id and CRC
    /// and no more.
    pub saved: bool,
    pub parent_id: u32,
    /// Region of the parent's key: this object's own, except after its
    /// parent moved to another region and until its own update comes from
    /// there (LLViewerObject::setRegion takes the children along).
    pub parent_region: RegionHandle,
    pub pcode: u8,
    pub state: u8,
    pub click_action: u8,
    /// Prim physical material (LL_MCODE_*); 7 = light, drawn fullbright.
    pub prim_material: u8,
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    pub velocity: Vec3,
    pub acceleration: Vec3,
    pub angular_velocity: Vec3,
    /// Simulator contact plane in region coordinates (zero means no contact).
    /// Keep it through updates without that block, as LLVOAvatar::mFootPlane.
    pub foot_plane: Option<Vec4>,
    /// Clock of its region when the simulator last reported its motion
    /// (`ObjectStore::motion_time`); NaN until the store has stamped it.
    motion_time: f64,
    /// Client-side turn accumulated before the last motion report. The
    /// simulator's base angle remains in `rotation` for edits and reports.
    angular_rotation: Quat,
    /// The last report put it elsewhere than where it was drawn: the gap
    /// fades instead of showing at once (motion.rs).
    correction: Option<Correction>,
    /// Rendered scale; authoritative network scale stays in scale.
    scale_correction: Option<ScaleCorrection>,
    /// A root an avatar sits on (`ObjectStore::damp_seats`).
    seat: Option<Seat>,
    /// Full updates carry parentage; terse motion packets do not confirm it.
    pub full_update_serial: u64,
    pub volume: VolumeParams,
    pub te: Option<Arc<TextureEntry>>,
    pub extra: ExtraParams,
    pub name_values: String,
    /// Name from the latest object properties, reduced to the hair-physics opt-in.
    pub named_hair: Option<bool>,
    /// Worn root whose links reuse Bento joints for their own animation.
    pub named_pelvic: bool,
    /// Classification of the worn linkset's root from ObjectProperties.
    pub(crate) jewelry: JewelryKind,
    pub text: String,
    pub text_color: [u8; 4],
    pub tex_anim: Option<TextureAnim>,
    pub tex_anim_clock: TexAnimClock,
    /// The texture entry as received, when `te` holds the still frame of
    /// `tex_anim` over it (`bake_still_frame`). None once another one has
    /// come from the simulator.
    still_over: Option<Arc<TextureEntry>>,
    /// When we asked the region for this object again
    /// (`ObjectStore::asked_again`), or it named the object unchanged
    /// (`NetEvent::ObjectsUnchanged`): the next full update says nothing new
    /// by itself.
    asked_again: Option<Instant>,
    pub update_flags: u32,
    pub owner_id: Uuid,
    /// The owner an AttachedSound packet named for this object's sound, kept
    /// apart from `owner_id`: it tells whose sound it is and nothing else
    /// (not who may edit the object, nor whose prompts it sends). Read it
    /// through [`Object::sound_owner`].
    pub packet_sound_owner: Uuid,
    pub tree_species: Option<u8>,
    pub render: RenderState,
    /// Shape / texture changed since last scene sync.
    pub shape_dirty: bool,
    pub material_dirty: bool,
    /// Particle system change not yet seen by the scene (Set or Clear).
    pub particle_update: Option<ParticleUpdate>,
    /// `PSBlock` bytes of its particle system, as last set: the simulator
    /// only sends them once, and an object back from a parked region
    /// (`ObjectStore::restore`) hands them to the scene again.
    pub particles: Option<Vec<u8>>,
    /// Attached sound of the last update, and whether the sound manager has
    /// not seen it yet (every update re-applies it, as LL does).
    pub sound: aurora_net::objects::AttachedSound,
    pub sound_update: bool,
    /// When the current sound was asked for by its last AttachedSound
    /// packet: full updates re-sending the snapshot leave it unchanged,
    /// so a deferred restore of a one-shot can tell a stale request
    /// from a fresh one, while a repeated packet (a second honk) does
    /// restamp it.
    pub sound_asked: Option<Instant>,
    /// MediaURL of the last update: "x-mv:<version>/<agent>" for media on
    /// a prim (the media data is fetched when the version grows).
    pub media_url: String,
}

/// DrawRecord.hair.w also reserves 1 for animation-only accessories.
/// Only explicit product names opt in. A hand or ear slot on its own
/// tells us very little about what is actually worn.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(u32)]
pub(crate) enum JewelryKind {
    #[default]
    None = 0,
    Earrings = 2,
    Necklace = 3,
    Bracelet = 4,
}

impl JewelryKind {
    pub(crate) fn from_name(name: &str) -> Self {
        let mut previous = "";
        let mut kind = Self::None;
        for part in name.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()) {
            if part.eq_ignore_ascii_case("hud") {
                return Self::None;
            }
            let word = |tag: &str| part.eq_ignore_ascii_case(tag);
            let pair = |a: &str, b: &str| previous.eq_ignore_ascii_case(a) && word(b);
            let next = if ["earring", "earrings", "eardrop", "eardrops"].into_iter().any(word)
                || pair("ear", "ring")
                || pair("ear", "rings")
                || pair("ear", "hoops")
            {
                Self::Earrings
            } else if ["necklace", "necklaces", "pendant", "pendants", "choker", "chokers"]
                .into_iter()
                .any(word)
                || pair("neck", "chain")
                || pair("neck", "chains")
            {
                Self::Necklace
            } else if ["bracelet", "bracelets", "bangle", "bangles", "wristband", "wristbands"]
                .into_iter()
                .any(word)
                || pair("wrist", "cuff")
                || pair("wrist", "cuffs")
                || pair("wrist", "band")
            {
                Self::Bracelet
            } else {
                previous = part;
                continue;
            };
            // A combined set has no reliable per-piece identity.
            if kind != Self::None && kind != next {
                return Self::None;
            }
            kind = next;
            previous = part;
        }
        kind
    }
}

/// A few products reuse the ear rig across several separately named
/// links. Match the specific root name, never a creator or an avatar.
pub(crate) fn is_pelvic_attachment_name(name: &str) -> bool {
    let mut previous = ["", ""];
    for word in name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()) {
        if word.eq_ignore_ascii_case("bits") && previous[1].eq_ignore_ascii_case("dragon") && previous[0].eq_ignore_ascii_case("obsidian") {
            return true;
        }
        previous = [previous[1], word];
    }
    false
}

pub(crate) fn is_hair_attachment_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    const SUBSTRING_TAGS: &[&[u8]] = &[
        b"hair",
        b"truth",
        b"stealthic",
        b"doux",
        b"wings-",
        b"wings_",
        b"magika",
        b"wasabi",
        b"sintiklia",
        b"elikatira",
        b"ponytail",
        b"pigtail",
        b"twintail",
    ];
    if SUBSTRING_TAGS
        .iter()
        .any(|tag| bytes.windows(tag.len()).any(|word| word.eq_ignore_ascii_case(tag)))
    {
        return true;
    }
    const TOKEN_TAGS: &[&[u8]] = &[b"kuni", b"monso", b"dura", b"exile", b"faga", b"bangs", b"wig"];
    TOKEN_TAGS.iter().any(|tag| {
        bytes.windows(tag.len()).enumerate().any(|(i, word)| {
            if !word.eq_ignore_ascii_case(tag) {
                return false;
            }
            let left_ok = i == 0 || !bytes[i - 1].is_ascii_alphabetic();
            let right_ok = i + tag.len() == bytes.len() || !bytes[i + tag.len()].is_ascii_alphabetic();
            left_ok && right_ok
        })
    })
}

impl Object {
    pub fn is_client_preview(&self) -> bool {
        self.key.region == PREVIEW_REGION
    }
    pub fn is_editable_preview(&self) -> bool {
        self.is_client_preview() && self.update_flags & crate::ui::context::flags::OBJECT_MOVE != 0
    }
    pub fn local_appearance(&self, face: usize) -> Option<LocalAppearance> {
        self.render
            .local_appearance
            .get(&Some(face as u8))
            .or_else(|| self.render.local_appearance.get(&None))
            .copied()
    }
    pub fn visual_texture_face(&self, face: usize) -> aurora_prim::te::TextureFace {
        let mut value = self.te.as_ref().map(|te| *te.face(face)).unwrap_or_default();
        if let Some(id) = self.local_texture(face, LocalTextureSlot::Diffuse) {
            value.texture = id;
        }
        value
    }
    /// Whether the material inspector shows this face in Blinn-Phong. The
    /// bits follow the faces the tab edits, so a Blinn-Phong face of a mixed
    /// prim no longer hides the prim's PBR faces (#4467).
    pub fn is_blinn_phong_preview(&self, face: usize) -> bool {
        face < u64::BITS as usize && self.render.blinn_phong_faces & (1u64 << face) != 0
    }

    /// A local mesh preview's own material on `face`, under no local
    /// appearance dropped on it.
    fn local_mesh_material(&self, face: usize) -> Option<Uuid> {
        self.render.local_volume.as_ref()?;
        self.render
            .local_mesh_materials
            .as_ref()
            .and_then(|m| m.get(face).copied().flatten())
    }

    /// Whether the simulator's material override of `face` is drawn: not
    /// over a local look (a dropped surface, or a local mesh preview's own
    /// material), which is ours alone.
    pub fn takes_simulator_override(&self, face: usize) -> bool {
        self.local_appearance(face).and_then(LocalAppearance::surface).is_none() && self.local_mesh_material(face).is_none()
    }

    pub fn visual_material(&self, face: usize) -> Option<Uuid> {
        if self.is_blinn_phong_preview(face) {
            return None;
        }
        match self.local_appearance(face).and_then(LocalAppearance::surface) {
            Some(LocalAppearance::Texture(_)) => None,
            Some(LocalAppearance::Material(id)) => Some(id),
            Some(LocalAppearance::Channels(_)) => None,
            None if let Some(id) = self.local_mesh_material(face) => Some(id),
            None => self
                .extra
                .render_materials
                .iter()
                .find(|(f, _)| *f as usize == face)
                .map(|(_, id)| *id)
                .filter(|id| !id.is_nil()),
        }
    }
    pub fn local_texture(&self, face: usize, slot: LocalTextureSlot) -> Option<Uuid> {
        self.local_appearance(face).and_then(|appearance| appearance.texture(slot))
    }

    pub fn visual_light_image(&self) -> Option<aurora_prim::extra::LightImageParams> {
        if let Some(texture) = self.local_texture(0, LocalTextureSlot::Light) {
            Some(aurora_prim::extra::LightImageParams {
                texture,
                ..self.extra.light_image.unwrap_or(crate::build::edits::LIGHT_IMAGE_DEFAULT)
            })
        } else {
            self.extra.light_image
        }
    }
    #[inline]
    pub fn visual_volume(&self) -> VolumeParams {
        self.render.local_volume.as_deref().copied().unwrap_or(self.volume)
    }
    /// Network dimensions with render damping, without local mesh overrides.
    pub(super) fn damped_scale(&self) -> Vec3 {
        self.scale_correction
            .filter(|c| c.matches(self.scale))
            .map_or(self.scale, |c| c.drawn)
    }
    pub(super) fn damped_scale_at(&self, now: Instant) -> Vec3 {
        self.scale_correction.map_or(self.scale, |c| c.sample(self.scale, now))
    }
    #[inline]
    pub fn visual_scale(&self) -> Vec3 {
        self.local_preview_scale(self.damped_scale())
    }
    /// Sample position and size at the same scene/picking instant. The
    /// cached value in visual_scale is for frame scheduling and coarse bounds.
    pub fn visual_scale_at(&self, now: Instant) -> Vec3 {
        self.local_preview_scale(self.damped_scale_at(now))
    }
    pub(crate) fn local_preview_scale(&self, anchor: Vec3) -> Vec3 {
        if let Some(size) = self.render.local_fit {
            size * (anchor / size).min_element()
        } else {
            self.render.local_scale.unwrap_or(anchor)
        }
    }
    /// Whether the volume has the flexible path, as LLVOVolume::isFlexible
    /// (indra/newview/llvovolume.cpp) and isFlexibleFast classify it. This is
    /// also the build-tool and ARC classification, including sculpt paths.
    pub fn has_flexible_path(&self) -> bool {
        self.pcode == aurora_prim::params::LL_PCODE_VOLUME && self.volume.path.curve_type == aurora_prim::params::LL_PCODE_PATH_FLEXIBLE
    }

    /// Whether Aurora simulates this object as a flexi. Meshes and sculpts
    /// keep their own geometry even when their volume path is flexible.
    pub fn is_flexible(&self) -> bool {
        self.has_flexible_path() && !self.volume.is_sculpt() && !self.visual_volume().is_mesh()
    }

    pub fn from_update(region: RegionHandle, u: ObjectUpdate) -> Object {
        let mut object = Object {
            key: ObjKey {
                region,
                local_id: u.local_id,
            },
            full_id: u.full_id,
            saved: false,
            parent_id: u.parent_id,
            parent_region: region,
            pcode: u.pcode,
            state: u.state,
            click_action: u.click_action,
            prim_material: u.material,
            position: u.position,
            rotation: u.rotation,
            scale: u.scale,
            velocity: u.velocity,
            acceleration: u.acceleration,
            angular_velocity: u.angular_velocity,
            foot_plane: u.foot_plane,
            motion_time: f64::NAN,
            angular_rotation: Quat::IDENTITY,
            correction: None,
            scale_correction: None,
            seat: None,
            full_update_serial: 1,
            volume: u.volume,
            te: u.texture_entry,
            extra: u.extra,
            name_values: u.name_values,
            named_hair: None,
            named_pelvic: false,
            jewelry: JewelryKind::None,
            text: u.text,
            text_color: u.text_color,
            tex_anim: u.texture_anim,
            tex_anim_clock: TexAnimClock {
                start: Instant::now(),
                phase: 0.0,
            },
            still_over: None,
            asked_again: None,
            update_flags: u.update_flags,
            owner_id: u.owner_id,
            packet_sound_owner: Uuid::nil(),
            tree_species: u.tree_species,
            render: RenderState {
                needs_records: true,
                ..Default::default()
            },
            shape_dirty: true,
            material_dirty: true,
            particles: match &u.particles {
                ParticleUpdate::Set(bytes) => Some(bytes.clone()),
                _ => None,
            },
            particle_update: match u.particles {
                ParticleUpdate::Keep => None,
                p => Some(p),
            },
            sound: u.sound,
            sound_update: true,
            sound_asked: Some(Instant::now()),
            media_url: u.media_url,
        };
        object.bake_still_frame();
        object
    }

    /// Apply a full update; flags what changed.
    /// Key of its parent (None for a root).
    pub fn parent_key(&self) -> Option<ObjKey> {
        (self.parent_id != 0).then_some(ObjKey {
            region: self.parent_region,
            local_id: self.parent_id,
        })
    }

    /// Only Ignore Object is part of the GPU face records.
    pub fn set_click_action(&mut self, action: u8) {
        let ignore = crate::interaction::code::IGNORE;
        if (self.click_action == ignore) != (action == ignore) {
            self.render.click_pick_dirty = true;
        }
        self.click_action = action;
    }

    pub fn apply_full(&mut self, mut u: ObjectUpdate) {
        // Like LLViewerObject::processUpdateMessage
        // (indra/newview/llviewerobject.cpp), retain an existing flexi
        // parameter entry when a later full update omits it while the path
        // remains flexible. A genuinely changed path or identity does not
        // carry the old entry forward.
        if (u.full_id.is_nil() || u.full_id == self.full_id)
            && self.has_flexible_path()
            && u.pcode == aurora_prim::params::LL_PCODE_VOLUME
            && u.volume.path.curve_type == aurora_prim::params::LL_PCODE_PATH_FLEXIBLE
            && u.extra.flexible.is_none()
        {
            u.extra.flexible = self.extra.flexible;
        }
        if !u.full_id.is_nil() && self.full_id != u.full_id {
            self.named_hair = None;
            self.named_pelvic = false;
            self.jewelry = JewelryKind::None;
            self.name_values.clear();
            self.render.local_volume = None;
            self.render.local_scale = None;
            self.render.local_fit = None;
            self.render.local_mesh_materials = None;
            self.render.local_appearance.clear();
            self.render.blinn_phong_faces = 0;
            self.foot_plane = None;
        }
        self.full_update_serial = self.full_update_serial.wrapping_add(1);
        // the region's answer to our own question (an object of the cache
        // confirmed, one asked for again) puts back a still frame it shows,
        // unless the texture was changed meanwhile (its script, an edit); so
        // does an object it only named, which Firestorm leaves as it is
        // (LLViewerRegion::probeCache, ACTIVE)
        let answer = std::mem::take(&mut self.saved) | self.asked_again.take().is_some();
        let keep_still = answer && self.still_over.is_some() && self.still_over == u.texture_entry;
        match &u.particles {
            ParticleUpdate::Keep => {}
            p => {
                self.particles = match p {
                    ParticleUpdate::Set(bytes) => Some(bytes.clone()),
                    _ => None,
                };
                self.particle_update = Some(p.clone());
            }
        }
        if u.sound.id != self.sound.id || u.sound.flags != self.sound.flags {
            self.sound_asked = Some(Instant::now());
        }
        self.sound = u.sound;
        self.sound_update = true;
        self.media_url = u.media_url.clone();
        if u.volume != self.volume || u.pcode != self.pcode {
            self.shape_dirty = true;
        }
        let te_changed = match (&self.te, &u.texture_entry) {
            (Some(a), Some(b)) => a != b,
            (None, None) => false,
            _ => true,
        };
        if te_changed || u.extra != self.extra || u.material != self.prim_material {
            self.material_dirty = true;
        }
        self.prim_material = u.material;
        if u.extra.sculpt != self.extra.sculpt {
            self.shape_dirty = true;
        }
        self.full_id = u.full_id;
        self.parent_id = u.parent_id;
        self.pcode = u.pcode;
        self.state = u.state;
        self.set_click_action(u.click_action);
        self.position = u.position;
        self.rotation = u.rotation;
        self.scale = u.scale;
        self.velocity = u.velocity;
        self.acceleration = u.acceleration;
        self.angular_velocity = u.angular_velocity;
        if let Some(plane) = u.foot_plane {
            self.foot_plane = Some(plane);
        }
        self.volume = u.volume;
        if u.texture_entry.is_some() {
            self.te = u.texture_entry;
            self.still_over = None;
        }
        self.extra = u.extra;
        // Follow LLViewerObject::processUpdateMessage:
        // if (nv_size > 0) setNameValueList(...) (indra/newview/llviewerobject.cpp).
        // Empty NameValues in an update do not clear existing NameValues.
        if !u.name_values.is_empty() {
            self.name_values = u.name_values;
        }
        self.text = u.text;
        self.text_color = u.text_color;
        let old_anim = self.tex_anim;
        if self.set_tex_anim(u.texture_anim, Instant::now()) {
            self.material_dirty = true;
        }
        // only a new still frame goes over the texture entry just received:
        // sent again unchanged, it leaves the script's own offsets alone
        // (LLViewerTextureAnim::animateTextures, mLastFrame). Not so for an
        // answer to a request of ours (hover tip, menu, "Reload avatar"),
        // which those viewers do not send: it must not take the frame away.
        if let Some(new) = &self.tex_anim
            && (keep_still || !old_anim.is_some_and(|old| same_still_frame(&old, new)))
        {
            self.bake_still_frame();
        }
        self.update_flags = u.update_flags;
        self.owner_id = u.owner_id;
        // (this update's sound replaced the packet's)
        self.packet_sound_owner = Uuid::nil();
        self.tree_species = u.tree_species;
        self.render.needs_records = true;
    }

    /// Whose sound this object's sound is, for the sound checks only: the
    /// object's owner, else the one its AttachedSound packet named.
    pub fn sound_owner(&self) -> Uuid {
        if self.owner_id.is_nil() {
            self.packet_sound_owner
        } else {
            self.owner_id
        }
    }

    /// Write the frame of a rate-0 texture animation into the texture entry,
    /// as LLVOVolume::animateTextures does once (setTEOffset, setTEScale,
    /// setTERotation; the Second Life viewer and Firestorm alike,
    /// indra/newview/llvovolume.cpp). The next texture entry the simulator
    /// sends replaces it: a script that moves the texture itself, over an
    /// animation left on at rate 0, shows its own offsets (#6157, #3405).
    ///
    /// Two differences. Those viewers compare the frame number alone, and
    /// skip a new still frame that has the number of the last one shown; here
    /// any change of the animation shows its frame. And their mode bit for
    /// ON is also the one that says the offsets are animated (TRANSLATE), so
    /// a ROTATE or SCALE at rate 0 clears the offsets of the texture entry;
    /// here it keeps them, as a moving one does.
    fn bake_still_frame(&mut self) {
        let Some(a) = self.tex_anim.filter(is_still_frame) else { return };
        let Some(te) = &mut self.te else { return };
        self.still_over = Some(te.clone());
        let p = tex_anim_params(&a);
        let counter = clock_counter(&p, 0, 0.0, self.tex_anim_clock.phase);
        // -1 (ALL_SIDES): every face; a face the object lacks: none
        let only = usize::try_from(a.face).ok();
        for (fi, face) in Arc::make_mut(te).faces.iter_mut().enumerate() {
            if only.is_some_and(|f| f != fi) {
                continue;
            }
            let x = frame_from_counter(
                &p,
                counter,
                &TexXform {
                    rot: face.rotation,
                    scale: [face.scale_s, face.scale_t],
                    offset: [face.offset_s, face.offset_t],
                },
            );
            face.rotation = x.rot;
            [face.scale_s, face.scale_t] = x.scale;
            [face.offset_s, face.offset_t] = x.offset;
        }
        self.material_dirty = true;
    }

    /// The texture animation a client-side copy of the object takes: not a
    /// still frame, which would go over the copied texture entry again.
    pub fn copied_tex_anim(&self) -> Option<TextureAnim> {
        self.tex_anim.filter(|a| !is_still_frame(a))
    }

    /// The other animations: the still frame, for an object that comes back
    /// (`ObjectStore::restore_still_frame`).
    pub fn still_frame(&self) -> Option<StillFrame> {
        self.tex_anim.filter(is_still_frame).map(|anim| StillFrame {
            anim,
            clock: self.tex_anim_clock,
            over: self.still_over.clone(),
        })
    }

    /// Texture animation of a full update (None: the block is absent, the
    /// animation is removed). True when the face records must be rebuilt:
    /// the animation or its clock changed visibly.
    pub fn set_tex_anim(&mut self, new: Option<TextureAnim>, now: Instant) -> bool {
        let Some(new) = new else {
            return self.tex_anim.take().is_some();
        };
        let old = self.tex_anim;
        self.tex_anim_clock = TexAnimClock::after_update(old.as_ref().map(|a| (a, &self.tex_anim_clock)), &new, now);
        self.tex_anim = Some(new);
        let on = new.mode & TextureAnim::ON != 0;
        // an unchanged smooth animation keeps its time origin (its phase moved
        // with the start); a non-smooth one restarted
        old != Some(new) || (on && new.mode & TextureAnim::SMOOTH == 0)
    }

    /// Apply a terse update (through `ObjectStore::apply_terse`, which also
    /// stamps the motion).
    fn apply_terse(&mut self, t: &TerseUpdate) {
        self.state = t.state;
        self.position = t.position;
        self.rotation = t.rotation;
        self.velocity = t.velocity;
        self.acceleration = t.acceleration;
        self.angular_velocity = t.angular_velocity;
        if let Some(plane) = t.foot_plane {
            self.foot_plane = Some(plane);
        }
        if t.texture_entry.is_some() {
            self.still_over = None;
        }
        if let Some(te) = &t.texture_entry
            && self.te.as_ref() != Some(te)
        {
            self.te = Some(te.clone());
            self.material_dirty = true;
        }
        self.render.needs_records = true;
    }

    pub fn is_avatar(&self) -> bool {
        self.pcode == aurora_prim::params::LL_PCODE_LEGACY_AVATAR
    }

    pub fn is_tree(&self) -> bool {
        matches!(self.pcode, 0xFF | 0x6F | 0x5F)
    }

    pub fn attachment_point(&self) -> u8 {
        ((self.state & 0xF0) >> 4) | ((self.state & 0x0F) << 4)
    }

    pub fn display_name(&self) -> Option<String> {
        let mut first = None;
        let mut last = None;
        for line in self.name_values.lines() {
            let mut it = line.splitn(5, ' ');
            let k = it.next().unwrap_or("");
            let v = it.nth(3).map(|s| s.trim().to_owned());
            match k {
                "FirstName" => first = v,
                "LastName" => last = v,
                _ => {}
            }
        }
        let f = first?;
        Some(match last.as_deref() {
            Some("Resident") | None | Some("") => f,
            Some(l) => format!("{f} {l}"),
        })
    }

    /// Inventory item an attachment was worn from ("AttachItemID" name-value).
    pub fn attachment_item_id(&self) -> Option<Uuid> {
        self.name_values.lines().find_map(|line| {
            let mut it = line.splitn(5, ' ');
            (it.next() == Some("AttachItemID"))
                .then(|| it.nth(3))
                .flatten()
                .and_then(|v| Uuid::parse_str(v.trim()).ok())
        })
    }

    pub fn group_title(&self) -> Option<String> {
        for line in self.name_values.lines() {
            let mut it = line.splitn(5, ' ');
            if it.next() == Some("Title") {
                return it.nth(3).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
            }
        }
        None
    }

    /// Update the avatar's worn group title in its `name_values`
    /// (e.g. after receiving `NetEvent::ActiveGroup`).
    pub fn set_group_title(&mut self, title: Option<&str>) {
        let mut lines: Vec<&str> = self.name_values.lines().filter(|l| !l.starts_with("Title ")).collect();
        let new_line = title.filter(|t| !t.trim().is_empty()).map(|t| format!("Title STRING RW SV {t}"));
        if let Some(ref l) = new_line {
            lines.push(l);
        }
        self.name_values = lines.join("\n");
        if !self.name_values.is_empty() {
            self.name_values.push('\n');
        }
    }

    /// Local position and rotation drawn at `now`, `motion_time` being the
    /// clock of its region (`ObjectStore::motion_time`): where its last
    /// report sends it (motion.rs), and what is left of the gap that report
    /// opened with where it was drawn; a seat, where its damping has it.
    pub fn predicted(&self, now: Instant, motion_time: f64) -> (Vec3, Quat) {
        match self.seat {
            Some(Seat { drawn, damping: true }) => drawn,
            _ => self.undamped(now, motion_time),
        }
    }

    /// `predicted` without the damping of a seat.
    fn undamped(&self, now: Instant, motion_time: f64) -> (Vec3, Quat) {
        let pose = self.reported_pose(motion_time);
        match &self.correction {
            Some(c) if c.leads_to(self.position, self.rotation) => c.apply(pose, now),
            _ => pose,
        }
    }

    /// Where its last report sends it at `motion_time`, nothing smoothed.
    fn reported_pose(&self, motion_time: f64) -> (Vec3, Quat) {
        if self.extrapolates() && self.motion_time.is_finite() {
            motion::extrapolate(&self.reported(), motion_time - self.motion_time)
        } else {
            (self.position, self.rotation)
        }
    }

    fn reported(&self) -> motion::Reported {
        let (velocity, acceleration) = self.linear_motion();
        motion::Reported {
            position: self.position,
            rotation: self.angular_rotation * self.rotation,
            velocity,
            acceleration,
            angular_velocity: self.spin(),
        }
    }

    /// The angular velocity the object turns with between updates. An
    /// avatar does not turn by it: LLVOAvatar::idleUpdate (llvoavatar.cpp,
    /// originally LGPL 2.1) puts back the rotation of another avatar after
    /// LLViewerObject::idleUpdate, "leave out the angular update part", and
    /// our own avatar's facing comes from the agent. OpenSim leaves the yaw
    /// rate of its flying roll in an avatar's updates after it lands
    /// (ScenePresence.m_AngularVelocity), which spun the avatar for good.
    fn spin(&self) -> Vec3 {
        if self.is_avatar() { Vec3::ZERO } else { self.angular_velocity }
    }

    /// LLVOVolume::isAttachment: a prim worn by an avatar (trees, grass and
    /// avatars use the state for something else).
    pub fn is_attachment(&self) -> bool {
        self.pcode == aurora_prim::params::LL_PCODE_VOLUME && self.state != 0
    }

    /// Whether a map may draw the object: a prim of the world that is ours,
    /// large, or of a kind the map's options accent. The test of
    /// LLViewerObject::setScale that fills LLViewerObjectList::mMapObjects
    /// (indra/newview/llviewerobject.cpp), without the options: Firestorm
    /// reads FSNetMapPhysical, FSNetMapScripted and FSNetMapTempOnRez there,
    /// so a prim only joins its map at its next resize once one is turned
    /// on; here the map applies them itself, at once.
    pub fn on_map(&self) -> bool {
        self.pcode == aurora_prim::params::LL_PCODE_VOLUME
            && !self.is_attachment()
            && (self.update_flags & MAP_FLAGS != 0 || self.scale.length_squared() > MAP_MIN_SIZE * MAP_MIN_SIZE)
    }

    /// Whether a prim of [`Self::on_map`] is there for its kind only:
    /// someone's small scripted, physical or temporary prim, which a map
    /// draws when the option of that kind is on.
    fn on_map_for_its_kind(&self) -> bool {
        self.update_flags & crate::ui::context::flags::OBJECT_YOU_OWNER == 0 && self.scale.length_squared() <= MAP_MIN_SIZE * MAP_MIN_SIZE
    }

    /// Whether the prim is large enough to be drawn as a part of someone's
    /// large object ([`ObjectStore::map_part`]).
    fn is_map_part(&self) -> bool {
        self.is_world_prim() && self.scale.length_squared() > MAP_PART_MIN_SIZE * MAP_PART_MIN_SIZE
    }

    /// A prim of the world: not an avatar, a tree or grass, nor worn.
    fn is_world_prim(&self) -> bool {
        self.pcode == aurora_prim::params::LL_PCODE_VOLUME && !self.is_attachment()
    }

    /// What a map draws of the object, as one number: where it is, how it
    /// is turned, its size, its shape, its link, and the flags of its owner
    /// and kind. An update that changes none of them (a hover text, a
    /// colour, a texture) changes nothing on a map.
    fn map_signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let placed = self
            .position
            .to_array()
            .into_iter()
            .chain(self.rotation.to_array())
            .chain(self.scale.to_array());
        for v in placed {
            v.to_bits().hash(&mut h);
        }
        (self.update_flags & MAP_LOOK_FLAGS, self.parent_id, self.state).hash(&mut h);
        let (profile, path) = (self.volume.profile.curve_type, self.volume.path.curve_type);
        (profile, path, self.volume.sculpt.is_some(), self.extra.sculpt.is_some()).hash(&mut h);
        h.finish()
    }

    /// Velocity and acceleration the object moves with. An attachment only
    /// spins (LLViewerObject::idleUpdate returns before
    /// interpolateLinearMotion): a velocity in the update of a worn prim
    /// would carry it away from its point, in the point's frame, until the
    /// next update.
    fn linear_motion(&self) -> (Vec3, Vec3) {
        if self.is_attachment() {
            (Vec3::ZERO, Vec3::ZERO)
        } else {
            (self.velocity, self.acceleration)
        }
    }

    /// The simulator reported a motion the object follows (velocity,
    /// acceleration or spin).
    pub fn extrapolates(&self) -> bool {
        let (velocity, acceleration) = self.linear_motion();
        velocity != Vec3::ZERO || acceleration != Vec3::ZERO || self.spin() != Vec3::ZERO
    }

    /// Whether `predicted` changes from a frame to the next: a reported
    /// motion, a correction still fading (`ObjectStore::expire_corrections`
    /// ends it) or a seat still damped.
    pub fn has_motion(&self) -> bool {
        self.extrapolates()
            || self.correction.is_some()
            || self.scale_correction.is_some_and(|c| c.matches(self.scale))
            || self.seat_damping()
    }

    fn seat_damping(&self) -> bool {
        self.seat.is_some_and(|s| s.damping)
    }

    /// Put back the values of our own edit over a report of an earlier one
    /// (edit_echo.rs), or show the simulator's once the wait ends.
    fn keep_sent(&mut self, t: Transform) {
        if let Some(p) = t.position {
            self.position = p;
        }
        if let Some(r) = t.rotation {
            self.rotation = r;
        }
        if let Some(s) = t.scale {
            self.scale = s;
        }
        self.render.needs_records = true;
    }

    /// Port of LLViewerObject::processUpdateMessage / applyAngularVelocity
    /// (indra/newview/llviewerobject.cpp, originally LGPL 2.1): a repeated
    /// base angle retains the accumulated llTargetOmega turn. Nonphysical
    /// speed changes retain it too; physical speed changes start anew.
    fn retained_angular_rotation(&self, motion_time: f64, rotation: Quat, angular_velocity: Vec3, flags: u32) -> Quat {
        if self.is_avatar()
            || self.rotation != rotation
            || angular_velocity == Vec3::ZERO
            || (flags & crate::build::edits::FLAGS_USE_PHYSICS != 0 && self.angular_velocity != angular_velocity)
        {
            return Quat::IDENTITY;
        }
        // Exclude any visual damping: it must never become part of the
        // permanent spin phase. Rotation here is in the parent's frame.
        (self.reported_pose(motion_time).1 * self.rotation.inverse()).normalize()
    }

    /// LLViewerObject::updateDrawable checks velocity only when adding a
    /// drawable to ON_MOVE_LIST. Later reports change its target without
    /// cancelling an active glide, including when a scripted move becomes
    /// a physical fall. A moving object not already on that list still snaps
    /// (#2328). Seats have their own forced per-frame damping.
    fn stamp_motion(&mut self, motion_time: f64, visual_time: f64, now: Instant, drawn: Option<(Vec3, Quat)>, continuing: bool) -> bool {
        self.motion_time = motion_time;
        let target = self.reported_pose(visual_time);
        let fresh = !continuing || self.correction.is_none_or(|c| c.drawable.is_some() && c.fresh);
        self.correction = if self.seat_damping() {
            None
        } else if self.is_avatar() {
            drawn.and_then(|drawn| Correction::toward(drawn, target, (self.position, self.rotation), now))
        } else if self.pcode == aurora_prim::params::LL_PCODE_VOLUME && (self.velocity == Vec3::ZERO || continuing) {
            drawn
                .filter(|drawn| continuing || *drawn != target || self.scale_correction.is_some())
                .map(|drawn| Correction::drawable(drawn, (self.position, self.rotation), now, fresh))
        } else {
            None
        };
        self.correction.is_some()
    }

    fn continuing_damping(&self, now: Instant) -> bool {
        self.correction
            .is_some_and(|c| c.active(now) && c.leads_to(self.position, self.rotation))
    }
}

/// The flags of the object update (llprimitive/object_flags.h) a map draws
/// a prim for whatever its size: ours, scripted, physical, temporary.
const MAP_FLAGS: u32 = crate::ui::context::flags::OBJECT_YOU_OWNER
    | crate::ui::context::flags::SCRIPTED
    | crate::build::edits::FLAGS_USE_PHYSICS
    | crate::build::edits::FLAGS_TEMPORARY_ON_REZ;
/// The flags a map reads to paint a prim: those, its group and phantom.
const MAP_LOOK_FLAGS: u32 = MAP_FLAGS | crate::ui::context::flags::OBJECT_GROUP_OWNED | crate::build::edits::FLAGS_PHANTOM;
/// A prim of someone else is on the maps past this size, the length of its
/// scale (LLViewerObject::setScale).
pub const MAP_MIN_SIZE: f32 = 7.5;
/// The parts of someone's object that passes `MAP_MIN_SIZE` with all its
/// prims are on the maps past this size (`ObjectStore::map_part`): a wall,
/// a floor, a table, not a door handle.
const MAP_PART_MIN_SIZE: f32 = 1.5;

/// A terse report can move a linkset, change its attachment point and
/// replace its textures. Neither it nor the end of transform damping
/// can change a skeleton's membership or skin.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    SameSkeleton,
    General,
}

/// Object indices noted once each until taken: a change feed.
#[derive(Default)]
struct ChangeFeed {
    list: Vec<usize>,
    mark: Vec<Option<Change>>,
}

impl ChangeFeed {
    fn note(&mut self, idx: usize) {
        self.note_as(idx, Change::General);
    }

    fn note_as(&mut self, idx: usize, change: Change) {
        if self.mark.len() <= idx {
            self.mark.resize(idx + 1, None);
        }
        if self.mark[idx].is_none() {
            self.list.push(idx);
        }
        // A later motion update must not hide an earlier full update.
        if self.mark[idx] != Some(Change::General) {
            self.mark[idx] = Some(change);
        }
    }

    fn take(&mut self, out: &mut Vec<usize>) {
        for &i in &self.list {
            self.mark[i] = None;
        }
        out.append(&mut self.list);
    }
}

/// Slab of objects with lookup maps.
///
/// Changes go through `upsert` and `get_mut`, which note the object for the
/// scene sync (`take_touched`): the sync visits the changed objects instead
/// of every object each frame. Code changing sync state (flags, motion,
/// links) through `slots` directly is only seen by the periodic LOD pass.
///
/// The media manager runs after the sync has taken those changes, so it has
/// its own feed (`take_media_changes`): the same objects, plus the slots of
/// removed objects.
///
/// A new object that is not an avatar is also marked as an arrival
/// (`is_arrival`) until the scene has synced it once (`settle`): the sync
/// tells the objects it never saw from the changed ones without reading
/// each of them, when they arrive by thousands.
///
/// The interface labels few of the objects (name tags of the avatars, hover
/// text of the prims, dots of the maps): `avatars` and `texted` list them,
/// kept from a third feed, so that no window walks every object each frame.
///
/// A full update may carry a particle system or an attached sound for their
/// managers (`particle_update`, `sound_update`): two more feeds list those
/// objects (`take_particle_changes`, `take_sound_changes`).
#[derive(Default)]
pub struct ObjectStore {
    local_duplicates: local_duplicates::LocalDuplicates,
    pub slots: Vec<Option<Object>>,
    free: Vec<usize>,
    by_key: FastMap<ObjKey, usize>,
    by_uuid: FastMap<Uuid, usize>,
    /// Every avatar seen this session, in an update or a coarse location,
    /// with the legacy name its update gave (empty when none). A J3 / L3
    /// line can still name them after they left the region and the name
    /// cache forgot them (#5837); kept until logout.
    seen_avatars: HashMap<Uuid, String>,
    seen_revision: u64,
    /// Local BP display choices for this region visit; not saved in caches.
    blinn_phong_previews: HashSet<Uuid>,
    /// parent key -> child indices
    children: FastMap<ObjKey, Vec<usize>>,
    count: usize,
    /// Insertions through full updates, and among them non-avatar roots.
    /// Count here, not from packet totals (which include retransmissions)
    /// or the size of the store (which also reflects departures).
    additions: [u64; 2],
    /// Removed objects whose GPU resources must be released by the scene.
    pub graveyard: Vec<Object>,
    /// Their slot indices, in removal order (a slot may be reused since).
    pub removed_slots: Vec<usize>,
    /// What the simulator killed (KillObject) since the scene last took
    /// them, not what left with a region: each an object and what hung
    /// from it, its slots before the removal (the rez effect's derez).
    pub killed: Vec<Vec<usize>>,
    /// Keys changed without the object being removed (`take_rekeyed`).
    rekeyed: Vec<(ObjKey, ObjKey)>,
    /// Local ids taken from the object that had them (`displace`).
    displaced: u32,
    /// Parent loops cut (`break_parent_loop`), for its log.
    loops_cut: u32,
    /// Objects changed since the scene last took them, each once.
    touched: ChangeFeed,
    /// By slot: a new object the scene has not synced yet.
    arrival: Vec<bool>,
    /// Objects changed, added or removed since the media manager last took
    /// them (a slot may hold another object since, or none).
    media_changes: ChangeFeed,
    /// The same, since `refresh_labelled`.
    label_changes: ChangeFeed,
    /// Objects whose `particle_update` / `sound_update` waits for its
    /// manager (a slot may hold another object since, or none).
    particle_changes: ChangeFeed,
    sound_changes: ChangeFeed,
    /// Slots of the avatars, and of the other objects with a hover text
    /// (llSetText), as of the last `refresh_labelled`.
    avatar_slots: BTreeSet<usize>,
    texted_slots: BTreeSet<usize>,
    /// Slots of the prims a map may draw (`Object::on_map`, `map_part`), as
    /// of the last `refresh_labelled`.
    mapped_slots: BTreeSet<usize>,
    /// Roots of the objects that pass `MAP_MIN_SIZE` with all their prims
    /// (`spans_large`), and the roots to check again at the next refresh.
    large_objects: HashSet<usize>,
    map_roots: Vec<usize>,
    /// What a map last drew of each of them and of the roots they hang
    /// from (`Object::map_signature`), and whether the prim is there for
    /// its kind only.
    mapped_seen: HashMap<usize, (u64, bool)>,
    /// Counts of the changes a map shows (`mapped_revision`): among the
    /// prims it always draws, and among those it draws for their kind.
    mapped_changes: u64,
    kind_changes: u64,
    /// Clock of each region, in simulator seconds (motion.rs): what the
    /// objects of the region extrapolate along. Advanced by the world.
    motion_clocks: HashMap<RegionHandle, f64>,
    /// When the clocks were last advanced, and the rate each region ran at:
    /// what a report received since then is stamped from (`report_clock`).
    motion_tick: Option<Instant>,
    motion_rates: HashMap<RegionHandle, f32>,
    /// Slots whose object has a correction fading (`expire_corrections`).
    correcting: Vec<usize>,
    /// Slots of the roots avatars sat on at the last frame (`damp_seats`).
    seats: Vec<usize>,
    /// The photo mode's frozen world (`hold_poses`): where the objects that
    /// move are kept drawn.
    held: Option<HeldPoses>,
    /// Our transform edits waiting for the report that answers them: the
    /// reports of earlier sends do not show (edit_echo.rs).
    sent_edits: SentEdits,
}

/// The world frozen at an instant (issue #1154; LLPipeline::updateMove
/// returns at once under FreezeTime, indra/newview/pipeline.cpp, originally
/// LGPL 2.1): the objects keep the place they were drawn at, whatever the
/// simulator reports meanwhile. Reports are still applied, so the world
/// is current again as soon as it thaws.
struct HeldPoses {
    at: Instant,
    /// By UUID: the region may give an object another number meanwhile, and
    /// its old number to another one.
    poses: HashMap<Uuid, HeldPose>,
    /// The objects we move ourselves meanwhile (the photo mode's Edit): they
    /// show where we put them, each time, and are held no more.
    ours: HashSet<Uuid>,
}

/// An object's place when the world froze, in its parent's coordinates.
#[derive(Debug, Clone, Copy)]
struct HeldPose {
    /// The region its coordinates are of.
    region: RegionHandle,
    /// The parent it was drawn in: seated or unseated since, the pose
    /// means nothing in the new frame and the object goes where it is.
    parent_id: u32,
    /// Its UUID, when it is known: the region may number it again.
    parent: Option<Uuid>,
    pose: (Vec3, Quat),
}

impl ObjectStore {
    /// At exit: lets go of every object without freeing it, as the system
    /// takes the memory back when the process ends. Freeing tens of
    /// thousands of objects one block at a time took up to half a minute
    /// after a long session (memory Windows had moved out to disk is read
    /// back to be freed), with the window no longer answering (#2894,
    /// #3612). Objects save nothing when dropped.
    pub(crate) fn leak_at_exit(&mut self) {
        std::mem::forget(std::mem::take(&mut self.slots));
        std::mem::forget(std::mem::take(&mut self.graveyard));
        std::mem::forget(std::mem::take(&mut self.by_key));
        std::mem::forget(std::mem::take(&mut self.by_uuid));
        std::mem::forget(std::mem::take(&mut self.children));
        self.free.clear();
        self.removed_slots.clear();
        self.count = 0;
    }

    /// The whole prim in Blinn-Phong (the tests' shorthand; the Texture tab
    /// uses `set_blinn_phong_faces` with the faces it edits).
    #[cfg(test)]
    pub fn set_blinn_phong_preview(&mut self, idx: usize, preview: bool) {
        self.set_blinn_phong_faces(idx, ALL_TES, preview);
    }

    /// Show or hide the given faces (one bit per face) in Blinn-Phong for
    /// the material inspector. The other faces keep their own choice: the
    /// tab acts on the selected faces alone (#4467).
    pub fn set_blinn_phong_faces(&mut self, idx: usize, faces: u64, preview: bool) {
        let Some(o) = self.get(idx) else { return };
        let next = if preview {
            o.render.blinn_phong_faces | faces
        } else {
            o.render.blinn_phong_faces & !faces
        };
        if next == o.render.blinn_phong_faces {
            return;
        }
        let id = o.full_id;
        if next == 0 {
            self.blinn_phong_previews.remove(&id);
        } else {
            self.blinn_phong_previews.insert(id);
        }
        if let Some(o) = self.get_mut(idx) {
            o.render.blinn_phong_faces = next;
            o.material_dirty = true;
        }
    }

    /// End the region visit without scanning every world object. UUIDs follow
    /// simulator renumbering; removed/parked objects discard their choice too.
    pub fn clear_material_previews(&mut self) {
        for id in std::mem::take(&mut self.blinn_phong_previews) {
            if let Some(idx) = self.index_of_uuid(&id)
                && let Some(o) = self.get_mut(idx)
            {
                o.render.blinn_phong_faces = 0;
                o.material_dirty = true;
            }
        }
    }

    /// Clock of a region, for `Object::predicted`.
    pub fn motion_time(&self, region: RegionHandle) -> f64 {
        self.motion_clocks.get(&region).copied().unwrap_or(0.0)
    }

    /// Let the clock of a region run for `seconds` of simulator time.
    pub fn advance_motion(&mut self, region: RegionHandle, seconds: f64) {
        if seconds > 0.0 {
            *self.motion_clocks.entry(region).or_insert(0.0) += seconds;
        }
    }

    /// The clocks were advanced up to `now`, `region`'s at `rate`.
    pub fn note_motion_tick(&mut self, now: Instant, region: RegionHandle, rate: f32) {
        self.motion_tick = Some(now);
        self.motion_rates.insert(region, rate);
    }

    /// The clock of a region at the moment a report was received: a report
    /// describes the object when the datagram was read, not when the main
    /// thread got to it (item 6 of the network audit). Without a time, or
    /// before the clocks ever ran, the clock as it is.
    pub fn report_clock(&self, region: RegionHandle, received: Option<Instant>) -> f64 {
        let clock = self.motion_time(region);
        let (Some(received), Some(tick)) = (received, self.motion_tick) else {
            return clock;
        };
        let rate = f64::from(self.motion_rates.get(&region).copied().unwrap_or(1.0));
        let offset = if received >= tick {
            received.duration_since(tick).as_secs_f64()
        } else {
            -tick.duration_since(received).as_secs_f64()
        };
        clock + rate * offset
    }

    /// Where an object is drawn at `now`, in its parent's (or its region's)
    /// coordinates.
    pub fn predicted(&self, o: &Object, now: Instant) -> (Vec3, Quat) {
        self.held_pose(o)
            .unwrap_or_else(|| o.predicted(now, self.motion_time(o.key.region)))
    }

    /// Freeze the objects at `at` (the photo mode's frozen world): those
    /// that move now are kept where they are drawn, the others as soon as a
    /// report would move them; `extra` adds poses known elsewhere (our own
    /// avatar, which the agent places). HUDs are the interface and go on.
    pub fn hold_poses(&mut self, at: Instant, extra: impl IntoIterator<Item = (ObjKey, (Vec3, Quat))>) {
        let mut poses = HashMap::new();
        for (idx, o) in self.iter() {
            if o.has_motion() && !self.worn_on_hud(idx) {
                let pose = o.predicted(at, self.motion_time(o.key.region));
                poses.insert(
                    o.full_id,
                    HeldPose {
                        region: o.key.region,
                        parent_id: o.parent_id,
                        parent: self.parent_uuid(o),
                        pose,
                    },
                );
            }
        }
        for (key, pose) in extra {
            if let Some(o) = self.index_of(&key).and_then(|idx| self.get(idx)) {
                let held = HeldPose {
                    region: key.region,
                    parent_id: o.parent_id,
                    parent: self.parent_uuid(o),
                    pose,
                };
                poses.insert(o.full_id, held);
            }
        }
        log::info!("world frozen: {} moving objects held", poses.len());
        self.held = Some(HeldPoses {
            at,
            poses,
            ours: HashSet::new(),
        });
    }

    /// Thaw the world: every object held is drawn where it is now (the
    /// Legacy Viewer's drawables move to their objects at once).
    pub fn release_poses(&mut self) {
        let Some(held) = self.held.take() else {
            return;
        };
        for id in held.poses.keys() {
            if let Some(&idx) = self.by_uuid.get(id) {
                if let Some(o) = self.get_mut_untracked(idx)
                    && o.correction.is_some_and(|c| c.drawable.is_some())
                {
                    o.correction = None;
                    o.scale_correction = None;
                }
                self.touch(idx);
            }
        }
        log::info!("world thawed: {} objects released", held.poses.len());
    }

    /// The photo mode holds the world still (`hold_poses`).
    pub fn holds_poses(&self) -> bool {
        self.held.is_some()
    }

    /// The place `o` is held at while the world is frozen.
    pub fn held_pose(&self, o: &Object) -> Option<(Vec3, Quat)> {
        let held = self.held.as_ref()?.poses.get(&o.full_id)?;
        let same_parent = match held.parent {
            Some(id) => self.parent_uuid(o) == Some(id),
            None => held.parent_id == o.parent_id,
        };
        (held.region == o.key.region && same_parent).then_some(held.pose)
    }

    fn parent_uuid(&self, o: &Object) -> Option<Uuid> {
        self.parent_of(o).and_then(|idx| self.get(idx)).map(|o| o.full_id)
    }

    /// A report is about to change `idx` while the world is frozen: the
    /// place it was drawn at is kept first.
    fn hold_before_report(&mut self, idx: usize) {
        let Some(at) = self.held.as_ref().map(|h| h.at) else {
            return;
        };
        let Some(o) = self.get(idx) else {
            return;
        };
        let id = o.full_id;
        // (one that crossed a border is held again, in its new coordinates)
        let held_here = |h: &HeldPoses| h.poses.get(&id).is_some_and(|p| p.region == o.key.region);
        if self.held.as_ref().is_some_and(|h| held_here(h) || h.ours.contains(&id)) || self.worn_on_hud(idx) {
            return;
        }
        let pose = HeldPose {
            region: o.key.region,
            parent_id: o.parent_id,
            parent: self.parent_uuid(o),
            pose: o.predicted(at, self.motion_time(o.key.region)),
        };
        if let Some(held) = &mut self.held {
            held.poses.insert(id, pose);
        }
    }

    /// The build tools gave `idx` a new place, from the first step of a drag
    /// on: a frozen world shows it there, with nothing left to fade of an
    /// earlier report.
    pub fn show_local_edit(&mut self, idx: usize) {
        if self.held.is_none() {
            return;
        }
        if let Some(o) = self.get_mut(idx) {
            o.correction = None;
            o.scale_correction = None;
        }
        self.let_go(idx);
    }

    /// The build tools gave `idx` a new place in its parent, to follow what
    /// they do to its root: where a frozen world holds it, still.
    pub fn hold_at(&mut self, idx: usize, position: Vec3, rotation: Option<Quat>) {
        let id = self.get(idx).map(|o| o.full_id);
        if let (Some(held), Some(id)) = (&mut self.held, id)
            && let Some(held) = held.poses.get_mut(&id)
        {
            held.pose = (position, rotation.unwrap_or(held.pose.1));
        }
    }

    /// We move `idx` ourselves: a frozen world shows it from now on.
    fn let_go(&mut self, idx: usize) {
        if self.held.is_none() {
            return;
        }
        let id = self.get(idx).map(|o| o.full_id);
        if let (Some(held), Some(id)) = (&mut self.held, id) {
            held.poses.remove(&id);
            held.ours.insert(id);
        }
    }

    /// `let_go`, its linked prims too.
    fn let_go_family(&mut self, idx: usize) {
        if self.held.is_none() {
            return;
        }
        self.let_go(idx);
        let key = self.get(idx).map(|o| o.key);
        for c in key.and_then(|key| self.children.get(&key)).cloned().unwrap_or_default() {
            self.let_go(c);
        }
    }

    /// We undid or redid an edit of these: a frozen world shows it.
    pub fn note_undone(&mut self, region: RegionHandle, ids: &[Uuid]) {
        for id in ids {
            let here = |idx: &usize| self.get(*idx).is_some_and(|o| o.key.region == region);
            if let Some(idx) = self.index_of_uuid(id).filter(here) {
                self.let_go_family(idx);
            }
        }
    }

    /// Our transform edits sent to `region` (MultipleObjectUpdate): their
    /// values wait for the report that answers them (edit_echo.rs). The
    /// prims of a stretched linkset are moved and scaled by the simulator
    /// too: the values the build tools gave them locally wait as well.
    pub fn note_sent_transforms(&mut self, region: RegionHandle, updates: &[TransformUpdate], now: Instant) {
        for u in updates {
            let key = ObjKey {
                region,
                local_id: u.local_id,
            };
            let sent = Transform {
                position: u.position,
                rotation: u.rotation,
                scale: u.scale,
            };
            self.sent_edits.note(key, sent, now);
            if let Some(idx) = self.index_of(&key) {
                if u.linked && u.scale.is_none() {
                    self.let_go(idx);
                } else {
                    // (stretched, or the root moved alone: its prims are given
                    // new places in it)
                    self.let_go_family(idx);
                }
            }
            if !(u.linked && u.scale.is_some()) {
                continue;
            }
            let children = self.children.get(&key).cloned().unwrap_or_default();
            for c in children {
                let Some(o) = self.get(c) else { continue };
                let child = Transform {
                    position: Some(o.position),
                    rotation: None,
                    scale: Some(o.scale),
                };
                self.sent_edits.note(o.key, child, now);
            }
        }
    }

    /// End the waits of our transform edits that got no answer: the
    /// simulator refused or limited them, its last report shows now.
    pub fn expire_sent_edits(&mut self, now: Instant) {
        for (key, late) in self.sent_edits.expire(now) {
            let Some(&idx) = self.by_key.get(&key) else { continue };
            if let Some(o) = self.get_mut(idx) {
                o.keep_sent(late);
            }
        }
    }

    /// End the corrections that have faded: the objects that do not move
    /// otherwise are still again, at the place of their last report, and
    /// the scene places them once more. A prim of a worn linkset was placed
    /// by the sync while it faded; nothing else would put it back on its
    /// anchor, and it would stay in the world behind its walking wearer.
    pub fn expire_corrections(&mut self, now: Instant) {
        if self.correcting.is_empty() {
            return;
        }
        let mut listed = std::mem::take(&mut self.correcting);
        listed.retain(|&idx| {
            let Some(o) = self.slots.get_mut(idx).and_then(Option::as_mut) else {
                return false;
            };
            let pose_active = o.correction.as_ref().is_some_and(|c| c.active(now));
            let pose_ended = o.correction.is_some() && !pose_active;
            if pose_ended {
                o.correction = None;
            }
            let scale_active = o.scale_correction.as_mut().is_some_and(|c| c.advance(o.scale, now));
            let scale_ended = o.scale_correction.is_some() && !scale_active;
            if scale_ended {
                o.scale_correction = None;
            }
            if pose_ended || scale_ended {
                o.render.needs_records = true;
                self.touched.note_as(idx, Change::SameSkeleton);
            }
            pose_active || scale_active
        });
        self.correcting = listed;
    }

    /// One LLDrawable::updateXform step for each ordinary volume on the move
    /// list. Position, rotation and scale share the stopping test. Network
    /// receipt instants remain exclusively the origin of extrapolation.
    pub fn damp_drawables(&mut self, dt: f32, selected: impl Fn(&ObjKey) -> bool, view: impl Fn(usize) -> Option<motion::DampingView>) {
        let k = motion::drawable_interpolant(dt);
        for n in 0..self.correcting.len() {
            let idx = self.correcting[n];
            let Some(o) = self.get(idx) else { continue };
            let Some(correction) = o.correction.filter(|c| c.drawable.is_some()) else {
                continue;
            };
            let is_selected = selected(&o.key)
                || self
                    .parent_of(o)
                    .and_then(|p| self.get(p))
                    .is_some_and(|parent| selected(&parent.key));
            let matches = correction.leads_to(o.position, o.rotation) && o.scale_correction.is_none_or(|c| c.matches(o.scale));
            let target = o.reported_pose(self.motion_time(o.key.region));
            let drawn = correction.drawable.expect("drawable correction");
            let scale = o.scale_correction.map_or(o.scale, |c| c.drawn);
            let visible = view(idx).unwrap_or(motion::DampingView {
                distance_squared: 1.0,
                visible: false,
            });
            let ((position, rotation, scale), active) = if !matches || (correction.fresh && is_selected) {
                ((target.0, target.1, o.scale), false)
            } else {
                motion::drawable_step(
                    (drawn.0, drawn.1, scale),
                    (target.0, target.1, o.scale),
                    k,
                    visible,
                    o.spin() != Vec3::ZERO,
                    o.parent_id != 0,
                )
            };
            let Some(o) = self.get_mut_untracked(idx) else { continue };
            if super::object_motion_trace::contains(idx) {
                log::info!(
                    "object motion trace: step slot={idx} dt={dt:.6} k={k:.6} fresh={} selected={is_selected} matches={matches} visible={} distance2={:.6} before_gap={:?} after_gap={:?} active={active}",
                    correction.fresh,
                    visible.visible,
                    visible.distance_squared,
                    (drawn.0 - target.0).to_array(),
                    (position - target.0).to_array(),
                );
            }
            if active {
                if let Some(c) = &mut o.correction {
                    c.drawable = Some((position, rotation));
                    c.fresh = false;
                }
                if let Some(c) = &mut o.scale_correction {
                    c.drawn = scale;
                }
            } else {
                o.correction = None;
                o.scale_correction = None;
                o.render.needs_records = true;
                self.touched.note_as(idx, Change::SameSkeleton);
            }
        }
    }

    /// Fixtures that inspect a settled rendered transform must run a render
    /// step; advancing a wall-clock sample alone no longer moves drawables.
    #[cfg(test)]
    pub fn settle_drawables(&mut self) {
        self.damp_drawables(
            1.0,
            |_| false,
            |_| {
                Some(motion::DampingView {
                    distance_squared: 4.0,
                    visible: true,
                })
            },
        );
    }

    /// One frame of the damping of the roots avatars sit on (motion::damp),
    /// `dt` seconds after the previous one. LLVOAvatar::idleUpdate damps the
    /// root of each seated avatar's linkset every frame, moving or not,
    /// except a root `selected` in the build tools, drawn where it is. A
    /// root its last rider left fades on from where it was drawn.
    pub fn damp_seats(&mut self, now: Instant, dt: f32, selected: impl Fn(&ObjKey) -> bool) {
        let mut ridden = Vec::new();
        for (_, avatar) in self.avatars() {
            if avatar.parent_id != 0
                && let Some(root) = self.seat_root(avatar)
                && !ridden.contains(&root)
            {
                ridden.push(root);
            }
        }
        let mut seats = std::mem::take(&mut self.seats);
        for &idx in &ridden {
            if !seats.contains(&idx) {
                seats.push(idx);
            }
        }
        for idx in seats {
            let Some(o) = self.get(idx) else { continue };
            let clock = self.motion_time(o.key.region);
            let target = o.reported_pose(clock);
            let rider = ridden.contains(&idx) && o.parent_id == 0;
            let seat = (rider && !selected(&o.key)).then(|| {
                // from where it was drawn at the last frame (its first: now)
                let undamped = o.undamped(now, clock);
                let drawn = o.seat.map_or(undamped, |s| s.drawn);
                match motion::damp(drawn, target, dt) {
                    Some(drawn) => Seat { drawn, damping: true },
                    None => Seat {
                        drawn: undamped,
                        damping: false,
                    },
                }
            });
            // (after this frame's step, which it still takes)
            let handover = match o.seat {
                Some(Seat { drawn, damping: true }) if !rider && o.parent_id == 0 => {
                    let drawn = motion::damp(drawn, target, dt).unwrap_or(target);
                    Correction::toward(drawn, target, (o.position, o.rotation), now)
                }
                _ => None,
            };
            // the scene hears when it starts or stops moving by itself
            let changed = o.seat_damping() != seat.is_some_and(|s| s.damping);
            let o = if changed { self.get_mut(idx) } else { self.get_mut_untracked(idx) };
            let Some(o) = o else { continue };
            o.seat = seat;
            if seat.is_some_and(|s| s.damping) {
                o.correction = None;
                if let Some(scale) = &mut o.scale_correction {
                    scale.leave_drawable(now);
                }
            } else if let Some(c) = handover {
                o.correction = Some(c);
                if !self.correcting.contains(&idx) {
                    self.correcting.push(idx);
                }
            }
            if seat.is_some() {
                self.seats.push(idx);
            }
        }
    }

    /// The root of the linkset `avatar` sits on, unless it sits on another
    /// avatar or a link of the chain is unknown.
    fn seat_root(&self, avatar: &Object) -> Option<usize> {
        let mut idx = self.parent_of(avatar)?;
        for _ in 0..MAX_PARENT_DEPTH {
            let o = self.get(idx)?;
            if o.is_avatar() {
                return None;
            }
            if o.parent_id == 0 {
                return Some(idx);
            }
            idx = self.parent_of(o)?;
        }
        None
    }

    /// Apply a terse update to the object in `idx`.
    #[cfg(test)]
    pub fn apply_terse(&mut self, idx: usize, t: &TerseUpdate) {
        self.apply_terse_at(idx, t, None, Instant::now());
    }

    /// Apply a terse update at `now`. Extrapolation starts at `received`,
    /// but visual damping starts when the report is applied, like
    /// LLDrawable::updateXform (indra/newview/lldrawable.cpp): time spent
    /// waiting in the event queue must not consume the visible transition.
    pub fn apply_terse_at(&mut self, idx: usize, t: &TerseUpdate, received: Option<Instant>, now: Instant) {
        self.hold_before_report(idx);
        let Some(key) = self.get(idx).map(|o| o.key) else {
            return;
        };
        let clock = self.report_clock(key.region, received);
        let visual_clock = self.motion_time(key.region);
        let reported = Transform {
            position: Some(t.position),
            rotation: Some(t.rotation),
            scale: None,
        };
        let sent = self.sent_edits.filter(key, reported, received.unwrap_or(now));
        let snap_hud = self.snap_hud_root_report(idx, t.state);
        self.touch_as(idx, Change::SameSkeleton);
        let Some(o) = self.get_mut_untracked(idx) else {
            return;
        };
        let drawn = (!snap_hud).then(|| o.predicted(now, visual_clock));
        let previous = (o.position, o.rotation);
        let continuing = o.continuing_damping(now);
        if snap_hud {
            // A terse update can move a still-resizing body attachment onto the HUD.
            o.scale_correction = None;
        }
        let angular_rotation = o.retained_angular_rotation(clock, t.rotation, t.angular_velocity, o.update_flags);
        o.apply_terse(t);
        o.angular_rotation = angular_rotation;
        if let Some(sent) = sent {
            o.keep_sent(sent);
        }
        let active = o.stamp_motion(clock, visual_clock, now, drawn, continuing);
        if o.pcode == aurora_prim::params::LL_PCODE_VOLUME
            && (previous != (o.position, o.rotation) || continuing)
            && super::object_motion_trace::watch(idx)
        {
            log::info!(
                "object motion trace: report slot={idx} kind=terse delta={:?} turn={:.6} velocity={:?} acceleration={:?} omega={:?} parent={} hud_snap={snap_hud} continuing={continuing} correction={active} raw_drawn_gap={:?}",
                (o.position - previous.0).to_array(),
                previous.1.angle_between(o.rotation),
                o.velocity.to_array(),
                o.acceleration.to_array(),
                o.angular_velocity.to_array(),
                o.parent_id != 0,
                drawn.map(|p| (o.position - p.0).to_array()),
            );
        }
        if !active && !o.is_avatar() && !o.seat_damping() {
            o.scale_correction = None;
        }
        if active && !self.correcting.contains(&idx) {
            self.correcting.push(idx);
        }
    }

    /// Apply a full update to an object already known. `moved_frame`: its
    /// parent changed, so its coordinates are not those it was drawn in.
    fn apply_full(
        &mut self,
        idx: usize,
        region: RegionHandle,
        u: ObjectUpdate,
        moved_frame: bool,
        received: Option<Instant>,
        now: Instant,
    ) {
        self.hold_before_report(idx);
        let clock = self.report_clock(region, received);
        let visual_clock = self.motion_time(region);
        let key = ObjKey {
            region,
            local_id: u.local_id,
        };
        let sent = if moved_frame {
            self.sent_edits.forget(&key);
            None
        } else {
            let reported = Transform {
                position: Some(u.position),
                rotation: Some(u.rotation),
                scale: Some(u.scale),
            };
            self.sent_edits.filter(key, reported, received.unwrap_or(now))
        };
        let snap_hud = self.snap_hud_root_report(idx, u.state);
        let Some(o) = self.get_mut(idx) else {
            return;
        };
        let mut drawn = (!moved_frame && !snap_hud).then(|| o.predicted(now, visual_clock));
        let previous = (o.position, o.rotation, o.scale);
        let continuing = o.continuing_damping(now);
        let drawn_scale = o.scale_correction.map_or(o.scale, |c| c.sample(o.scale, now));
        let angular_rotation = if o.full_id == u.full_id {
            o.retained_angular_rotation(clock, u.rotation, u.angular_velocity, u.update_flags)
        } else {
            Quat::IDENTITY
        };
        // (one received before we asked is not the answer)
        let asked = o.asked_again.take_if(|at| received.is_some_and(|r| r < *at));
        o.apply_full(u);
        o.asked_again = asked;
        o.angular_rotation = angular_rotation;
        o.parent_region = region;
        if let Some(sent) = sent {
            o.keep_sent(sent);
        }
        // Sample centre and size at the same application instant, including a
        // new report arriving before the previous correction has settled.
        let smooth_scale = o.pcode == aurora_prim::params::LL_PCODE_VOLUME && drawn.is_some() && (o.velocity == Vec3::ZERO || continuing);
        if !o.is_avatar() && !smooth_scale {
            drawn = None;
        }
        o.scale_correction = if o.seat_damping() {
            smooth_scale.then(|| ScaleCorrection::between(drawn_scale, o.scale, now)).flatten()
        } else {
            (smooth_scale && drawn_scale != o.scale).then(|| ScaleCorrection::drawable(drawn_scale, o.scale, now))
        };
        let pose_active = o.stamp_motion(clock, visual_clock, now, drawn, continuing);
        if o.pcode == aurora_prim::params::LL_PCODE_VOLUME
            && (previous != (o.position, o.rotation, o.scale) || continuing)
            && super::object_motion_trace::watch(idx)
        {
            log::info!(
                "object motion trace: report slot={idx} kind=full delta={:?} turn={:.6} size_delta={:?} velocity={:?} acceleration={:?} omega={:?} parent={} reparent={moved_frame} hud_snap={snap_hud} continuing={continuing} correction={pose_active} raw_drawn_gap={:?}",
                (o.position - previous.0).to_array(),
                previous.1.angle_between(o.rotation),
                (o.scale - previous.2).to_array(),
                o.velocity.to_array(),
                o.acceleration.to_array(),
                o.angular_velocity.to_array(),
                o.parent_id != 0,
                drawn.map(|p| (o.position - p.0).to_array()),
            );
        }
        if (pose_active || o.scale_correction.is_some()) && !self.correcting.contains(&idx) {
            self.correcting.push(idx);
        }
        if let Some((id, name)) = self.get(idx).filter(|o| o.is_avatar()).map(|o| (o.full_id, o.display_name())) {
            self.note_avatar(id, name);
        }
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub(crate) fn take_additions(&mut self) -> [u64; 2] {
        std::mem::take(&mut self.additions)
    }

    pub fn get(&self, idx: usize) -> Option<&Object> {
        self.slots.get(idx).and_then(|o| o.as_ref())
    }

    /// Mutable access, noted for the scene sync.
    pub fn get_mut(&mut self, idx: usize) -> Option<&mut Object> {
        self.touch(idx);
        self.get_mut_untracked(idx)
    }

    /// Mutable access the scene sync does not hear of: for the sync itself,
    /// which clears the flags it has handled.
    pub fn get_mut_untracked(&mut self, idx: usize) -> Option<&mut Object> {
        self.slots.get_mut(idx).and_then(|o| o.as_mut())
    }

    /// Note an object as changed for the scene sync.
    pub fn touch(&mut self, idx: usize) {
        self.touch_as(idx, Change::General);
    }

    fn touch_as(&mut self, idx: usize, change: Change) {
        if self.slots.get(idx).is_none_or(|o| o.is_none()) {
            return;
        }
        self.touched.note_as(idx, change);
        self.media_changes.note(idx);
        self.label_changes.note(idx);
        self.note_carried(idx);
    }

    /// The objects changed since the scene sync last took them.
    pub fn touched(&self) -> &[usize] {
        &self.touched.list
    }

    /// Changes that can affect a skeleton's rest pose. Transform and
    /// material synchronization still see the entire `touched` list.
    pub fn skeleton_changes(&self) -> impl Iterator<Item = &usize> {
        self.touched.list.iter().filter(|&&i| self.touched.mark[i] == Some(Change::General))
    }

    /// The objects changed since the last call (appended to `out`).
    pub fn take_touched(&mut self, out: &mut Vec<usize>) {
        self.touched.take(out);
    }

    /// Whether the slot holds a new object, not an avatar, that the scene
    /// has not synced yet.
    pub fn is_arrival(&self, idx: usize) -> bool {
        self.arrival.get(idx).copied().unwrap_or(false)
    }

    /// The scene has synced the object once: no longer an arrival.
    pub fn settle(&mut self, idx: usize) {
        if let Some(a) = self.arrival.get_mut(idx) {
            *a = false;
        }
    }

    /// The slots changed, filled or emptied since the last call (appended to
    /// `out`), for the media manager.
    pub fn take_media_changes(&mut self, out: &mut Vec<usize>) {
        self.media_changes.take(out);
    }

    /// The slots whose object got a particle system change since the last
    /// call (appended to `out`): the only ones with a `particle_update`.
    pub fn take_particle_changes(&mut self, out: &mut Vec<usize>) {
        self.particle_changes.take(out);
    }

    /// The slots whose object got a full update since the last call
    /// (appended to `out`): the only ones with `sound_update` set.
    pub fn take_sound_changes(&mut self, out: &mut Vec<usize>) {
        self.sound_changes.take(out);
    }

    /// Note what a full update left on an object for the particle and
    /// sound managers.
    fn note_carried(&mut self, idx: usize) {
        let Some(o) = self.slots.get(idx).and_then(|o| o.as_ref()) else {
            return;
        };
        if o.particle_update.is_some() {
            self.particle_changes.note(idx);
        }
        if o.sound_update {
            self.sound_changes.note(idx);
        }
    }

    /// Bring the lists behind [`Self::avatars`] and [`Self::texted`] up to
    /// date with the objects changed, added or removed since the last call.
    /// Once a frame, before the interface.
    pub fn refresh_labelled(&mut self) {
        let mut roots = std::mem::take(&mut self.map_roots);
        for i in 0..self.label_changes.list.len() {
            let idx = self.label_changes.list[i];
            self.label_changes.mark[idx] = None;
            let (avatar, texted) = match self.slots.get(idx).and_then(|o| o.as_ref()) {
                Some(o) => (o.is_avatar(), !o.is_avatar() && !o.text.is_empty()),
                None => (false, false),
            };
            for (set, member) in [(&mut self.avatar_slots, avatar), (&mut self.texted_slots, texted)] {
                if member {
                    set.insert(idx);
                } else {
                    set.remove(&idx);
                }
            }
            // the object the prim is part of may have changed its size
            match self.get(idx) {
                Some(o) if o.is_world_prim() => roots.extend(self.root_slot(o)),
                Some(_) => {}
                None => {
                    self.large_objects.remove(&idx);
                }
            }
            self.refresh_mapped(idx);
        }
        self.label_changes.list.clear();
        roots.sort_unstable();
        roots.dedup();
        for &root in &roots {
            let large = self.spans_large(root);
            let was = if large {
                !self.large_objects.insert(root)
            } else {
                self.large_objects.remove(&root)
            };
            if large != was {
                // each of its prims joins or leaves the maps
                let parts = self.get(root).map(|o| self.children_of(&o.key).to_vec()).unwrap_or_default();
                for idx in std::iter::once(root).chain(parts) {
                    self.refresh_mapped(idx);
                }
            }
        }
        roots.clear();
        self.map_roots = roots;
    }

    /// Bring a slot of the maps' list up to date, and count its change if
    /// a map shows it.
    fn refresh_mapped(&mut self, idx: usize) {
        let (mapped, for_its_kind) = match self.get(idx) {
            Some(o) => {
                let (alone, part) = (o.on_map(), self.map_part(o));
                (alone || part, alone && !part && o.on_map_for_its_kind())
            }
            None => (false, false),
        };
        if mapped {
            self.mapped_slots.insert(idx);
        } else {
            self.mapped_slots.remove(&idx);
        }
        // what a map shows of it, or of the prims that hang from it: most
        // updates change none of it (a text, a colour, a texture)
        let seen = self
            .get(idx)
            .filter(|o| mapped || self.leads_mapped(o))
            .map(|o| (o.map_signature(), for_its_kind));
        let before = match seen {
            Some(seen) => self.mapped_seen.insert(idx, seen),
            None => self.mapped_seen.remove(&idx),
        };
        if seen != before {
            let for_its_kind = seen.is_none_or(|s| s.1) && before.is_none_or(|s| s.1);
            let count = if for_its_kind {
                &mut self.kind_changes
            } else {
                &mut self.mapped_changes
            };
            *count = count.wrapping_add(1);
        }
        // the root a listed prim hangs from is followed from then on: the
        // prim leaves the maps with it
        let root = self.get(idx).filter(|_| mapped).and_then(|o| self.parent_of(o));
        if let Some(root) = root
            && let Some(look) = self.get(root).map(Object::map_signature)
        {
            self.mapped_seen.entry(root).or_insert((look, false));
        }
    }

    /// Whether the object is a root one of the map's prims hangs from: the
    /// prim moves with it. What an avatar wears is on no map.
    fn leads_mapped(&self, o: &Object) -> bool {
        !o.is_avatar() && self.children_of(&o.key).iter().any(|c| self.mapped_slots.contains(c))
    }

    /// The slot of the root of the object a prim is part of: its own when
    /// it is linked to nothing.
    fn root_slot(&self, o: &Object) -> Option<usize> {
        if o.parent_id != 0 {
            self.parent_of(o)
        } else {
            self.index_of(&o.key)
        }
    }

    /// Whether the object of this root passes `MAP_MIN_SIZE` with all its
    /// prims: from one end of their centres to the other, and the largest
    /// of them. A prim linked to nothing is `Object::on_map`'s to tell.
    fn spans_large(&self, root: usize) -> bool {
        let Some(root) = self.get(root).filter(|o| o.is_world_prim() && o.parent_id == 0) else {
            return false;
        };
        let (mut low, mut high, mut largest) = (Vec3::ZERO, Vec3::ZERO, root.scale.length_squared());
        let mut parts = 0;
        for part in self.children_of(&root.key).iter().filter_map(|&c| self.get(c)) {
            if part.is_world_prim() {
                (low, high) = (low.min(part.position), high.max(part.position));
                largest = largest.max(part.scale.length_squared());
                parts += 1;
            }
        }
        parts > 0 && (high - low).length() + largest.sqrt() > MAP_MIN_SIZE
    }

    /// Whether the prim is a part a map draws of someone's large object:
    /// an object that passes `MAP_MIN_SIZE` with all its prims, the rule of
    /// LLViewerObject::setScale for a prim applied to the object, and a
    /// part of it past `MAP_PART_MIN_SIZE`. A difference from Firestorm, of
    /// our own: its list holds the prims that pass the size alone, so a
    /// house built of walls a few metres long is not on its map.
    pub fn map_part(&self, o: &Object) -> bool {
        o.is_map_part() && self.root_slot(o).is_some_and(|root| self.large_objects.contains(&root))
    }

    /// The prims a map may draw ([`Object::on_map`], [`Self::map_part`]),
    /// without a walk over every object: LLViewerObjectList::mMapObjects.
    pub fn mapped(&self) -> impl Iterator<Item = (usize, &Object)> {
        self.labelled(&self.mapped_slots, move |o| o.on_map() || self.map_part(o))
    }

    /// Two counts a map keeps what it drew by, as of the last
    /// `refresh_labelled`. The first changes each time one of the prims of
    /// [`Self::mapped`] arrives, leaves, or changes where it is, how it is
    /// turned, its size, its shape or its kind, or the root it hangs from
    /// does. The second does for the prims that are there for their kind
    /// only (someone's small scripted, physical or temporary prim): a map
    /// without the option of a kind draws none of them.
    pub fn mapped_revision(&self) -> (u64, u64) {
        (self.mapped_changes, self.kind_changes)
    }

    /// Listed slots that still satisfy `keep`, in slot order, then the
    /// slots changed since the last `refresh_labelled` that do: right at
    /// any time, in slot order once refreshed.
    fn labelled<'a>(
        &'a self,
        listed: &'a BTreeSet<usize>,
        keep: impl Fn(&Object) -> bool + 'a,
    ) -> impl Iterator<Item = (usize, &'a Object)> {
        let changed = self.label_changes.list.iter().filter(move |idx| !listed.contains(idx));
        listed
            .iter()
            .chain(changed)
            .filter_map(move |&idx| self.get(idx).filter(|o| keep(o)).map(|o| (idx, o)))
    }

    /// The avatars, without a walk over every object.
    pub fn avatars(&self) -> impl Iterator<Item = (usize, &Object)> {
        self.labelled(&self.avatar_slots, Object::is_avatar)
    }

    /// The objects with a hover text (llSetText) that are not avatars.
    pub fn texted(&self) -> impl Iterator<Item = (usize, &Object)> {
        self.labelled(&self.texted_slots, |o| !o.is_avatar() && !o.text.is_empty())
    }

    /// Every avatar seen this session, in an update or a coarse location,
    /// with the legacy name its update gave (empty when none), and a
    /// revision that changes when a resident joins or a name arrives.
    pub fn seen_avatars(&self) -> impl Iterator<Item = (Uuid, &str)> + '_ {
        self.seen_avatars.iter().map(|(id, name)| (*id, name.as_str()))
    }

    pub fn seen_revision(&self) -> u64 {
        self.seen_revision
    }

    /// Note an avatar of an object update or a coarse location: a warning
    /// can still name them after they leave the region.
    fn note_avatar(&mut self, id: Uuid, name: Option<String>) {
        if id.is_nil() {
            return;
        }
        let name = name.unwrap_or_default();
        match self.seen_avatars.get_mut(&id) {
            Some(old) => {
                if !name.is_empty() && *old != name {
                    *old = name;
                    self.seen_revision = self.seen_revision.wrapping_add(1);
                }
            }
            None => {
                self.seen_avatars.insert(id, name);
                self.seen_revision = self.seen_revision.wrapping_add(1);
            }
        }
    }

    /// The ids of the coarse locations a region sent (CoarseLocations):
    /// avatars further away than the loaded objects.
    pub fn note_coarse_avatars(&mut self, ids: impl IntoIterator<Item = Uuid>) {
        for id in ids {
            self.note_avatar(id, None);
        }
    }

    pub fn index_of(&self, key: &ObjKey) -> Option<usize> {
        self.by_key.get(key).copied()
    }

    pub fn index_of_uuid(&self, id: &Uuid) -> Option<usize> {
        self.by_uuid.get(id).copied()
    }

    pub fn children_of(&self, key: &ObjKey) -> &[usize] {
        self.children.get(key).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Object updates carry parent IDs, not link numbers. Once every parent
    /// change is confirmed, retain the ordered ObjectLink instruction issued
    /// by this viewer instead of using UDP arrival order as a link number.
    /// Never apply it to missing, extra, duplicated or differently parented prims.
    pub fn remember_link_order(&mut self, root: Uuid, children: &[Uuid]) -> bool {
        let Some(root_idx) = self.index_of_uuid(&root) else { return false };
        let Some(root_obj) = self.get(root_idx).filter(|o| o.parent_id == 0) else {
            return false;
        };
        let key = root_obj.key;
        let Some(indices) = children.iter().map(|id| self.index_of_uuid(id)).collect::<Option<Vec<_>>>() else {
            return false;
        };
        let existing = self.children_of(&key);
        if existing.len() != indices.len()
            || indices.iter().collect::<std::collections::HashSet<_>>().len() != indices.len()
            || indices
                .iter()
                .any(|idx| !existing.contains(idx) || self.get(*idx).is_none_or(|o| o.parent_key() != Some(key)))
        {
            return false;
        }
        self.children.insert(key, indices);
        self.touched.note(root_idx);
        true
    }

    fn link(&mut self, idx: usize) {
        let Some(pk) = self.get(idx).and_then(Object::parent_key) else {
            return;
        };
        let v = self.children.entry(pk).or_default();
        if !v.contains(&idx) {
            v.push(idx);
        }
        self.break_parent_loop(idx);
    }

    /// Every walk down a linkset (`subtree`, the kill and derender paths,
    /// the scene) counts on the links holding no loop, and a simulator can
    /// send one: a prim parented to itself, or a parent sent onto its own
    /// child (a relink whose other update is lost, or a malformed region).
    /// The rule is LLViewerObject::processUpdateMessage's
    /// (indra/newview/llviewerobject.cpp): when a parent is sent onto its
    /// own child, the child is unlinked first and the new link kept. Here
    /// the link just made from `idx` wins and the older one that closes the
    /// loop is cut, the object at its end becoming a root until its next
    /// update. Firestorm refuses the link instead where LLXform::setParent
    /// (indra/llmath/xform.h) catches the loop (an orphan joining its parent,
    /// with the same result), kills both objects of a longer loop and asks
    /// for them again, and leaves a prim parented to itself unseen as an
    /// orphan; Aurora keeps them all in the scene, as roots, until the cut
    /// object's next update. The store never holds a loop, so the walk up
    /// from `idx` either ends or comes back to `idx`.
    fn break_parent_loop(&mut self, idx: usize) {
        let mut cur = idx;
        for _ in 0..=self.count {
            let Some(up) = self
                .get(cur)
                .and_then(Object::parent_key)
                .and_then(|k| self.by_key.get(&k).copied())
            else {
                return;
            };
            if up == idx {
                self.loops_cut = self.loops_cut.saturating_add(1);
                // (a region that sends it again and again: the first ones)
                if self.loops_cut <= 200
                    && let Some(o) = self.get(cur)
                {
                    log::warn!(
                        "object {} parented into a loop through {}: made a root ({} so far)",
                        o.full_id,
                        self.get(idx).map_or(Uuid::nil(), |p| p.full_id),
                        self.loops_cut
                    );
                }
                self.detach(cur);
                return;
            }
            cur = up;
        }
        // (not reached while the store holds no loop: `idx` is made a root,
        // which ends the walks from it)
        log::warn!("object parent chain longer than the store from slot {idx}: made a root");
        self.detach(idx);
    }

    fn unlink(&mut self, idx: usize) {
        let Some(pk) = self.get(idx).and_then(Object::parent_key) else {
            return;
        };
        if let Some(v) = self.children.get_mut(&pk) {
            v.retain(|&c| c != idx);
            if v.is_empty() {
                self.children.remove(&pk);
            }
        }
    }

    /// Give an object another key (new local id, or another region), keeping
    /// its slot and what hangs from it: LLViewerObjectList::processObjectUpdate
    /// finds an object by its UUID and only updates its local id and region,
    /// and LLViewerObject::setRegion takes its children along. The children
    /// keep their own key until their update comes from the new region.
    fn rekey(&mut self, idx: usize, key: ObjKey) {
        let Some(old) = self.get(idx).map(|o| o.key) else {
            return;
        };
        if old == key {
            return;
        }
        self.by_key.remove(&old);
        self.by_key.insert(key, idx);
        // (the same age of its motion on the clock of its new region)
        let clocks = (self.motion_time(old.region), self.motion_time(key.region));
        if let Some(o) = self.get_mut(idx) {
            o.key = key;
            if old.region != key.region {
                o.foot_plane = None; // region-relative contact cannot follow a crossing
            }
            o.motion_time += clocks.1 - clocks.0;
        }
        if let Some(mut kids) = self.children.remove(&old) {
            for &k in &kids {
                if let Some(c) = self.get_mut(k) {
                    c.parent_region = key.region;
                    c.parent_id = key.local_id;
                }
                self.touch(k);
            }
            // (those that came from the new region before their parent)
            for k in self.children.remove(&key).unwrap_or_default() {
                if !kids.contains(&k) {
                    kids.push(k);
                }
            }
            self.children.insert(key, kids);
        }
        self.rekeyed.push((old, key));
        self.touch(idx);
    }

    /// Make a root of an object whose parent goes away without it.
    pub(crate) fn detach(&mut self, idx: usize) {
        self.unlink(idx);
        if let Some(o) = self.get_mut(idx) {
            o.parent_id = 0;
        }
        self.touch(idx);
    }

    /// Keys changed by `rekey` since last taken (old, new), for what is
    /// stored by key outside the store.
    pub fn take_rekeyed(&mut self) -> Vec<(ObjKey, ObjKey)> {
        std::mem::take(&mut self.rekeyed)
    }

    /// An object and everything linked under it.
    pub fn subtree(&self, idx: usize) -> Vec<usize> {
        let mut out = vec![idx];
        // (an OpenSim linkset may hold thousands of prims)
        let mut seen = HashSet::from([idx]);
        let mut next = 0;
        while let Some(&i) = out.get(next) {
            next += 1;
            if let Some(o) = self.get(i) {
                for &k in self.children_of(&o.key) {
                    if seen.insert(k) {
                        out.push(k);
                    }
                }
            }
        }
        out
    }

    /// Our avatar leaves `from` for `to` before `to` has sent it:
    /// LLViewerObjectList::killObject never destroys gAgentAvatarp, it moves
    /// it to the agent's region, with what it wears. A seat stays behind.
    /// The avatar waits under `CARRIED_LOCAL_ID` for its update from `to`.
    pub fn carry(&mut self, idx: usize, from: RegionHandle, to: RegionHandle) {
        if from == to || self.get(idx).is_none_or(|o| o.key.region != from) {
            return;
        }
        self.detach(idx);
        self.rekey(
            idx,
            ObjKey {
                region: to,
                local_id: CARRIED_LOCAL_ID,
            },
        );
    }

    /// `id` comes under a local id another object has: that one stays, with
    /// what hangs from it, under a key of the store's own until its region
    /// sends it again. LLViewerObjectList::processObjectUpdate
    /// (indra/newview/llviewerobjectlist.cpp) finds an object by its UUID
    /// and only gives it the local id (`setUUIDAndLocal`): who had it before
    /// is left alone. An avatar would otherwise take the other's place and
    /// what it wore, and lose its own (issue #1858).
    fn displace(&mut self, key: ObjKey, id: &Uuid) {
        let Some(idx) = self.by_key.get(&key).copied() else {
            return;
        };
        let Some(old) = self.get(idx).filter(|o| !id.is_nil() && o.full_id != *id).map(|o| o.full_id) else {
            return;
        };
        let hanging = self.children_of(&key).len();
        self.displaced += 1;
        // (below CARRIED_LOCAL_ID, as many as the session needs)
        let local_id = CARRIED_LOCAL_ID.wrapping_sub(self.displaced);
        self.rekey(
            idx,
            ObjKey {
                region: key.region,
                local_id,
            },
        );
        // (one line each at first: a region may renumber thousands)
        if self.displaced <= 200 {
            log::info!(
                "object {old} loses local id {} to {id} ({hanging} hang from it), {} so far",
                key.local_id,
                self.displaced
            );
        }
    }

    /// Whether an object of the object cache can come into the scene
    /// (`NetEvent::SavedObjects`): not under an avatar or what it wears, nor
    /// in the place of one that a region has sent.
    pub fn has_room_for_saved(&self, region: RegionHandle, u: &ObjectUpdate) -> bool {
        let at = |local_id: u32| ObjKey { region, local_id };
        let parent = self.index_of(&at(u.parent_id)).and_then(|idx| self.get(idx));
        let same = self.index_of_uuid(&u.full_id).and_then(|idx| self.get(idx));
        !(u.parent_id != 0 && parent.is_some_and(|p| p.is_avatar() || p.is_attachment()))
            && same.is_none_or(|o| o.saved || o.key == at(u.local_id))
    }

    /// Whether the object, or what it is a part of, is known from the object
    /// cache alone.
    pub fn is_saved(&self, mut idx: usize) -> bool {
        for _ in 0..MAX_PARENT_DEPTH {
            let Some(o) = self.get(idx) else { return false };
            if o.saved {
                return true;
            }
            let Some(parent) = self.parent_of(o) else { return false };
            idx = parent;
        }
        false
    }

    /// An object is back with the texture entry it was drawn with: its still
    /// frame is in it, or was replaced, and is not written over it again.
    pub fn restore_still_frame(&mut self, key: &ObjKey, still: StillFrame) {
        if let Some(o) = self.index_of(key).and_then(|idx| self.get_mut(idx)) {
            o.tex_anim = Some(still.anim);
            o.tex_anim_clock = still.clock;
            o.still_over = still.over;
            o.material_dirty = true;
        }
    }

    /// We ask the region for these objects again (RequestMultipleObjects).
    pub fn asked_again(&mut self, region: RegionHandle, local_ids: &[u32]) {
        self.nothing_new(region, local_ids, Instant::now());
    }

    /// The next full update of these objects received from `at` on says
    /// nothing new by itself.
    pub fn nothing_new(&mut self, region: RegionHandle, local_ids: &[u32], at: Instant) {
        for &local_id in local_ids {
            if let Some(o) = self
                .index_of(&ObjKey { region, local_id })
                .and_then(|idx| self.get_mut_untracked(idx))
            {
                o.asked_again = Some(at);
            }
        }
    }

    pub fn mark_saved(&mut self, key: &ObjKey) {
        if let Some(o) = self.index_of(key).and_then(|idx| self.get_mut(idx)) {
            o.saved = true;
        }
    }

    /// Whether another object took the local id of this one (`displace`):
    /// its region has not said since where it is, if it is there at all.
    pub fn is_displaced(&self, key: &ObjKey) -> bool {
        (1..=self.displaced).contains(&CARRIED_LOCAL_ID.wrapping_sub(key.local_id))
    }

    /// Objects whose local id another one took (`displace`).
    pub fn displaced(&self) -> u32 {
        self.displaced
    }

    /// Insert or update from a full update. Returns the slot index.
    #[cfg(test)]
    pub fn upsert(&mut self, region: RegionHandle, u: ObjectUpdate) -> usize {
        self.upsert_at(region, u, None, Instant::now())
    }

    /// `upsert` of a report the network `received` at (`apply_terse_at`).
    pub fn upsert_at(&mut self, region: RegionHandle, u: ObjectUpdate, received: Option<Instant>, now: Instant) -> usize {
        let key = ObjKey {
            region,
            local_id: u.local_id,
        };
        self.displace(key, &u.full_id);
        if let Some(&idx) = self.by_key.get(&key) {
            let parent_changed = self
                .get(idx)
                .is_some_and(|o| o.parent_id != u.parent_id || o.parent_region != region);
            if parent_changed {
                self.unlink(idx);
            }
            self.apply_full(idx, region, u, parent_changed, received, now);
            if parent_changed {
                self.link(idx);
            }
            self.touch(idx);
            self.apply_local_duplicates(idx, false);
            return idx;
        }
        // The same UUID under another key: the simulator renumbered it, or
        // it came from another region (border crossing, teleport of what we
        // wear). Keep the object (its state, animations, attachments) under
        // the new key, as LLViewerObjectList::processObjectUpdate does.
        if let Some(&old) = self.by_uuid.get(&u.full_id)
            && let Some(old_key) = self.get(old).map(|o| o.key)
        {
            if old_key.region == region {
                log::info!("object {} renumbered: local id {} -> {}", u.full_id, old_key.local_id, u.local_id);
            }
            self.rekey(old, key);
            let parent_changed = self
                .get(old)
                .is_some_and(|o| o.parent_id != u.parent_id || o.parent_region != region);
            if parent_changed {
                self.unlink(old);
            }
            // (it came under another key: its place is not corrected from
            // where it was drawn in the other region's coordinates)
            self.apply_full(old, region, u, true, received, now);
            if parent_changed {
                self.link(old);
            } else {
                // (what waited under the new key now hangs from it, and may
                // be one of its own ancestors; checked once its own parent
                // is the one this update gives)
                self.break_parent_loop(old);
            }
            self.touch(old);
            return old;
        }
        let mut obj = Object::from_update(region, u);
        self.additions[0] += 1;
        self.additions[1] += u64::from(obj.parent_id == 0 && !obj.is_avatar());
        if received.is_some() {
            obj.motion_time = self.report_clock(region, received);
        }
        let idx = self.insert(obj);
        if let Some(o) = self.get(idx)
            && o.pcode == aurora_prim::params::LL_PCODE_VOLUME
            && super::object_motion_trace::watch(idx)
        {
            log::info!(
                "object motion trace: arrival slot={idx} parent={} velocity={:?} acceleration={:?} omega={:?}",
                o.parent_id != 0,
                o.velocity.to_array(),
                o.acceleration.to_array(),
                o.angular_velocity.to_array(),
            );
        }
        self.apply_local_duplicates(idx, true);
        idx
    }

    /// Insert a render-only attachment with an explicit real avatar parent.
    /// Its key cannot collide with a simulator object, even after crossings.
    #[cfg(test)]
    pub fn insert_preview_attachment(&mut self, parent: ObjKey, update: ObjectUpdate) -> usize {
        self.upsert_preview(Some(parent), update)
    }

    /// Update a private draw object without losing its stable UUID/slot. An
    /// explicit parent may be another preview batch or the real avatar.
    pub fn upsert_preview(&mut self, parent: Option<ObjKey>, update: ObjectUpdate) -> usize {
        if let Some(idx) = self
            .index_of_uuid(&update.full_id)
            .filter(|&idx| self.get(idx).is_some_and(Object::is_client_preview))
        {
            self.unlink(idx);
            if let Some(object) = self.get_mut(idx) {
                object.apply_full(update);
                object.parent_id = parent.map_or(0, |key| key.local_id);
                object.parent_region = parent.map_or(PREVIEW_REGION, |key| key.region);
            }
            self.link(idx);
            self.touch(idx);
            return idx;
        }
        let mut object = Object::from_update(PREVIEW_REGION, update);
        object.parent_id = parent.map_or(0, |key| key.local_id);
        object.parent_region = parent.map_or(PREVIEW_REGION, |key| key.region);
        self.insert(object)
    }

    /// `upsert_preview` of a copy of an object, with its still frame: its
    /// relief maps follow the frame as on that object.
    pub fn upsert_preview_copy(&mut self, parent: Option<ObjKey>, update: ObjectUpdate, still: Option<StillFrame>) {
        let key = ObjKey {
            region: PREVIEW_REGION,
            local_id: update.local_id,
        };
        self.upsert_preview(parent, update);
        if let Some(still) = still {
            self.restore_still_frame(&key, still);
        }
    }

    /// Put a new object in a slot, under its key and its UUID.
    fn insert(&mut self, mut obj: Object) -> usize {
        let key = obj.key;
        if obj.motion_time.is_nan() {
            obj.motion_time = self.motion_time(key.region);
        }
        if obj.is_avatar() {
            let (id, name) = (obj.full_id, obj.display_name());
            self.note_avatar(id, name);
        }
        let idx = match self.free.pop() {
            Some(i) => i,
            None => {
                self.slots.push(None);
                self.slots.len() - 1
            }
        };
        if self.arrival.len() <= idx {
            self.arrival.resize(idx + 1, false);
        }
        self.arrival[idx] = !obj.is_avatar();
        self.by_uuid.insert(obj.full_id, idx);
        self.slots[idx] = Some(obj);
        self.by_key.insert(key, idx);
        self.count += 1;
        self.link(idx);
        self.touch(idx);
        idx
    }

    /// Empty a slot: the object leaves the maps and the scene and the feeds
    /// hear of it. What hung from it is returned for the caller to deal with.
    fn take_idx(&mut self, idx: usize) -> Option<(Object, Vec<usize>)> {
        self.unlink(idx);
        let obj = self.slots.get_mut(idx).and_then(|s| s.take())?;
        self.blinn_phong_previews.remove(&obj.full_id);
        self.by_key.remove(&obj.key);
        if self.by_uuid.get(&obj.full_id) == Some(&idx) {
            self.by_uuid.remove(&obj.full_id);
        }
        self.free.push(idx);
        self.settle(idx);
        self.removed_slots.push(idx);
        self.media_changes.note(idx);
        self.label_changes.note(idx);
        self.count -= 1;
        let kids = self.children.remove(&obj.key).unwrap_or_default();
        Some((obj, kids))
    }

    pub fn remove_idx(&mut self, idx: usize) {
        let Some((obj, kids)) = self.take_idx(idx) else {
            return;
        };
        // Children of a removed object are removed too (linkset / attachments).
        self.graveyard.push(obj);
        for k in kids {
            self.remove_idx(k);
        }
    }

    /// Take every object of a region out of the store, except `kept`, and
    /// hand them back for [`Self::restore`]: a parent before what hangs
    /// from it, children in their link order. For the scene and the feeds
    /// they are removed, as by `remove_region`.
    pub fn park_region(&mut self, region: RegionHandle, kept: &[usize]) -> Vec<Object> {
        let mut parked = vec![false; self.slots.len()];
        let mut all: Vec<usize> = self.by_key.iter().filter(|(k, _)| k.region == region).map(|(_, &i)| i).collect();
        all.sort_unstable();
        for &i in kept {
            if let Some(k) = parked.get_mut(i) {
                *k = true;
            }
        }
        all.retain(|&i| !parked[i]);
        parked.fill(false);
        for &i in &all {
            parked[i] = true;
        }
        // each tree from its top, in link order
        let mut order = Vec::with_capacity(all.len());
        let mut listed = vec![false; self.slots.len()];
        let mut stack = Vec::new();
        for &top in &all {
            let under_parked = self.get(top).and_then(|o| self.parent_of(o)).is_some_and(|p| parked[p]);
            if under_parked {
                continue;
            }
            stack.push(top);
            while let Some(i) = stack.pop() {
                if std::mem::replace(&mut listed[i], true) {
                    continue;
                }
                order.push(i);
                if let Some(o) = self.get(i) {
                    // (reversed: the first child is the next one popped)
                    stack.extend(self.children_of(&o.key).iter().rev().filter(|&&k| parked[k]));
                }
            }
        }
        // (a parent chain that loops has no top)
        order.extend(all.iter().filter(|&&i| !listed[i]));
        let mut out = Vec::with_capacity(order.len());
        for i in order {
            // a kept object hanging from a parked one stays, as a root
            for k in self.get(i).map(|o| self.children_of(&o.key).to_vec()).unwrap_or_default() {
                if !parked[k] && kept.contains(&k) {
                    self.detach(k);
                }
            }
            let Some((obj, kids)) = self.take_idx(i) else {
                continue;
            };
            // what hung from it without being parked (an object of another
            // region) goes for good, as when its parent is removed
            for k in kids {
                if !parked[k] {
                    self.remove_idx(k);
                }
            }
            out.push(obj);
        }
        out
    }

    /// After a GPU recovery (app/gpu_recovery.rs) the scene emptied its
    /// particle sources: every object with a system hands it over again, as
    /// a restored object does.
    pub fn particles_again(&mut self) {
        let with: Vec<usize> = self.iter().filter(|(_, o)| o.particles.is_some()).map(|(i, _)| i).collect();
        for i in with {
            if let Some(o) = self.get_mut(i) {
                o.particle_update = o.particles.clone().map(ParticleUpdate::Set);
            }
            self.touch(i);
        }
    }

    /// Put back an object taken by [`Self::park_region`], as a new arrival
    /// for the scene and every feed. None when an object came under its key
    /// or its UUID in the meantime: that one is newer.
    pub fn restore(&mut self, mut obj: Object) -> Option<usize> {
        if self.by_key.contains_key(&obj.key) || self.by_uuid.contains_key(&obj.full_id) {
            return None;
        }
        // Nothing of it is on the GPU any more. Appearance applications are
        // reinstalled from the import bindings: a parked copy may have expired
        // or been removed while it was out of reach.
        obj.render = RenderState {
            local_volume: obj.render.local_volume.take(),
            local_scale: obj.render.local_scale,
            local_fit: obj.render.local_fit,
            needs_records: true,
            ..Default::default()
        };
        obj.shape_dirty = true;
        obj.material_dirty = true;
        obj.particle_update = obj.particles.clone().map(ParticleUpdate::Set);
        obj.sound_update = true;
        Some(self.insert(obj))
    }

    pub fn remove(&mut self, key: &ObjKey) {
        if let Some(idx) = self.by_key.get(key).copied() {
            self.remove_idx(idx);
        }
    }

    /// Remove every object of a region, except `kept` (our avatar and what
    /// it wears, still to come from the region it arrived in).
    pub fn remove_region(&mut self, region: RegionHandle, kept: &[usize]) {
        let idxs: Vec<usize> = self
            .by_key
            .iter()
            .filter(|(k, i)| k.region == region && !kept.contains(i))
            .map(|(_, &i)| i)
            .collect();
        for i in idxs {
            // (a kept object hanging from a removed one stays, as a root)
            for k in self.get(i).map(|o| self.children_of(&o.key).to_vec()).unwrap_or_default() {
                if kept.contains(&k) {
                    self.detach(k);
                }
            }
            self.remove_idx(i);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (usize, &Object)> {
        self.slots.iter().enumerate().filter_map(|(i, o)| o.as_ref().map(|o| (i, o)))
    }

    /// Parent index of an object, if its parent is known.
    pub fn parent_of(&self, o: &Object) -> Option<usize> {
        self.index_of(&o.parent_key()?)
    }

    /// The root of the linkset of `idx`: the prim whose parent is an avatar
    /// (an attachment) or nothing.
    pub fn linkset_root(&self, mut idx: usize) -> usize {
        for _ in 0..MAX_PARENT_DEPTH {
            let Some(parent) = self.get(idx).and_then(|o| self.parent_of(o)) else {
                break;
            };
            if self.get(parent).is_none_or(Object::is_avatar) {
                break;
            }
            idx = parent;
        }
        idx
    }

    /// A prim of a linkset worn on a HUD point (31–38). The simulator only
    /// sends the HUDs of our own avatar.
    pub fn worn_on_hud(&self, mut idx: usize) -> bool {
        for _ in 0..MAX_PARENT_DEPTH {
            let Some(o) = self.get(idx) else {
                return false;
            };
            let Some(parent) = self.parent_of(o) else {
                return false;
            };
            if self.get(parent).is_some_and(Object::is_avatar) {
                return (31..=38).contains(&o.attachment_point());
            }
            idx = parent;
        }
        false
    }

    /// LLVOAvatar::resetHUDAttachments marks a HUD root undamped every frame.
    /// Never interpolate between body and HUD coordinates on a change of point,
    /// even when the avatar stays the parent. Child prims still damp (#3369).
    fn snap_hud_root_report(&self, idx: usize, state: u8) -> bool {
        let Some(o) = self.get(idx) else {
            return false;
        };
        let hud_points = 31..=38;
        (hud_points.contains(&o.attachment_point()) || hud_points.contains(&state.rotate_left(4)))
            && self.parent_of(o).and_then(|parent| self.get(parent)).is_some_and(Object::is_avatar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn drawable_frame(store: &mut ObjectStore, dt: f32) {
        store.damp_drawables(
            dt,
            |_| false,
            |_| {
                Some(motion::DampingView {
                    distance_squared: 4.0,
                    visible: true,
                })
            },
        );
    }

    /// A local mesh preview's own material, like a dropped local look, is
    /// drawn without the simulator's override of the prim under it.
    #[test]
    fn a_local_mesh_material_is_drawn_without_the_simulator_override() {
        let mut object = Object::from_update(1, update(5, PRIM, ""));
        let look = Uuid::new_v4();
        object.render.local_mesh_materials = Some(std::sync::Arc::from(vec![Some(look), None]));
        assert!(object.takes_simulator_override(0), "no local mesh shown: the prim's own look");
        object.render.local_volume = Some(Box::default());
        assert_eq!(object.visual_material(0), Some(look));
        assert!(!object.takes_simulator_override(0));
        assert!(object.takes_simulator_override(1), "a face with no material of its own keeps it");
    }

    #[test]
    fn local_assembly_fits_nonuniform_anchor_sizes_without_changing_the_server_shape() {
        let mut object = Object::from_update(1, update(5, PRIM, ""));
        let volume = object.volume;
        object.render.local_fit = Some(Vec3::new(10.0, 4.0, 2.0));
        for anchor in [Vec3::ONE, Vec3::new(3.0, 8.0, 1.0), Vec3::new(12.0, 2.0, 7.0)] {
            object.scale = anchor;
            let drawn = object.visual_scale();
            assert!(drawn.cmple(anchor + Vec3::splat(1e-5)).all());
            let ratios = drawn / object.render.local_fit.expect("assembly size");
            assert!((ratios.max_element() - ratios.min_element()).abs() < 1e-6);
            assert!((drawn - anchor).abs().min_element() < 1e-5, "fills at least one axis");
            assert_eq!(object.visual_scale_at(Instant::now()), drawn);
            assert_eq!(object.scale, anchor);
            assert_eq!(object.volume, volume);
        }
        object.render.local_fit = None;
        assert_eq!(object.visual_scale(), object.scale);
    }

    #[test]
    fn local_assembly_follows_damped_anchor_resizing_and_does_not_leak_to_a_new_identity() {
        let now = Instant::now();
        let mut objects = ObjectStore::default();
        let mut update = update(5, PRIM, "");
        let index = objects.upsert_at(1, update.clone(), Some(now), now);
        let size = Vec3::new(10.0, 4.0, 2.0);
        objects.get_mut(index).expect("anchor").render.local_fit = Some(size);
        update.scale *= 2.0;
        objects.upsert_at(1, update.clone(), Some(now), now);
        let half = now + Duration::from_millis(60);
        drawable_frame(&mut objects, 0.06);
        let object = objects.get(index).expect("anchor");
        assert!(object.visual_scale_at(half).abs_diff_eq(size * 0.15, 1e-5));
        assert_eq!(object.scale, Vec3::splat(2.0));
        update.full_id = Uuid::new_v4();
        let other = objects.upsert_at(1, update, Some(half), half);
        assert!(objects.get(other).expect("new object").render.local_fit.is_none());
        // (the anchor lost its local id, not what it shows)
        assert_eq!(objects.get(index).expect("anchor").render.local_fit, Some(size));
    }

    fn anim(mode: u8, rate: f32) -> TextureAnim {
        TextureAnim {
            mode,
            face: -1,
            size_x: 1,
            size_y: 1,
            start: 0.0,
            length: 1.0,
            rate,
        }
    }

    const SMOOTH_ON: u8 = TextureAnim::ON | TextureAnim::SMOOTH | TextureAnim::LOOP;

    #[test]
    fn only_entering_or_leaving_ignore_invalidates_click_draw_records() {
        use crate::interaction::code::{BUY, IGNORE, TOUCH};
        let mut update = update(1, PRIM, "");
        update.click_action = TOUCH;
        let mut object = Object::from_update(1, update.clone());
        object.material_dirty = false;
        for (action, dirty) in [(BUY, false), (IGNORE, true), (IGNORE, false), (TOUCH, true)] {
            object.render.click_pick_dirty = false;
            object.set_click_action(action);
            assert_eq!(object.render.click_pick_dirty, dirty);
            assert!(!object.material_dirty);
        }
        update.click_action = IGNORE;
        object.render.click_pick_dirty = false;
        object.apply_full(update);
        assert!(object.render.click_pick_dirty);
        assert!(!object.material_dirty);
    }

    #[test]
    fn full_update_with_empty_name_values_keeps_previous() {
        let mut full = update(1, AVATAR, "");
        full.name_values = "FirstName STRING RW SV Test\nTitle STRING RW SV Initial".into();
        let mut avatar = Object::from_update(1, full);
        assert_eq!(avatar.group_title().as_deref(), Some("Initial"));

        // Follow LLViewerObject::processUpdateMessage: an update with empty name_values preserves existing values.
        let mut update_empty_nv = update(1, AVATAR, "");
        update_empty_nv.name_values.clear();
        avatar.apply_full(update_empty_nv);
        assert_eq!(avatar.group_title().as_deref(), Some("Initial"));
        assert!(avatar.name_values.contains("FirstName STRING RW SV Test"));
    }

    #[test]
    fn group_title_name_value_update_and_clear() {
        let mut full = update(1, AVATAR, "");
        full.name_values = "FirstName STRING RW SV Test\nLastName STRING RW SV Resident\nTitle STRING RW SV Initial".into();
        let mut avatar = Object::from_update(1, full);
        assert_eq!(avatar.group_title().as_deref(), Some("Initial"));

        // Update to a new title
        avatar.set_group_title(Some("New Title"));
        assert_eq!(avatar.group_title().as_deref(), Some("New Title"));

        // Clear title (none)
        avatar.set_group_title(None);
        assert_eq!(avatar.group_title(), None);
        assert!(avatar.name_values.contains("FirstName STRING RW SV Test"));
        assert!(avatar.name_values.contains("LastName STRING RW SV Resident"));
        assert!(!avatar.name_values.contains("Title"));
    }

    #[test]
    fn avatar_contact_plane_survives_absent_blocks_and_accepts_explicit_clears() {
        let plane = Vec4::new(0.0, 0.0, 1.0, 40.05);
        let mut full = update(1, AVATAR, "");
        full.foot_plane = Some(plane);
        let mut avatar = Object::from_update(1, full);
        assert_eq!(avatar.foot_plane, Some(plane));
        avatar.apply_full(update(1, AVATAR, ""));
        assert_eq!(avatar.foot_plane, Some(plane));
        let mut motion = terse(1, Vec3::ZERO, Vec3::ZERO);
        motion.foot_plane = Some(Vec4::ZERO);
        avatar.apply_terse(&motion);
        assert_eq!(avatar.foot_plane, Some(Vec4::ZERO));
        motion.foot_plane = None;
        avatar.apply_terse(&motion);
        assert_eq!(avatar.foot_plane, Some(Vec4::ZERO));
        motion.foot_plane = Some(plane * 2.0);
        avatar.apply_terse(&motion);
        assert_eq!(avatar.foot_plane, Some(plane * 2.0));
    }

    pub(super) fn update(local_id: u32, pcode: u8, text: &str) -> ObjectUpdate {
        ObjectUpdate {
            local_id,
            full_id: Uuid::from_u128(local_id as u128),
            parent_id: 0,
            pcode,
            state: 0,
            crc: 0,
            material: 3,
            click_action: 0,
            scale: Vec3::ONE,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            update_flags: 0,
            owner_id: Uuid::nil(),
            volume: VolumeParams::default(),
            texture_entry: None,
            extra: ExtraParams::default(),
            name_values: String::new(),
            text: text.to_owned(),
            text_color: [255; 4],
            media_url: String::new(),
            tree_species: None,
            texture_anim: None,
            foot_plane: None,
            particles: Default::default(),
            sound: Default::default(),
        }
    }

    #[test]
    fn flexible_path_simulates_without_optional_flexible_parameters() {
        use aurora_prim::params::{LL_PCODE_PATH_FLEXIBLE, LL_PCODE_VOLUME};

        let mut flexible = update(1, LL_PCODE_VOLUME, "");
        flexible.volume.path.curve_type = LL_PCODE_PATH_FLEXIBLE;
        let flexible = Object::from_update(1, flexible);
        assert!(flexible.has_flexible_path());
        assert!(flexible.is_flexible());

        let mut rigid = update(2, LL_PCODE_VOLUME, "");
        rigid.volume.path.curve_type = aurora_prim::params::LL_PCODE_PATH_LINE;
        let rigid = Object::from_update(1, rigid);
        assert!(!rigid.has_flexible_path());
        assert!(!rigid.is_flexible());

        let mut sculpt = update(3, LL_PCODE_VOLUME, "");
        sculpt.volume.path.curve_type = LL_PCODE_PATH_FLEXIBLE;
        sculpt.volume.sculpt = Some(aurora_prim::params::SculptParams::default());
        let sculpt = Object::from_update(1, sculpt);
        assert!(sculpt.has_flexible_path());
        assert!(!sculpt.is_flexible());

        let mut mesh = update(4, LL_PCODE_VOLUME, "");
        mesh.volume.path.curve_type = LL_PCODE_PATH_FLEXIBLE;
        mesh.volume.sculpt = Some(aurora_prim::params::SculptParams {
            texture: Uuid::nil(),
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        });
        let mesh = Object::from_update(1, mesh);
        assert!(mesh.has_flexible_path());
        assert!(!mesh.is_flexible());
    }

    #[test]
    fn full_update_without_flex_params_keeps_existing_values_only_while_path_stays_flexible() {
        use aurora_prim::params::{LL_PCODE_PATH_FLEXIBLE, LL_PCODE_VOLUME};

        let mut initial = update(1, LL_PCODE_VOLUME, "");
        initial.volume.path.curve_type = LL_PCODE_PATH_FLEXIBLE;
        initial.extra.flexible = Some(crate::build::edits::FLEX_DEFAULT);
        let mut object = Object::from_update(1, initial);
        let saved = object.extra.flexible;

        let mut omitted = update(1, LL_PCODE_VOLUME, "");
        omitted.volume.path.curve_type = LL_PCODE_PATH_FLEXIBLE;
        object.apply_full(omitted);
        assert_eq!(object.extra.flexible, saved);

        let mut explicit = update(1, LL_PCODE_VOLUME, "");
        explicit.volume.path.curve_type = LL_PCODE_PATH_FLEXIBLE;
        let mut changed = crate::build::edits::FLEX_DEFAULT;
        changed.tension += 0.5;
        explicit.extra.flexible = Some(changed);
        object.apply_full(explicit);
        assert_eq!(
            object.extra.flexible,
            Some(changed),
            "an explicit update replaces the retained values"
        );

        let mut rigid = update(1, LL_PCODE_VOLUME, "");
        rigid.volume.path.curve_type = aurora_prim::params::LL_PCODE_PATH_LINE;
        object.apply_full(rigid);
        assert_eq!(object.extra.flexible, None);
    }

    #[test]
    fn avatars_and_texted_objects_are_listed_without_a_walk() {
        use aurora_prim::params::{LL_PCODE_LEGACY_AVATAR as AVATAR, LL_PCODE_VOLUME as PRIM};
        let ids = |it: &mut dyn Iterator<Item = (usize, &Object)>| it.map(|(_, o)| o.key.local_id).collect::<Vec<_>>();
        let mut s = ObjectStore::default();
        s.upsert(1, update(10, PRIM, ""));
        s.upsert(1, update(11, AVATAR, ""));
        s.upsert(1, update(12, PRIM, "Vendor"));
        // an avatar's own text is not a hover text
        s.upsert(1, update(13, AVATAR, "ignored"));
        // right before the first refresh, and the same after it
        for refreshed in [false, true] {
            if refreshed {
                s.refresh_labelled();
                assert!(s.label_changes.list.is_empty());
            }
            assert_eq!(ids(&mut s.avatars()), [11, 13], "refreshed: {refreshed}");
            assert_eq!(ids(&mut s.texted()), [12], "refreshed: {refreshed}");
        }
        // changes through `get_mut` and full updates are seen at once: a
        // text set, a text cleared, an avatar gone
        let plain = s.index_of(&ObjKey { region: 1, local_id: 10 }).unwrap();
        s.get_mut(plain).unwrap().text = "Open".into();
        s.upsert(1, update(12, PRIM, ""));
        s.remove(&ObjKey { region: 1, local_id: 11 });
        assert_eq!(ids(&mut s.avatars()), [13]);
        assert_eq!(ids(&mut s.texted()), [10]);
        // the freed slot goes to a prim: it is not taken for the avatar
        let reused = s.upsert(1, update(14, PRIM, ""));
        assert_eq!(s.get(reused).unwrap().key.local_id, 14);
        assert_eq!(ids(&mut s.avatars()), [13]);
        s.refresh_labelled();
        assert_eq!(ids(&mut s.avatars()), [13]);
        assert_eq!(ids(&mut s.texted()), [10]);
        assert_eq!((s.avatar_slots.len(), s.texted_slots.len()), (1, 1));
        // a region left takes its objects out of the lists
        s.remove_region(1, &[]);
        s.refresh_labelled();
        assert_eq!(s.avatars().count() + s.texted().count(), 0);
        assert!(s.avatar_slots.is_empty() && s.texted_slots.is_empty());
    }

    #[test]
    fn the_prims_of_the_maps_are_listed_without_a_walk() {
        use aurora_prim::params::{LL_PCODE_LEGACY_AVATAR as AVATAR, LL_PCODE_VOLUME as PRIM};
        let ids = |s: &ObjectStore| s.mapped().map(|(_, o)| o.key.local_id).collect::<Vec<_>>();
        let sized = |local_id: u32, scale: f32, flags: u32| {
            let mut u = update(local_id, PRIM, "");
            u.scale = Vec3::splat(scale);
            u.update_flags = flags;
            u
        };
        let mut s = ObjectStore::default();
        // someone's small prim, their large one, our small one, a scripted
        // one, an avatar, and a large prim that is worn
        // (too small to be drawn as a part of a large object, too)
        s.upsert(1, sized(10, 0.5, 0));
        s.upsert(1, sized(11, 6.0, 0));
        s.upsert(1, sized(12, 0.5, crate::ui::context::flags::OBJECT_YOU_OWNER));
        s.upsert(1, sized(13, 0.5, crate::ui::context::flags::SCRIPTED));
        s.upsert(1, update(14, AVATAR, ""));
        let mut worn = sized(15, 6.0, 0);
        worn.state = 5;
        s.upsert(1, worn);
        // right before the first refresh, and the same after it
        assert_eq!(ids(&s), [11, 12, 13]);
        let before = s.mapped_revision();
        s.refresh_labelled();
        assert_eq!(ids(&s), [11, 12, 13]);
        let listed = s.mapped_revision();
        assert_ne!(before, listed);
        // what the maps do not draw changes nothing for them
        let (small, avatar) = (
            s.index_of(&ObjKey { region: 1, local_id: 10 }),
            s.index_of(&ObjKey { region: 1, local_id: 14 }),
        );
        s.get_mut(small.unwrap()).unwrap().position.x = 4.0;
        s.get_mut(avatar.unwrap()).unwrap().position.x = 4.0;
        s.refresh_labelled();
        assert_eq!(s.mapped_revision(), listed);
        // nor does an update of a listed prim that moves nothing: a hover
        // text, a colour, a texture
        let large = s.index_of(&ObjKey { region: 1, local_id: 11 }).unwrap();
        s.get_mut(large).unwrap().text = "open".into();
        s.refresh_labelled();
        assert_eq!(s.mapped_revision(), listed);
        // a listed prim that moves, turns or changes its kind does
        s.get_mut(large).unwrap().position.x = 4.0;
        s.refresh_labelled();
        let moved = s.mapped_revision();
        assert_eq!((moved.0 != listed.0, moved.1), (true, listed.1));
        s.get_mut(large).unwrap().rotation = Quat::from_rotation_z(1.0);
        s.refresh_labelled();
        let turned = s.mapped_revision();
        assert_ne!(turned.0, moved.0);
        s.get_mut(large).unwrap().update_flags |= crate::build::edits::FLAGS_PHANTOM;
        s.refresh_labelled();
        let phantom = s.mapped_revision();
        assert_ne!(phantom.0, turned.0);
        // someone's small scripted prim is there for its kind only: it has
        // its own count, which a map without that option does not follow
        let scripted = s.index_of(&ObjKey { region: 1, local_id: 13 }).unwrap();
        s.get_mut(scripted).unwrap().position.x = 4.0;
        s.refresh_labelled();
        let kind = s.mapped_revision();
        assert_eq!((kind.0, kind.1 != phantom.1), (phantom.0, true));
        // a small root moves the large prim linked to it
        let mut child = sized(16, 6.0, 0);
        child.parent_id = 10;
        s.upsert(1, child);
        s.refresh_labelled();
        let linked = s.mapped_revision();
        s.get_mut(small.unwrap()).unwrap().position.x = 8.0;
        s.refresh_labelled();
        assert_ne!(s.mapped_revision().0, linked.0);
        // a prim shrunk leaves the list, one that left the world too
        s.get_mut(large).unwrap().scale = Vec3::ONE;
        s.remove(&ObjKey { region: 1, local_id: 13 });
        assert_eq!(ids(&s), [12, 16]);
        s.refresh_labelled();
        assert_eq!(ids(&s), [12, 16]);
        assert_eq!(s.mapped_slots.len(), 2);
        s.remove_region(1, &[]);
        s.refresh_labelled();
        assert!(s.mapped_slots.is_empty() && s.mapped().next().is_none());
    }

    #[test]
    fn the_parts_of_a_large_object_are_on_the_maps() {
        use aurora_prim::params::LL_PCODE_VOLUME as PRIM;
        let ids = |s: &ObjectStore| s.mapped().map(|(_, o)| o.key.local_id).collect::<Vec<_>>();
        let part = |local_id: u32, parent_id: u32, at: f32, scale: Vec3| {
            let mut u = update(local_id, PRIM, "");
            (u.parent_id, u.position, u.scale) = (parent_id, Vec3::new(at, 0.0, 0.0), scale);
            u
        };
        let (wall, knob) = (Vec3::new(4.0, 0.2, 3.0), Vec3::splat(0.3));
        let mut s = ObjectStore::default();
        // someone's house: a floor of 3 m and two walls 6 m apart, none
        // large alone, and a door knob; the floor and one wall are 6 m
        s.upsert(1, part(20, 0, 0.0, Vec3::new(3.0, 3.0, 0.2)));
        s.upsert(1, part(21, 20, 1.0, wall));
        s.refresh_labelled();
        assert!(ids(&s).is_empty());
        let small = s.mapped_revision();
        s.upsert(1, part(22, 20, -5.0, wall));
        s.upsert(1, part(23, 20, 1.0, knob));
        s.refresh_labelled();
        assert_eq!(ids(&s), [20, 21, 22]);
        let large = s.mapped_revision();
        assert_ne!(large.0, small.0);
        // a table and its chair linked together stay off the maps, and so
        // does a wall as long that is linked to nothing
        s.upsert(1, part(30, 0, 40.0, Vec3::splat(1.0)));
        s.upsert(1, part(31, 30, 1.0, Vec3::splat(1.0)));
        s.upsert(1, part(32, 0, 60.0, wall));
        s.refresh_labelled();
        assert_eq!(ids(&s), [20, 21, 22]);
        assert_eq!(s.mapped_revision(), large);
        // what an avatar wears never counts, however far apart
        let mut worn = part(41, 40, 9.0, wall);
        worn.state = 5;
        let mut wearer = part(40, 0, 80.0, wall);
        wearer.state = 5;
        s.upsert(1, wearer);
        s.upsert(1, worn);
        s.refresh_labelled();
        assert_eq!(ids(&s), [20, 21, 22]);
        // the house's root moves its parts; a wall brought back in makes
        // it small again, and its prims leave the maps
        let root = s.index_of(&ObjKey { region: 1, local_id: 20 }).unwrap();
        s.get_mut(root).unwrap().position.x = 3.0;
        s.refresh_labelled();
        assert_ne!(s.mapped_revision().0, large.0);
        let far = s.index_of(&ObjKey { region: 1, local_id: 22 }).unwrap();
        s.get_mut(far).unwrap().position.x = 1.0;
        s.refresh_labelled();
        assert!(ids(&s).is_empty() && s.mapped_slots.is_empty());
        // and it leaves with its root
        s.get_mut(far).unwrap().position.x = -5.0;
        s.refresh_labelled();
        assert_eq!(ids(&s), [20, 21, 22]);
        s.remove(&ObjKey { region: 1, local_id: 20 });
        s.refresh_labelled();
        assert!(ids(&s).is_empty());
    }

    #[test]
    fn particle_and_sound_changes_are_listed_without_a_walk() {
        use aurora_prim::params::LL_PCODE_VOLUME as PRIM;
        let taken = |s: &mut ObjectStore, particles: bool| {
            let mut out = Vec::new();
            if particles {
                s.take_particle_changes(&mut out);
            } else {
                s.take_sound_changes(&mut out);
            }
            out
        };
        let with = |local_id: u32, particles: ParticleUpdate| ObjectUpdate {
            particles,
            ..update(local_id, PRIM, "")
        };
        let mut s = ObjectStore::default();
        let plain = s.upsert(1, with(10, ParticleUpdate::Keep));
        let emitter = s.upsert(1, with(11, ParticleUpdate::Set(vec![1, 2, 3])));
        // every full update carries the attached sound; only one a particle
        // system
        assert_eq!(taken(&mut s, true), [emitter]);
        assert_eq!(taken(&mut s, false), [plain, emitter]);
        // what the managers have not handled yet stays listed once, whatever
        // touches the object meanwhile
        s.touch(emitter);
        s.get_mut(emitter).unwrap().text = "x".into();
        assert_eq!(taken(&mut s, true), [emitter]);
        assert_eq!(taken(&mut s, false), [emitter]);
        // handled: no longer listed, until the next change
        for idx in [plain, emitter] {
            let o = s.get_mut_untracked(idx).unwrap();
            o.particle_update = None;
            o.sound_update = false;
        }
        s.touch(emitter);
        s.touch(plain);
        assert!(taken(&mut s, true).is_empty() && taken(&mut s, false).is_empty());
        // a system stopped by an update that keeps the object, a full update
        // without particles
        s.upsert(1, with(11, ParticleUpdate::Clear));
        s.upsert(1, with(10, ParticleUpdate::Keep));
        assert_eq!(taken(&mut s, true), [emitter]);
        assert_eq!(taken(&mut s, false), [emitter, plain]);
        // a slot freed and filled again before the managers ran: listed once
        s.remove(&ObjKey { region: 1, local_id: 11 });
        let reused = s.upsert(1, with(12, ParticleUpdate::Set(vec![4])));
        assert_eq!(reused, emitter);
        assert_eq!(taken(&mut s, true), [emitter]);
        assert!(s.get(reused).unwrap().particle_update.is_some());
    }

    #[test]
    fn new_objects_are_arrivals_until_settled() {
        use aurora_prim::params::{LL_PCODE_LEGACY_AVATAR as AVATAR, LL_PCODE_VOLUME as PRIM};
        let mut s = ObjectStore::default();
        let prim = s.upsert(1, update(10, PRIM, ""));
        let avatar = s.upsert(1, update(11, AVATAR, ""));
        // an avatar is never put off
        assert!(s.is_arrival(prim) && !s.is_arrival(avatar) && !s.is_arrival(999));
        // updated again before its first sync: still new
        s.upsert(1, update(10, PRIM, "text"));
        assert!(s.is_arrival(prim));
        s.settle(prim);
        s.settle(999);
        assert!(!s.is_arrival(prim));
        // an update of a known object does not make it new again
        s.upsert(1, update(10, PRIM, ""));
        assert!(!s.is_arrival(prim));
        // removed before its first sync: the slot is no arrival, until a
        // new object takes it
        let gone = s.upsert(1, update(12, PRIM, ""));
        s.remove(&ObjKey { region: 1, local_id: 12 });
        assert!(!s.is_arrival(gone));
        let again = s.upsert(1, update(13, AVATAR, ""));
        assert_eq!(again, gone);
        assert!(!s.is_arrival(again));
        s.remove(&ObjKey { region: 1, local_id: 13 });
        let again = s.upsert(1, update(14, PRIM, ""));
        assert!(again == gone && s.is_arrival(again));
    }

    /// The animation as a full update carries it, and its texture entry.
    fn still_update(a: TextureAnim, te: &Arc<TextureEntry>) -> ObjectUpdate {
        let mut u = update(1, PRIM, "");
        u.texture_anim = Some(a);
        u.texture_entry = Some(te.clone());
        u
    }

    /// Every face showing one cell of a 4 x 4 sheet.
    fn cell(offset: [f32; 2]) -> Arc<TextureEntry> {
        let mut te = TextureEntry::default();
        for f in &mut te.faces {
            (f.scale_s, f.scale_t) = (0.25, 0.25);
            [f.offset_s, f.offset_t] = offset;
        }
        Arc::new(te)
    }

    fn face_xform(o: &Object, face: usize) -> ([f32; 2], [f32; 2], f32) {
        let f = o.te.as_ref().expect("texture entry").face(face);
        ([f.scale_s, f.scale_t], [f.offset_s, f.offset_t], f.rotation)
    }

    fn terse_te(o: &Object, te: Arc<TextureEntry>) -> TerseUpdate {
        TerseUpdate {
            local_id: 1,
            state: o.state,
            is_avatar: false,
            foot_plane: None,
            position: o.position,
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            rotation: o.rotation,
            angular_velocity: Vec3::ZERO,
            texture_entry: Some(te),
        }
    }

    /// A sprite avatar (#6157): the script leaves
    /// llSetTextureAnim(ANIM_ON | LOOP, ALL_SIDES, 0, 0, 0, 0.0, 0.0) on and
    /// moves the texture itself.
    #[test]
    fn a_script_moves_its_texture_over_an_animation_left_on_at_rate_0() {
        // the grid of 0 as a full update reads it, then a compressed one
        for grid in [1, 0] {
            let still = TextureAnim {
                size_x: grid,
                size_y: grid,
                length: 0.0,
                ..anim(TextureAnim::ON | TextureAnim::LOOP, 0.0)
            };
            let first = cell([-0.375, 0.375]);
            let mut o = Object::from_update(1, still_update(still, &first));
            // the frame shows once, until the script's next change
            let whole = if grid == 1 { [1.0, 1.0] } else { [0.25, 0.25] };
            assert_eq!(face_xform(&o, 0), (whole, [0.0, 0.0], 0.0));
            // the received entry is shared (cache): never written to
            assert_eq!(first.face(0).offset_s, -0.375);

            for offset in [[-0.125, 0.375], [-0.375, 0.375], [0.125, -0.125]] {
                o.material_dirty = false;
                o.apply_terse(&terse_te(&o, cell(offset)));
                assert!(o.material_dirty);
                assert_eq!(face_xform(&o, 5), ([0.25, 0.25], offset, 0.0));
            }
            // a full update sends the same animation again (hover text, worn
            // again…), its grid read either way
            for (again, offset) in [(1, [0.375, 0.125]), (0, [0.125, 0.125])] {
                let same = TextureAnim {
                    size_x: again,
                    size_y: again,
                    ..still
                };
                o.apply_full(still_update(same, &cell(offset)));
                assert_eq!(face_xform(&o, 0), ([0.25, 0.25], offset, 0.0));
            }
        }
    }

    #[test]
    fn a_still_frame_shows_until_the_next_texture_entry() {
        // llSetTextureAnim(ANIM_ON, 2, 4, 4, 5, 1, 0): frame 5 on face 2
        let frame = |n: f32| TextureAnim {
            face: 2,
            size_x: 4,
            size_y: 4,
            start: n,
            ..anim(TextureAnim::ON, 0.0)
        };
        let te = Arc::new(TextureEntry::default());
        let plain = ([1.0, 1.0], [0.0, 0.0], 0.0);
        let mut o = Object::from_update(1, still_update(frame(5.0), &te));
        assert_eq!(face_xform(&o, 2), ([0.25, 0.25], [-0.125, 0.125], 0.0));
        assert_eq!(face_xform(&o, 1), plain, "the other faces stay");
        // a motion report without a texture entry keeps it
        let mut moved = terse_te(&o, te.clone());
        moved.texture_entry = None;
        o.apply_terse(&moved);
        assert_eq!(face_xform(&o, 2).1, [-0.125, 0.125]);
        // another frame, with the same texture entry
        o.apply_full(still_update(frame(6.0), &te));
        assert_eq!(face_xform(&o, 2).1, [0.125, 0.125]);
        // a copy keeps what is shown, and does not draw the frame again
        assert_eq!(o.copied_tex_anim(), None);
        // the same one again: the texture entry, as the reference viewers
        o.apply_full(still_update(frame(6.0), &te));
        assert_eq!(face_xform(&o, 2), plain);
        // but not when we asked for it, or knew it from the cache
        o.apply_full(still_update(frame(5.0), &te));
        for from_cache in [false, true] {
            (o.saved, o.asked_again) = (from_cache, (!from_cache).then(Instant::now));
            o.apply_full(still_update(frame(5.0), &te));
            assert_eq!(face_xform(&o, 2).1, [-0.125, 0.125]);
        }
        // (what its script or an edit changed meanwhile shows)
        for from_cache in [false, true] {
            let changed = cell([0.375, -0.375]);
            (o.saved, o.asked_again) = (from_cache, (!from_cache).then(Instant::now));
            o.apply_full(still_update(frame(5.0), &changed));
            assert_eq!(face_xform(&o, 2).1, [0.375, -0.375]);
            o.apply_full(still_update(frame(6.0), &te));
            o.apply_full(still_update(frame(5.0), &te));
            assert_eq!(face_xform(&o, 2).1, [-0.125, 0.125]);
        }
        // (once: the next one is the region's own)
        o.apply_full(still_update(frame(5.0), &te));
        assert_eq!(face_xform(&o, 2), plain);
        // off, then on again: the frame is new
        o.apply_full(still_update(TextureAnim { mode: 0, ..frame(6.0) }, &te));
        assert_eq!(face_xform(&o, 2), plain);
        o.apply_full(still_update(frame(6.0), &te));
        assert_eq!(face_xform(&o, 2).1, [0.125, 0.125]);
    }

    #[test]
    fn an_update_received_before_the_request_is_not_its_answer() {
        let still = TextureAnim {
            size_x: 4,
            size_y: 4,
            start: 5.0,
            ..anim(TextureAnim::ON, 0.0)
        };
        let te = Arc::new(TextureEntry::default());
        let mut store = ObjectStore::default();
        let now = Instant::now();
        let idx = store.upsert_at(1, still_update(still, &te), Some(now), now);
        store.asked_again(1, &[1]);
        // queued before the request, with another frame; then the answer
        let next = TextureAnim { start: 6.0, ..still };
        store.upsert_at(1, still_update(next, &te), Some(now), Instant::now());
        let later = Instant::now() + std::time::Duration::from_millis(1);
        for (offset, what) in [([0.125, 0.125], "the answer"), ([0.0, 0.0], "the region's own")] {
            store.upsert_at(1, still_update(next, &te), Some(later), later);
            assert_eq!(face_xform(store.get(idx).unwrap(), 0).1, offset, "{what}");
        }
    }

    #[test]
    fn a_smooth_still_frame_with_a_grid_of_1_is_not_one_without_a_grid() {
        let smooth = |grid| TextureAnim {
            size_x: grid,
            size_y: grid,
            ..anim(SMOOTH_ON, 0.0)
        };
        let te = cell([0.125, 0.125]);
        let mut o = Object::from_update(1, still_update(smooth(0), &te));
        assert_eq!(face_xform(&o, 0).0, [0.25, 0.25]);
        o.apply_full(still_update(smooth(1), &te));
        assert_eq!(face_xform(&o, 0).0, [1.0, 1.0]);
    }

    #[test]
    fn a_still_rotation_keeps_the_offsets_and_gives_way_to_the_script() {
        // a leftover ROTATE at rate 0 no longer pins the texture (#3405)
        let turned = TextureAnim {
            start: 0.5,
            ..anim(TextureAnim::ON | TextureAnim::SMOOTH | TextureAnim::ROTATE, 0.0)
        };
        let mut o = Object::from_update(1, still_update(turned, &cell([0.125, 0.125])));
        assert_eq!(face_xform(&o, 0), ([0.25, 0.25], [0.125, 0.125], 0.5));
        let mut te = TextureEntry::default();
        te.faces[0].rotation = 1.25;
        let te = Arc::new(te);
        o.apply_terse(&terse_te(&o, te.clone()));
        assert_eq!(face_xform(&o, 0).2, 1.25);
        // the script's own stays when we ask for the object again
        o.asked_again = Some(Instant::now());
        o.apply_full(still_update(turned, &te));
        assert_eq!(face_xform(&o, 0).2, 1.25);
    }

    #[test]
    fn a_moving_animation_never_touches_the_texture_entry() {
        let te = cell([0.125, 0.125]);
        for a in [anim(SMOOTH_ON, 0.25), anim(TextureAnim::ON, -1.0), anim(TextureAnim::LOOP, 0.0)] {
            let mut o = Object::from_update(1, still_update(a, &te));
            o.apply_full(still_update(TextureAnim { start: 3.0, ..a }, &te));
            assert_eq!(o.te.as_ref(), Some(&te));
            assert!(o.copied_tex_anim().is_some());
        }
        // a smooth animation stopped at rate 0 stays where it was
        let mut o = Object::from_update(1, still_update(anim(SMOOTH_ON, 0.25), &te));
        o.tex_anim_clock.phase = 0.4;
        let stopped = TextureAnim {
            size_x: 0,
            size_y: 0,
            ..anim(SMOOTH_ON, 0.0)
        };
        o.apply_full(still_update(stopped, &te));
        assert!((face_xform(&o, 0).1[0] - 0.4).abs() < 0.05);
    }

    #[test]
    fn tex_anim_clock_follows_firestorm() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(4);
        let clock = TexAnimClock { start: t0, phase: 0.5 };
        // a smooth animation carries on: 0.5 + 4 s * 0.25
        let c = TexAnimClock::after_update(Some((&anim(SMOOTH_ON, 0.25), &clock)), &anim(SMOOTH_ON, 1.0), t1);
        assert_eq!(c.start, t1);
        assert!((c.phase - 1.5).abs() < 1e-5);
        // a non-smooth one restarts
        let c = TexAnimClock::after_update(Some((&anim(SMOOTH_ON, 0.25), &clock)), &anim(TextureAnim::ON, 1.0), t1);
        assert_eq!(c.phase, 0.0);
        // smooth after an animation that was off: from 0
        let c = TexAnimClock::after_update(Some((&anim(TextureAnim::SMOOTH, 0.25), &clock)), &anim(SMOOTH_ON, 1.0), t1);
        assert_eq!(c.phase, 0.0);
        // smooth after a non-smooth one: its elapsed counter (mLastTime)
        let frames = TexAnimClock { start: t0, phase: 0.0 };
        let c = TexAnimClock::after_update(Some((&anim(TextureAnim::ON, 2.0), &frames)), &anim(SMOOTH_ON, 1.0), t1);
        assert!((c.phase - 8.0).abs() < 1e-5);
        // new animation
        let c = TexAnimClock::after_update(None, &anim(SMOOTH_ON, 1.0), t1);
        assert_eq!((c.start, c.phase), (t1, 0.0));
    }

    use aurora_prim::params::{LL_PCODE_LEGACY_AVATAR as AVATAR, LL_PCODE_VOLUME as PRIM};

    #[test]
    fn a_ridden_root_is_damped_every_frame_like_the_legacy_viewer() {
        let mut s = ObjectStore::default();
        let mut car = update(5, PRIM, "");
        car.velocity = Vec3::X * 10.0;
        let car = s.upsert(1, car);
        // the rider sits on a child prim: the linkset's root is damped
        let mut door = update(6, PRIM, "");
        door.parent_id = 5;
        s.upsert(1, door);
        let mut rider = update(10, AVATAR, "");
        rider.parent_id = 6;
        let rider = s.upsert(1, rider);
        let mut cart = update(20, PRIM, "");
        cart.velocity = Vec3::X * 10.0;
        let cart = s.upsert(1, cart);
        let mut chair = update(30, PRIM, "");
        chair.position = Vec3::Y * 3.0;
        let chair = s.upsert(1, chair);
        let mut sitter = update(31, AVATAR, "");
        sitter.parent_id = 30;
        s.upsert(1, sitter);
        let mut now = Instant::now();
        let dt = 1.0 / 60.0;
        let frames = |s: &mut ObjectStore, now: &mut Instant, n: u32, selected: bool| {
            for _ in 0..n {
                *now += Duration::from_secs_f32(dt);
                s.advance_motion(1, f64::from(dt));
                s.damp_seats(*now, dt, |k| selected && k.local_id == 5);
            }
        };
        let drawn = |s: &ObjectStore, idx: usize, now: Instant| s.predicted(s.get(idx).expect("object"), now);
        frames(&mut s, &mut now, 60, false);
        // nobody rides the cart: where its motion takes it; the car follows
        // its own a constant 0.78 m behind at 10 m/s (0.06 s half-life)
        near(drawn(&s, cart, now).0, Vec3::X * 10.0);
        let car_x = drawn(&s, car, now).0.x;
        assert!((car_x - 9.215).abs() < 0.02, "{car_x}");
        // the chair at rest is not moving: the scene does not place it again
        assert!(!s.get(chair).expect("chair").has_motion());
        near(drawn(&s, chair, now).0, Vec3::Y * 3.0);
        // a collision: thrown back and turned, then still; no jump on screen
        let mut hit = terse(5, Vec3::X * 9.0, Vec3::ZERO);
        (hit.is_avatar, hit.rotation) = (false, Quat::from_rotation_z(0.5));
        s.apply_terse_at(car, &hit, Some(now), now);
        near(drawn(&s, car, now).0, Vec3::X * car_x);
        frames(&mut s, &mut now, 1, false);
        let (position, rotation) = drawn(&s, car, now);
        assert!(position.distance(Vec3::X * car_x) < 0.05, "{position}");
        assert!(rotation.angle_between(Quat::IDENTITY) < 0.1, "{rotation}");
        frames(&mut s, &mut now, 60, false);
        near(drawn(&s, car, now).0, Vec3::X * 9.0);
        assert!(!s.get(car).expect("car").has_motion(), "settled");
        // selected in the build tools: drawn where it is
        let mut push = terse(5, Vec3::X * 9.0, Vec3::X * 10.0);
        push.is_avatar = false;
        s.apply_terse_at(car, &push, Some(now), now);
        frames(&mut s, &mut now, 30, true);
        near(drawn(&s, car, now).0, Vec3::X * 14.0);
        frames(&mut s, &mut now, 30, false);
        assert!(drawn(&s, car, now).0.x < 18.9, "damped again");
        // the rider stands up: the car fades on from where it is drawn
        let before = drawn(&s, car, now).0;
        let mut standing = update(10, AVATAR, "");
        standing.position = Vec3::new(19.0, 2.0, 0.0);
        s.upsert(1, standing);
        assert_eq!(s.get(rider).expect("rider").parent_id, 0);
        frames(&mut s, &mut now, 1, false);
        let after = drawn(&s, car, now).0;
        assert!(after.x > before.x && after.x - before.x < 0.4, "{before} -> {after}");
        frames(&mut s, &mut now, 60, false);
        // 121 frames at 10 m/s since the push from 9 m
        let x = drawn(&s, car, now).0.x;
        assert!((x - (9.0 + 10.0 * 121.0 * dt)).abs() < 0.01, "{x}");
    }

    /// `id` under another local id, as another region sends it.
    fn resent(id: u32, local_id: u32, parent_id: u32, pcode: u8) -> ObjectUpdate {
        let mut u = update(local_id, pcode, "");
        u.full_id = Uuid::from_u128(id as u128);
        u.parent_id = parent_id;
        u
    }

    /// An avatar (10) wearing a prim (11) with a linked prim (12), in region 1.
    fn dressed() -> (ObjectStore, usize, usize, usize) {
        let mut s = ObjectStore::default();
        let avatar = s.upsert(1, update(10, AVATAR, ""));
        let worn = s.upsert(1, resent(11, 11, 10, PRIM));
        let linked = s.upsert(1, resent(12, 12, 11, PRIM));
        s.take_rekeyed();
        (s, avatar, worn, linked)
    }

    fn key(region: RegionHandle, local_id: u32) -> ObjKey {
        ObjKey { region, local_id }
    }

    #[test]
    fn additions_exclude_updates_and_renumbering_and_distinguish_scenery_roots() {
        let (mut s, ..) = dressed();
        assert_eq!(s.take_additions(), [3, 0]);
        s.upsert(1, update(20, PRIM, ""));
        s.upsert(1, update(20, PRIM, ""));
        s.upsert(1, resent(21, 21, 20, PRIM));
        s.upsert(2, resent(20, 42, 0, PRIM));
        assert_eq!(s.take_additions(), [2, 1]);
        assert_eq!(s.take_additions(), [0, 0]);
    }

    #[test]
    fn object_coming_from_another_region_keeps_its_slot_and_what_hangs_from_it() {
        let (mut s, avatar, worn, linked) = dressed();
        // the avatar crosses to region 2, which sends it first
        assert_eq!(s.upsert(2, resent(10, 50, 0, AVATAR)), avatar);
        assert_eq!(s.get(avatar).expect("avatar").key, key(2, 50));
        assert!(s.removed_slots.is_empty(), "nothing was destroyed");
        assert_eq!(s.index_of(&key(1, 10)), None);
        assert_eq!(s.take_rekeyed(), [(key(1, 10), key(2, 50))]);
        // what it wears follows it, under the key it had
        assert_eq!(s.children_of(&key(2, 50)), [worn]);
        let w = s.get(worn).expect("worn");
        assert_eq!((w.key, w.parent_key()), (key(1, 11), Some(key(2, 50))));
        assert_eq!(s.parent_of(w), Some(avatar));
        // the region left asks to remove the avatar: no longer its object
        s.remove(&key(1, 10));
        assert!(s.get(avatar).is_some());
        // region 2 sends the worn prim, then its linked prim
        assert_eq!(s.upsert(2, resent(11, 51, 50, PRIM)), worn);
        assert_eq!(s.children_of(&key(2, 50)), [worn]);
        assert_eq!(s.children_of(&key(2, 51)), [linked]);
        assert_eq!(s.get(linked).expect("linked").parent_key(), Some(key(2, 51)));
        assert_eq!(s.upsert(2, resent(12, 52, 51, PRIM)), linked);
        assert_eq!(s.children_of(&key(2, 51)), [linked]);
        assert_eq!(s.count, 3);
        assert!(s.removed_slots.is_empty());
    }

    #[test]
    fn worn_object_sent_before_its_avatar_joins_it_again() {
        let (mut s, avatar, worn, _) = dressed();
        // region 2 sends the worn prim before the avatar it hangs from
        assert_eq!(s.upsert(2, resent(11, 51, 50, PRIM)), worn);
        assert!(s.children_of(&key(1, 10)).is_empty());
        assert_eq!(s.parent_of(s.get(worn).expect("worn")), None);
        assert_eq!(s.upsert(2, resent(10, 50, 0, AVATAR)), avatar);
        assert_eq!(s.children_of(&key(2, 50)), [worn]);
        assert_eq!(s.parent_of(s.get(worn).expect("worn")), Some(avatar));
    }

    #[test]
    fn renumbered_object_takes_its_children_along() {
        let (mut s, avatar, worn, _) = dressed();
        assert_eq!(s.upsert(1, resent(10, 60, 0, AVATAR)), avatar);
        assert_eq!(s.children_of(&key(1, 60)), [worn]);
        assert_eq!(s.parent_of(s.get(worn).expect("worn")), Some(avatar));
    }

    #[test]
    fn our_avatar_outlives_the_region_it_left() {
        let (mut s, avatar, worn, linked) = dressed();
        // it sat on a seat of region 1, next to another object
        let seat = s.upsert(1, update(30, PRIM, ""));
        s.upsert(1, resent(10, 10, 30, AVATAR));
        let other = s.upsert(1, update(40, PRIM, ""));
        assert_eq!(s.children_of(&key(1, 30)), [avatar]);
        // region 1 goes before region 2 has sent anything
        s.carry(avatar, 1, 2);
        let kept = s.subtree(avatar);
        assert_eq!(kept, [avatar, worn, linked]);
        s.remove_region(1, &kept);
        assert!(s.get(seat).is_none() && s.get(other).is_none());
        let a = s.get(avatar).expect("avatar");
        assert_eq!((a.key, a.parent_id), (key(2, CARRIED_LOCAL_ID), 0));
        assert_eq!(s.parent_of(s.get(worn).expect("worn")), Some(avatar));
        assert_eq!(s.parent_of(s.get(linked).expect("linked")), Some(worn));
        assert_eq!(s.count, 3);
        // region 2 sends it under its own id
        assert_eq!(s.upsert(2, resent(10, 50, 0, AVATAR)), avatar);
        assert_eq!(s.index_of(&key(2, CARRIED_LOCAL_ID)), None);
        assert_eq!(s.children_of(&key(2, 50)), [worn]);
        // an avatar already sent by region 2 is not carried again
        s.carry(avatar, 1, 2);
        assert_eq!(s.get(avatar).expect("avatar").key, key(2, 50));
    }

    #[test]
    fn scripted_stretches_keep_their_anchored_edge_at_every_frame_rate() {
        use std::time::Duration;
        for fps in [30, 60, 144] {
            for linked in [false, true] {
                let mut store = ObjectStore::default();
                let start = Instant::now();
                if linked {
                    store.upsert_at(1, update(100, PRIM, ""), Some(start), start);
                }
                let mut report = update(101, PRIM, "");
                report.parent_id = if linked { 100 } else { 0 };
                report.position = Vec3::Z;
                report.scale = Vec3::new(0.2, 0.2, 2.0);
                let idx = store.upsert_at(1, report.clone(), Some(start), start);
                let mut generation = 0;
                for frame in 1..=fps {
                    let at = start + Duration::from_secs_f64(frame as f64 / fps as f64);
                    let next_generation = frame * 10 / fps;
                    if next_generation != generation {
                        generation = next_generation;
                        let length = if generation % 2 == 0 { 2.0 } else { 0.6 };
                        report.scale.z = length;
                        report.position.z = length * 0.5;
                        store.upsert_at(1, report.clone(), Some(at), at);
                    }
                    drawable_frame(&mut store, 1.0 / fps as f32);
                    store.expire_corrections(at);
                    let o = store.get(idx).expect("prim");
                    assert_eq!(o.scale, report.scale, "reported dimensions must remain authoritative");
                    let centre = store.predicted(o, at).0;
                    let size = o.visual_scale_at(at);
                    assert!(
                        (centre.z - size.z * 0.5).abs() < 1e-5,
                        "fps={fps} linked={linked} frame={frame}: {centre:?} {size:?}"
                    );
                    // Rendering samples later than the frame scheduler too.
                    let later = at + Duration::from_millis(3);
                    let centre = store.predicted(o, later).0;
                    assert!((centre.z - o.visual_scale_at(later).z * 0.5).abs() < 1e-5);
                }
                drawable_frame(&mut store, 1.0);
                store.expire_corrections(start + Duration::from_secs(2));
                let o = store.get(idx).expect("settled prim");
                assert!(!o.has_motion());
                assert_eq!(o.visual_scale(), report.scale);
            }
        }
    }

    #[test]
    fn queued_scripted_reports_keep_the_full_visual_transition() {
        for fps in [30, 60, 144] {
            for lag_ms in [0, 100, 650] {
                for context in ["root", "child", "body_root", "hud_root", "hud_child"] {
                    for full in [false, true] {
                        let start = Instant::now();
                        let mut store = ObjectStore::default();
                        let mut report = update(21, PRIM, "");
                        match context {
                            "child" => {
                                store.upsert(1, update(20, PRIM, ""));
                                report.parent_id = 20;
                            }
                            "body_root" | "hud_root" | "hud_child" => {
                                store.upsert(1, update(10, AVATAR, ""));
                                let point: u8 = if context == "body_root" { 2 } else { 31 };
                                report.parent_id = 10;
                                report.state = point.rotate_left(4);
                                if context == "hud_child" {
                                    let mut root = update(20, PRIM, "");
                                    root.parent_id = 10;
                                    root.state = report.state;
                                    store.upsert(1, root);
                                    report.parent_id = 20;
                                    report.state = 0;
                                }
                            }
                            _ => {}
                        }
                        let idx = store.upsert_at(1, report.clone(), Some(start), start);
                        let applied = start + Duration::from_secs(1);
                        let lag = Duration::from_millis(lag_ms);
                        let apply = |store: &mut ObjectStore, report: &ObjectUpdate, at: Instant| {
                            if full {
                                store.upsert_at(1, report.clone(), Some(at - lag), at);
                            } else {
                                let mut packet = terse(21, report.position, Vec3::ZERO);
                                packet.is_avatar = false;
                                packet.state = report.state;
                                packet.rotation = report.rotation;
                                store.apply_terse_at(idx, &packet, Some(at - lag), at);
                            }
                        };
                        let sample = |store: &ObjectStore, at: Instant| {
                            let o = store.get(idx).expect("prim");
                            (store.predicted(o, at), o.visual_scale_at(at))
                        };
                        report.position = Vec3::X * 1.5;
                        report.rotation = Quat::from_rotation_z(1.2);
                        if full {
                            report.scale = Vec3::new(2.5, 1.0, 1.0);
                        }
                        apply(&mut store, &report, applied);
                        let snap = context == "hud_root";
                        let mut previous_elapsed = 0.0;
                        let mut expected_rotation = Quat::IDENTITY;
                        for elapsed in [0.0, 1.0 / fps as f32, 0.06] {
                            let at = applied + Duration::from_secs_f32(elapsed);
                            let dt = elapsed - previous_elapsed;
                            expected_rotation = if snap {
                                report.rotation
                            } else {
                                expected_rotation.lerp(report.rotation, 1.0 - 0.5_f32.powf(dt / 0.06))
                            };
                            drawable_frame(&mut store, dt);
                            previous_elapsed = elapsed;
                            store.expire_corrections(at);
                            let ((position, rotation), scale) = sample(&store, at);
                            let fraction = if snap { 1.0 } else { 1.0 - 0.5_f32.powf(elapsed / 0.06) };
                            near(position, report.position * fraction);
                            near(scale, Vec3::ONE.lerp(report.scale, fraction));
                            assert!(rotation.abs_diff_eq(expected_rotation, 1e-5));
                        }
                        // Reverse while the first correction is still visible. Measure
                        // its current pose, never rewind it to the packet receipt time.
                        let retarget = applied + Duration::from_millis(60);
                        let before = sample(&store, retarget);
                        report.position = Vec3::ZERO;
                        report.rotation = Quat::IDENTITY;
                        report.scale = Vec3::ONE;
                        apply(&mut store, &report, retarget);
                        let after = sample(&store, retarget);
                        if !snap {
                            near(after.0.0, before.0.0);
                            near(after.1, before.1);
                            assert!(after.0.1.abs_diff_eq(before.0.1, 1e-5));
                            drawable_frame(&mut store, 0.06);
                            let half = sample(&store, retarget + Duration::from_millis(60));
                            near(half.0.0, before.0.0 * 0.5);
                            near(half.1, before.1.lerp(Vec3::ONE, 0.5));
                        }
                        let settled = retarget + Duration::from_secs(1);
                        drawable_frame(&mut store, 1.0);
                        store.expire_corrections(settled);
                        assert_eq!(sample(&store, settled), ((Vec3::ZERO, Quat::IDENTITY), Vec3::ONE));
                        assert!(!store.get(idx).expect("settled prim").has_motion());
                    }
                }
            }
        }
    }

    #[test]
    fn scale_only_corrections_animate_and_local_edits_and_reparenting_snap() {
        use std::time::Duration;
        let start = Instant::now();
        let mut store = ObjectStore::default();
        let mut report = update(102, PRIM, "");
        report.scale = Vec3::ONE;
        let idx = store.upsert_at(1, report.clone(), Some(start), start);
        report.scale = Vec3::splat(2.0);
        store.upsert_at(1, report.clone(), Some(start), start);
        assert!(store.get(idx).expect("scaling").has_motion());
        drawable_frame(&mut store, 0.06);
        store.expire_corrections(start + Duration::from_millis(60));
        near(store.get(idx).expect("half scale").visual_scale(), Vec3::splat(1.5));
        // A terse movement update carries no scale and must not cancel it.
        store.apply_terse_at(
            idx,
            &terse(102, report.position, Vec3::ZERO),
            Some(start + Duration::from_millis(60)),
            start + Duration::from_millis(60),
        );
        drawable_frame(&mut store, 0.06);
        near(
            store.get(idx).expect("terse").visual_scale_at(start + Duration::from_millis(120)),
            Vec3::splat(1.75),
        );
        store.get_mut(idx).expect("edit").scale = Vec3::splat(3.0);
        near(store.get(idx).expect("edited").visual_scale(), Vec3::splat(3.0));
        drawable_frame(&mut store, 0.01);
        store.expire_corrections(start + Duration::from_millis(130));
        assert!(!store.get(idx).expect("edit cancelled correction").has_motion());
        report.parent_id = 999;
        report.scale = Vec3::splat(4.0);
        store.upsert_at(
            1,
            report.clone(),
            Some(start + Duration::from_millis(140)),
            start + Duration::from_millis(140),
        );
        assert_eq!(store.get(idx).expect("reparented").visual_scale(), report.scale);
        report.position = Vec3::X * 100.0;
        report.scale = Vec3::splat(5.0);
        store.upsert_at(
            1,
            report.clone(),
            Some(start + Duration::from_millis(150)),
            start + Duration::from_millis(150),
        );
        drawable_frame(&mut store, 1.0 / 60.0);
        let o = store.get(idx).expect("large jump");
        assert_eq!(store.predicted(o, start + Duration::from_millis(150)).0, report.position);
        assert_eq!(o.visual_scale(), report.scale);
    }

    /// #2328: a looping keyframed step put back at its first frame jumps
    /// there, as LLViewerObject::updateDrawable leaves a moving object
    /// undamped; the same gap on an object at rest still fades.
    #[test]
    fn a_moving_object_put_back_by_its_report_jumps_and_one_at_rest_fades() {
        use std::time::Duration;
        let start = Instant::now();
        let at = start + Duration::from_millis(500);
        let mut store = ObjectStore::default();
        for (local, speed, fades) in [(103, Vec3::Y, false), (104, Vec3::ZERO, true)] {
            let idx = store.upsert_at(1, update(local, PRIM, ""), Some(start), start);
            let o = store.get_mut(idx).expect("prim");
            let origin = o.position;
            // drawn half a metre along its path when the report puts it back
            o.position = origin + Vec3::Y * 0.5;
            store.apply_terse_at(idx, &terse(local, origin, speed), Some(at), at);
            let o = store.get(idx).expect("reported prim");
            assert_eq!(o.correction.is_some(), fades, "speed {speed:?}");
            let shown = store.predicted(o, at).0;
            if fades {
                assert!(shown.distance(origin) > 0.4, "an object at rest fades from where it was drawn");
            } else {
                near(shown, origin);
            }
        }
    }

    #[test]
    fn a_scripted_horizontal_move_is_not_cut_short_when_the_object_starts_falling() {
        let start = Instant::now();
        let mut store = ObjectStore::default();
        let mut report = update(210, PRIM, "");
        let idx = store.upsert_at(1, report.clone(), Some(start), start);
        report.position = Vec3::X * 1.5;
        store.upsert_at(1, report.clone(), Some(start), start);
        let falling = start + Duration::from_millis(80);
        drawable_frame(&mut store, 0.08);
        let before = store.predicted(store.get(idx).expect("moving prim"), falling).0;
        assert!(before.x > 0.0 && before.x < 1.4);
        report.position.z = -0.005;
        report.velocity = -Vec3::Z;
        report.update_flags |= crate::build::edits::FLAGS_USE_PHYSICS;
        store.upsert_at(1, report, Some(falling), falling);
        let after = store.predicted(store.get(idx).expect("falling prim"), falling).0;
        // LLViewerObject::updateDrawable leaves a drawable already on
        // ON_MOVE_LIST alone: the new velocity must not cancel its glide.
        assert!((after.x - before.x).abs() < 1e-4, "horizontal jump: {} -> {}", before.x, after.x);
    }

    #[test]
    fn drawable_eligibility_and_stopping_follow_the_legacy_viewer() {
        // 60 ms is one half-life: the stopping test sees the remaining half,
        // not the report's original distance. Visibility and selection only
        // change eligibility; camera distance changes the settling threshold.
        for (distance, camera, visible, selected, expected) in [
            (1.5, 2.0, true, false, 0.75),
            (12.0, 2.0, true, false, 6.0),
            (24.0, 2.0, true, false, 24.0),
            (0.01, 2.0, true, false, 0.005),
            (0.01, 10.0, true, false, 0.01),
            (1.5, 2.0, false, false, 1.5),
            (1.5, 2.0, true, true, 1.5),
        ] {
            let start = Instant::now();
            let mut store = ObjectStore::default();
            let mut report = update(210, PRIM, "");
            let idx = store.upsert_at(1, report.clone(), Some(start), start);
            report.position.x = distance;
            store.upsert_at(1, report, Some(start), start);
            store.damp_drawables(
                0.06,
                |_| selected,
                |_| {
                    Some(motion::DampingView {
                        distance_squared: camera * camera,
                        visible,
                    })
                },
            );
            near(store.predicted(store.get(idx).unwrap(), start).0, Vec3::X * expected);
        }
        // Selecting a parent prevents a new glide, but does not cancel one
        // already on ON_MOVE_LIST. Non-volume objects always snap.
        for pcode in [PRIM, aurora_prim::params::LL_PCODE_TREE_NEW] {
            for already_moving in [false, true] {
                let start = Instant::now();
                let mut store = ObjectStore::default();
                store.upsert(1, update(209, PRIM, ""));
                let mut report = update(210, pcode, "");
                report.parent_id = 209;
                let idx = store.upsert_at(1, report.clone(), Some(start), start);
                report.position.x = 1.5;
                report.scale = Vec3::splat(2.0);
                store.upsert_at(1, report, Some(start), start);
                if already_moving {
                    drawable_frame(&mut store, 0.06);
                }
                store.damp_drawables(
                    0.06,
                    |key| key.local_id == 209,
                    |_| {
                        Some(motion::DampingView {
                            distance_squared: 4.0,
                            visible: true,
                        })
                    },
                );
                let object = store.get(idx).unwrap();
                let gliding = already_moving && pcode == PRIM;
                near(store.predicted(object, start).0, Vec3::X * if gliding { 1.125 } else { 1.5 });
                near(object.visual_scale(), Vec3::splat(if gliding { 1.75 } else { 2.0 }));
                assert_eq!(object.has_motion(), gliding);
            }
        }
    }

    #[test]
    fn scripted_then_physical_motion_matches_legacy_drawables_frame_by_frame() {
        // Independent reading of LLDrawable::updateXform: a camera 2 m away,
        // a horizontal script move, a falling target after 80 ms, then rest.
        // Both packet formats, parent-relative coordinates and quaternion
        // hemispheres must follow the same drawable throughout the sequence.
        for fps in [30, 60, 144] {
            for full in [false, true] {
                for child in [false, true] {
                    for negative_quaternion in [false, true] {
                        let start = Instant::now();
                        let mut store = ObjectStore::default();
                        if child {
                            store.upsert(1, update(209, PRIM, ""));
                        }
                        let mut report = update(210, PRIM, "");
                        report.parent_id = if child { 209 } else { 0 };
                        let idx = store.upsert_at(1, report.clone(), Some(start), start);
                        let mut reference = (Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
                        report.position = Vec3::X * 1.5;
                        report.rotation = Quat::from_rotation_z(2.8);
                        if negative_quaternion {
                            report.rotation = -report.rotation;
                        }
                        if full {
                            report.scale = Vec3::new(2.0, 0.5, 1.3);
                        }
                        let apply = |store: &mut ObjectStore, u: &ObjectUpdate, at| {
                            if full {
                                store.upsert_at(1, u.clone(), Some(at), at);
                            } else {
                                let mut t = terse(u.local_id, u.position, u.velocity);
                                t.rotation = u.rotation;
                                t.is_avatar = false;
                                store.apply_terse_at(idx, &t, Some(at), at);
                            }
                        };
                        apply(&mut store, &report, start);
                        let dt = 1.0 / fps as f32;
                        let fall_frame = (fps as f32 * 0.08).ceil() as u32;
                        let stop_frame = fall_frame + fps / 2;
                        for frame in 1..=fps * 3 {
                            let at = start + Duration::from_secs_f64(frame as f64 / fps as f64);
                            store.advance_motion(1, 1.0 / fps as f64);
                            store.note_motion_tick(at, 1, 1.0);
                            if frame == fall_frame {
                                report.velocity = -Vec3::Z;
                                report.update_flags |= crate::build::edits::FLAGS_USE_PHYSICS;
                                apply(&mut store, &report, at);
                            } else if frame == stop_frame {
                                report.position.z = -0.5;
                                report.velocity = Vec3::ZERO;
                                apply(&mut store, &report, at);
                            }
                            let target_position = Vec3::new(1.5, 0.0, -((frame.saturating_sub(fall_frame) as f32) / fps as f32).min(0.5));
                            let k = 1.0 - 2.0_f32.powf(-dt / 0.06);
                            let position = reference.0 + (target_position - reference.0) * k;
                            let rotation = if reference.1.dot(report.rotation) < 0.0 {
                                (-reference.1).slerp(report.rotation, k)
                            } else {
                                (report.rotation * k + reference.1 * (1.0 - k)).normalize()
                            };
                            let scale = reference.2 + (report.scale - reference.2) * k;
                            let gap = position.distance_squared(target_position)
                                + 10.0 * (1.0 - rotation.dot(report.rotation))
                                + scale.distance_squared(report.scale);
                            reference = if (0.000004..=100.0).contains(&gap) {
                                (position, rotation, scale)
                            } else {
                                (target_position, report.rotation, report.scale)
                            };
                            drawable_frame(&mut store, dt);
                            store.expire_corrections(at);
                            let o = store.get(idx).expect("moving object");
                            let pose = store.predicted(o, at);
                            let context = format!("fps={fps} full={full} child={child} negative={negative_quaternion} frame={frame}");
                            assert!(
                                pose.0.distance(reference.0) < 1e-4,
                                "position {context}: {:?} vs {:?}",
                                pose.0,
                                reference.0
                            );
                            assert!(
                                pose.1.abs_diff_eq(reference.1, 2e-5),
                                "rotation {context}: {:?} vs {:?}",
                                pose.1,
                                reference.1
                            );
                            assert!(o.visual_scale_at(at).distance(reference.2) < 1e-4, "scale {context}");
                        }
                        assert!(!store.get(idx).expect("settled object").has_motion());
                    }
                }
            }
        }
    }

    fn terse(local_id: u32, position: Vec3, velocity: Vec3) -> TerseUpdate {
        TerseUpdate {
            local_id,
            state: 0,
            is_avatar: true,
            foot_plane: None,
            position,
            velocity,
            acceleration: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            angular_velocity: Vec3::ZERO,
            texture_entry: None,
        }
    }

    #[test]
    fn terse_reports_keep_sync_and_never_erase_a_skeleton_change() {
        let mut objects = ObjectStore::default();
        let i = objects.upsert(1, update(5, PRIM, ""));
        let j = objects.upsert(1, update(6, PRIM, ""));
        let mut packet = terse(5, Vec3::X, Vec3::Y);
        packet.is_avatar = false;
        packet.state = 0x31;
        objects.apply_terse(i, &packet);
        assert_eq!(objects.skeleton_changes().copied().collect::<Vec<_>>(), [i, j]);
        objects.take_touched(&mut Vec::new());
        objects.take_media_changes(&mut Vec::new());
        objects.apply_terse(i, &packet);
        objects.apply_terse(i, &packet);
        assert_eq!(objects.touched(), [i]);
        assert_eq!(objects.skeleton_changes().next(), None);
        let mut media = Vec::new();
        objects.take_media_changes(&mut media);
        assert_eq!(media, [i]);
        objects.touch(j);
        objects.get_mut(i).unwrap().parent_id = 6;
        objects.apply_terse(i, &packet);
        assert_eq!(objects.skeleton_changes().copied().collect::<Vec<_>>(), [i, j]);
        objects.take_touched(&mut Vec::new());
        objects.apply_terse(i, &packet);
        assert_eq!(objects.skeleton_changes().next(), None);
        assert_eq!(objects.touched(), [i]);
    }

    fn near(a: Vec3, b: Vec3) {
        assert!(a.distance(b) < 1e-3, "{a:?} != {b:?}");
    }

    #[test]
    fn reports_of_earlier_stretches_do_not_shake_the_stretched_linkset() {
        let mut s = ObjectStore::default();
        let root = s.upsert(1, update(5, PRIM, ""));
        let mut child = update(6, PRIM, "");
        child.parent_id = 5;
        child.position = Vec3::X * 0.5;
        child.scale = Vec3::splat(0.5);
        let child_idx = s.upsert(1, child.clone());
        // the build tools stretch the linkset twice as big, locally
        s.get_mut(root).expect("root").scale = Vec3::splat(2.0);
        let c = s.get_mut(child_idx).expect("child");
        c.position = Vec3::X;
        c.scale = Vec3::ONE;
        let stretch = |size: f32| TransformUpdate {
            local_id: 5,
            position: Some(Vec3::ZERO),
            rotation: None,
            scale: Some(Vec3::splat(size)),
            linked: true,
            uniform: true,
        };
        let now = Instant::now();
        s.note_sent_transforms(1, &[stretch(2.0)], now);
        let shown = |s: &ObjectStore, idx: usize| {
            let o = s.get(idx).expect("object");
            (s.predicted(o, Instant::now()).0, o.scale)
        };
        // the simulator's report of an earlier send, for the root and its prim
        let mut late = update(5, PRIM, "");
        late.scale = Vec3::splat(1.5);
        s.upsert(1, late);
        let mut late_child = child.clone();
        late_child.position = Vec3::X * 0.75;
        late_child.scale = Vec3::splat(0.75);
        s.upsert(1, late_child);
        assert_eq!(shown(&s, root), (Vec3::ZERO, Vec3::splat(2.0)));
        assert_eq!(shown(&s, child_idx), (Vec3::X, Vec3::ONE));
        assert!(s.get(child_idx).expect("child").correction.is_none());
        // the answers to the last send: nothing waits any more
        let mut answer = update(5, PRIM, "");
        answer.scale = Vec3::splat(2.0);
        s.upsert(1, answer);
        let mut answer_child = child.clone();
        answer_child.position = Vec3::X * 1.0001;
        answer_child.scale = Vec3::ONE;
        s.upsert(1, answer_child);
        s.upsert(1, child);
        assert_eq!(shown(&s, child_idx).1, Vec3::splat(0.5));
        // a refused stretch: the simulator's size shows once the wait ends
        s.note_sent_transforms(1, &[stretch(3.0)], now);
        let mut refused = update(5, PRIM, "");
        refused.scale = Vec3::splat(2.0);
        s.upsert(1, refused);
        assert_eq!(shown(&s, root).1, Vec3::splat(3.0));
        s.expire_sent_edits(now + std::time::Duration::from_secs(3));
        assert_eq!(shown(&s, root).1, Vec3::splat(2.0));
    }

    #[test]
    fn a_walker_goes_on_along_the_clock_of_its_own_region() {
        let mut s = ObjectStore::default();
        let now = Instant::now();
        // the region has been running for a while when the walker arrives
        s.advance_motion(1, 100.0);
        let mut walker = update(10, AVATAR, "");
        walker.velocity = Vec3::X * 3.2;
        let idx = s.upsert(1, walker);
        let drawn = |s: &ObjectStore| s.predicted(s.get(idx).expect("walker"), now).0;
        near(drawn(&s), Vec3::ZERO);
        // 5 s without a report: still walking (0.6 s was the old limit)
        s.advance_motion(1, 5.0);
        near(drawn(&s), Vec3::X * 16.0);
        // the clock of another region is not its own
        s.advance_motion(2, 50.0);
        near(drawn(&s), Vec3::X * 16.0);
        // a silent circuit stops the clock: it stays where it was
        s.advance_motion(1, 0.0);
        near(drawn(&s), Vec3::X * 16.0);
        // carried to region 2 (a border crossing): the same age of motion
        s.carry(idx, 1, 2);
        near(drawn(&s), Vec3::X * 16.0);
        s.advance_motion(2, 1.0);
        near(drawn(&s), Vec3::X * 19.2);
    }

    #[test]
    fn a_worn_prim_spins_but_never_drifts_with_a_reported_velocity() {
        let mut s = ObjectStore::default();
        let now = Instant::now();
        s.upsert(1, update(1, AVATAR, ""));
        // worn on the mouth (point 11), its update carrying a velocity
        let mut worn = update(10, PRIM, "");
        worn.parent_id = 1;
        worn.state = 0xB0;
        worn.position = Vec3::X * 0.2;
        worn.velocity = Vec3::Y * 0.5;
        worn.acceleration = Vec3::Z * -9.8;
        let idx = s.upsert(1, worn.clone());
        let o = s.get(idx).expect("worn prim");
        assert_eq!(o.attachment_point(), 11);
        assert!(o.is_attachment());
        // nothing moves it: placed from its point's anchor
        assert!(!o.has_motion());
        s.advance_motion(1, 2.0);
        near(s.predicted(s.get(idx).expect("worn prim"), now).0, Vec3::X * 0.2);
        // llTargetOmega still turns it, on the spot
        worn.angular_velocity = Vec3::Z * std::f32::consts::FRAC_PI_2;
        s.upsert(1, worn.clone());
        assert!(s.get(idx).expect("worn prim").has_motion());
        s.advance_motion(1, 1.0);
        let (position, rotation) = s.predicted(s.get(idx).expect("worn prim"), now);
        near(position, Vec3::X * 0.2);
        assert!(
            rotation.abs_diff_eq(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), 1e-4),
            "{rotation:?}"
        );
        // the same prim on the ground goes its way
        worn.parent_id = 0;
        worn.state = 0;
        worn.acceleration = Vec3::ZERO;
        worn.angular_velocity = Vec3::ZERO;
        let ground = s.upsert(1, worn);
        assert!(!s.get(ground).expect("prim").is_attachment());
        s.advance_motion(1, 2.0);
        near(s.predicted(s.get(ground).expect("prim"), now).0, Vec3::X * 0.2 + Vec3::Y);
    }

    #[test]
    fn an_avatar_does_not_turn_by_its_reported_angular_velocity() {
        // OpenSim keeps the yaw rate of its flying roll in an avatar's
        // updates after it lands: the avatar faces its reported rotation,
        // as LLVOAvatar::idleUpdate keeps it, and only a prim spins
        let now = Instant::now();
        let mut s = ObjectStore::default();
        let mut avatar = update(1, AVATAR, "");
        avatar.rotation = Quat::from_rotation_z(0.3);
        avatar.angular_velocity = Vec3::Z * 0.8;
        let idx = s.upsert(1, avatar);
        let o = s.get(idx).expect("avatar");
        assert!(o.is_avatar());
        assert!(!o.has_motion());
        s.advance_motion(1, 5.0);
        let (_, rotation) = s.predicted(s.get(idx).expect("avatar"), now);
        assert!(rotation.abs_diff_eq(Quat::from_rotation_z(0.3), 1e-5), "{rotation:?}");
        let mut prim = update(2, PRIM, "");
        prim.angular_velocity = Vec3::Z * 0.8;
        let idx = s.upsert(1, prim);
        assert!(s.get(idx).expect("prim").has_motion());
    }

    #[test]
    fn target_omega_keeps_turning_through_repeated_full_and_terse_reports() {
        let start = Instant::now();
        for point in [0, 0x10, 0xf1] {
            let mut store = ObjectStore::default();
            store.upsert(1, update(1, AVATAR, ""));
            let mut report = update(2, PRIM, "");
            report.parent_id = if point == 0 { 0 } else { 1 };
            report.state = point;
            report.rotation = Quat::from_rotation_x(0.7);
            report.angular_velocity = Vec3::Z * 1.25;
            let idx = store.upsert_at(1, report.clone(), Some(start), start);
            for step in 1..=80 {
                store.advance_motion(1, 0.1);
                let now = start + Duration::from_millis(step * 100);
                if step % 2 == 0 {
                    // A colour/text update repeats the simulator's base angle.
                    report.text = step.to_string();
                    store.upsert_at(1, report.clone(), Some(now), now);
                } else {
                    let mut terse = terse(2, report.position, Vec3::ZERO);
                    terse.is_avatar = false;
                    terse.state = point;
                    terse.rotation = report.rotation;
                    terse.angular_velocity = report.angular_velocity;
                    store.apply_terse_at(idx, &terse, Some(now), now);
                }
                // Isolate retained spin phase from the drawable's following
                // lag. Simulator time stays fixed while this render step settles.
                store.settle_drawables();
                let object = store.get(idx).expect("spinning prim");
                assert_eq!(object.rotation, report.rotation, "keep the simulator's base angle");
                let expected = Quat::from_rotation_z(step as f32 * 0.125) * report.rotation;
                // Wall-clock samples must not change the simulator's spin phase.
                for at in [now, now + Duration::from_secs(1)] {
                    let shown = store.predicted(object, at).1;
                    assert!(
                        shown.angle_between(expected) < 0.002,
                        "point {point}, step {step}: {shown:?} != {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn target_omega_keeps_phase_on_speed_change_and_reparent_but_resets_on_new_base_or_stop() {
        let start = Instant::now();
        for physical in [false, true] {
            let mut store = ObjectStore::default();
            let mut report = update(2, PRIM, "");
            report.angular_velocity = Vec3::Z;
            if physical {
                report.update_flags |= crate::build::edits::FLAGS_USE_PHYSICS;
            }
            let idx = store.upsert_at(1, report.clone(), Some(start), start);
            store.advance_motion(1, 1.0);
            report.angular_velocity = Vec3::X * 2.0;
            store.upsert_at(
                1,
                report.clone(),
                Some(start + Duration::from_secs(1)),
                start + Duration::from_secs(1),
            );
            store.advance_motion(1, 0.5);
            store.settle_drawables();
            let object = store.get(idx).expect("spinning prim");
            let expected = Quat::from_rotation_x(1.0) * if physical { Quat::IDENTITY } else { Quat::from_rotation_z(1.0) };
            let shown = store.predicted(object, start + Duration::from_secs(3)).1;
            assert!(
                shown.angle_between(expected) < 0.002,
                "physical {physical}: {shown:?} != {expected:?}"
            );

            // A genuinely new base angle replaces the accumulated turn.
            report.rotation = Quat::from_rotation_y(0.8);
            store.upsert_at(
                1,
                report.clone(),
                Some(start + Duration::from_secs(3)),
                start + Duration::from_secs(3),
            );
            store.advance_motion(1, 0.5);
            store.settle_drawables();
            let shown = store.predicted(store.get(idx).expect("new base"), start + Duration::from_secs(4)).1;
            assert!(shown.angle_between(Quat::from_rotation_x(1.0) * report.rotation) < 0.002);

            report.angular_velocity = Vec3::ZERO;
            store.upsert_at(
                1,
                report.clone(),
                Some(start + Duration::from_secs(4)),
                start + Duration::from_secs(4),
            );
            store.advance_motion(1, 0.5);
            store.settle_drawables();
            let shown = store.predicted(store.get(idx).expect("stopped"), start + Duration::from_secs(5)).1;
            assert!(shown.angle_between(report.rotation) < 0.002);

            report.angular_velocity = Vec3::Z;
            store.upsert_at(
                1,
                report.clone(),
                Some(start + Duration::from_secs(5)),
                start + Duration::from_secs(5),
            );
            store.advance_motion(1, 1.0);
            report.parent_id = 10;
            report.state = 0x10;
            store.upsert_at(
                1,
                report.clone(),
                Some(start + Duration::from_secs(6)),
                start + Duration::from_secs(6),
            );
            store.advance_motion(1, 0.5);
            store.settle_drawables();
            let shown = store
                .predicted(store.get(idx).expect("reparented"), start + Duration::from_secs(7))
                .1;
            assert!(shown.angle_between(Quat::from_rotation_z(1.5) * report.rotation) < 0.002);
        }
    }

    #[test]
    fn a_report_elsewhere_than_drawn_fades_in_instead_of_jumping() {
        let mut s = ObjectStore::default();
        let mut walker = update(10, AVATAR, "");
        walker.velocity = Vec3::X * 3.0;
        let idx = s.upsert(1, walker);
        // new: where its first report puts it, nothing to fade
        assert!(s.correcting.is_empty());
        s.advance_motion(1, 1.0);
        let mut touched = Vec::new();
        s.take_touched(&mut touched);
        // drawn at x = 3; the simulator says it stopped at x = 2
        s.apply_terse(idx, &terse(10, Vec3::X * 2.0, Vec3::ZERO));
        let applied = Instant::now();
        let at = |ms: u64| applied + Duration::from_millis(ms);
        let drawn = |s: &ObjectStore, t: Instant| s.predicted(s.get(idx).expect("walker"), t).0;
        assert!(drawn(&s, at(0)).x > 2.9, "drawn where it was");
        let half_way = drawn(&s, at(60)).x;
        assert!((2.4..2.6).contains(&half_way), "{half_way}");
        near(drawn(&s, at(700)), Vec3::X * 2.0);
        // at rest, yet placed every frame while it fades
        assert!(s.get(idx).expect("walker").has_motion());
        assert_eq!(s.correcting, [idx]);
        s.expire_corrections(at(100));
        assert_eq!(s.correcting, [idx]);
        touched.clear();
        s.take_touched(&mut touched);
        // faded: still again, and the scene is told to place it for good
        s.expire_corrections(at(700));
        assert!(s.correcting.is_empty());
        assert!(!s.get(idx).expect("walker").has_motion());
        touched.clear();
        s.take_touched(&mut touched);
        assert_eq!(touched, [idx]);
        near(drawn(&s, at(701)), Vec3::X * 2.0);
    }

    #[test]
    fn a_frozen_world_keeps_every_object_where_it_was_drawn() {
        let mut s = ObjectStore::default();
        let mut walker = update(10, AVATAR, "");
        walker.velocity = Vec3::X * 3.0;
        let walker = s.upsert(1, walker);
        let door = s.upsert(1, update(20, PRIM, ""));
        let mut chair = update(30, PRIM, "");
        chair.position = Vec3::Y * 4.0;
        s.upsert(1, chair);
        s.advance_motion(1, 1.0);
        let at = Instant::now();
        let own = (ObjKey { region: 1, local_id: 40 }, (Vec3::ONE, Quat::IDENTITY));
        s.upsert(1, update(40, AVATAR, ""));
        s.hold_poses(at, [own]);
        let drawn = |s: &ObjectStore, idx: usize| s.predicted(s.get(idx).expect("object"), at).0;
        let own_idx = s.index_of(&own.0).expect("own avatar");
        // the walker stops where it was drawn, its clock running on
        near(drawn(&s, walker), Vec3::X * 3.0);
        s.advance_motion(1, 2.0);
        near(drawn(&s, walker), Vec3::X * 3.0);
        // our avatar is held where the agent placed it
        near(drawn(&s, own_idx), Vec3::ONE);
        // reports still arrive: the door opens, the walker turns back, and
        // neither moves on screen
        s.apply_terse(door, &terse(20, Vec3::Z * 2.0, Vec3::ZERO));
        s.apply_terse(walker, &terse(10, Vec3::X * 9.0, Vec3::X * -3.0));
        near(drawn(&s, door), Vec3::ZERO);
        near(drawn(&s, walker), Vec3::X * 3.0);
        assert_eq!(s.get(door).expect("door").position, Vec3::Z * 2.0);
        // sitting meanwhile: the held place means nothing on the seat
        let mut seated = update(10, AVATAR, "");
        seated.parent_id = 30;
        seated.position = Vec3::Z * 0.5;
        s.upsert(1, seated);
        near(drawn(&s, walker), Vec3::Z * 0.5);
        // thawed: everything is where the simulator says, and the scene
        // places the objects that were held again
        let mut touched = Vec::new();
        s.take_touched(&mut touched);
        s.release_poses();
        touched.clear();
        s.take_touched(&mut touched);
        touched.sort_unstable();
        assert_eq!(touched, [walker, door, own_idx]);
        let later = at + Duration::from_secs(1);
        near(s.predicted(s.get(door).expect("door"), later).0, Vec3::Z * 2.0);
    }

    /// The photo mode's Edit: an object we move shows where we put it, each
    /// time, while everything else keeps still.
    #[test]
    fn in_a_frozen_world_what_we_move_shows_every_time() {
        let mut s = ObjectStore::default();
        let chair = s.upsert(1, update(10, PRIM, ""));
        let door = s.upsert(1, update(20, PRIM, ""));
        let lamp = s.upsert(1, update(30, PRIM, ""));
        let at = Instant::now();
        s.hold_poses(at, []);
        // (well after any correction has faded)
        let later = at + Duration::from_secs(5);
        let drawn = |s: &ObjectStore, idx: usize| s.predicted(s.get(idx).expect("object"), later).0;
        let to = |local_id: u32, x: f32| TransformUpdate {
            local_id,
            position: Some(Vec3::X * x),
            rotation: None,
            scale: None,
            linked: true,
            uniform: false,
        };
        // each move: placed by the build tools, sent, then echoed
        let place = |s: &mut ObjectStore, idx: usize, local_id: u32, x: f32| {
            s.get_mut(idx).expect("object").position = Vec3::X * x;
            s.note_sent_transforms(1, &[to(local_id, x)], at);
            s.apply_terse(idx, &terse(local_id, Vec3::X * x, Vec3::ZERO));
        };
        for x in [1.0, 2.0] {
            place(&mut s, chair, 10, x);
            near(drawn(&s, chair), Vec3::X * x);
        }
        // someone else's door opens: not on screen
        s.apply_terse(door, &terse(20, Vec3::Z, Vec3::ZERO));
        near(drawn(&s, door), Vec3::ZERO);
        // held by a report before our first move, it shows all the same
        s.apply_terse(lamp, &terse(30, Vec3::Y, Vec3::ZERO));
        near(drawn(&s, lamp), Vec3::ZERO);
        place(&mut s, lamp, 30, 3.0);
        near(drawn(&s, lamp), Vec3::X * 3.0);
        s.release_poses();
        near(drawn(&s, chair), Vec3::X * 2.0);
        near(drawn(&s, door), Vec3::Z);
        near(drawn(&s, lamp), Vec3::X * 3.0);
        // the next freeze holds them all again
        s.hold_poses(at, []);
        s.apply_terse(chair, &terse(10, Vec3::X * 9.0, Vec3::ZERO));
        near(drawn(&s, chair), Vec3::X * 2.0);
    }

    /// "Edit linked", the root moved alone: the build tools shift the other
    /// prims the other way each time, so that they stay where they are.
    #[test]
    fn in_a_frozen_world_a_root_moved_alone_leaves_its_prims_in_place() {
        let mut s = ObjectStore::default();
        let root = s.upsert(1, update(10, PRIM, ""));
        let mut child = update(11, PRIM, "");
        child.parent_id = 10;
        child.position = Vec3::Y;
        let child = s.upsert(1, child);
        let at = Instant::now();
        s.hold_poses(at, []);
        for x in [1.0, 2.0] {
            let place = Vec3::Y - Vec3::X * x;
            s.get_mut(root).expect("root").position = Vec3::X * x;
            s.get_mut(child).expect("child").position = place;
            let alone = TransformUpdate {
                local_id: 10,
                position: Some(Vec3::X * x),
                rotation: None,
                scale: None,
                linked: false,
                uniform: false,
            };
            s.note_sent_transforms(1, &[alone], at);
            s.apply_terse(root, &terse(10, Vec3::X * x, Vec3::ZERO));
            s.apply_terse(child, &terse(11, place, Vec3::ZERO));
            assert!(s.held_pose(s.get(child).expect("child")).is_none(), "move {x}");
            near(s.predicted(s.get(child).expect("child"), at + Duration::from_secs(5)).0, place);
        }
    }

    /// The region gives an object another number (a restart, a crossing):
    /// what we moved stays ours, and what was held stays where it was, not
    /// the objects that take their old numbers.
    #[test]
    fn in_a_frozen_world_a_new_number_changes_nothing() {
        let mut s = ObjectStore::default();
        let chair = s.upsert(1, update(10, PRIM, ""));
        let door = s.upsert(1, update(20, PRIM, ""));
        let at = Instant::now();
        let later = at + Duration::from_secs(5);
        let drawn = |s: &ObjectStore, idx: usize| s.predicted(s.get(idx).expect("object"), later).0;
        s.hold_poses(at, []);
        s.get_mut(chair).expect("chair").position = Vec3::X;
        let moved = TransformUpdate {
            local_id: 10,
            position: Some(Vec3::X),
            rotation: None,
            scale: None,
            linked: true,
            uniform: false,
        };
        s.note_sent_transforms(1, &[moved], at);
        s.apply_terse(door, &terse(20, Vec3::Z, Vec3::ZERO));
        for (idx, new, id, place) in [(chair, 110, 10, Vec3::X), (door, 120, 20, Vec3::Z)] {
            let mut renumbered = update(new, PRIM, "");
            renumbered.full_id = Uuid::from_u128(id);
            renumbered.position = place;
            assert_eq!(s.upsert(1, renumbered), idx, "the same object");
        }
        s.apply_terse(chair, &terse(110, Vec3::X * 2.0, Vec3::ZERO));
        // (held no more: it glides to its place, frame after frame)
        let moved = s.get(chair).expect("chair");
        assert_eq!(moved.position, Vec3::X * 2.0);
        assert!(s.held_pose(moved).is_none(), "still ours");
        s.apply_terse(door, &terse(120, Vec3::Z * 2.0, Vec3::ZERO));
        near(drawn(&s, door), Vec3::ZERO);
        // a held part of a linkset whose root is numbered again
        let root = s.upsert(1, update(30, PRIM, ""));
        let mut part = update(31, PRIM, "");
        part.parent_id = 30;
        let part = s.upsert(1, part);
        s.apply_terse(part, &terse(31, Vec3::Z, Vec3::ZERO));
        near(drawn(&s, part), Vec3::ZERO);
        let mut renumbered = update(130, PRIM, "");
        renumbered.full_id = Uuid::from_u128(30);
        assert_eq!(s.upsert(1, renumbered), root);
        near(drawn(&s, part), Vec3::ZERO);
        // two others take the old numbers
        for (number, id) in [(10, 91), (20, 92)] {
            let mut other = update(number, PRIM, "");
            other.full_id = Uuid::from_u128(id);
            other.position = Vec3::Y;
            let other = s.upsert(1, other);
            near(drawn(&s, other), Vec3::Y);
            s.apply_terse(other, &terse(number, Vec3::Y * 3.0, Vec3::ZERO));
            near(drawn(&s, other), Vec3::Y);
        }
    }

    /// Undo goes to the simulator, whose answer is a report like another's.
    #[test]
    fn in_a_frozen_world_an_undo_shows() {
        let mut s = ObjectStore::default();
        let chair = s.upsert(1, update(10, PRIM, ""));
        let mut leg = update(11, PRIM, "");
        leg.parent_id = 10;
        let leg = s.upsert(1, leg);
        let at = Instant::now();
        s.hold_poses(at, []);
        let id = s.get(chair).expect("chair").full_id;
        s.note_undone(1, &[id]);
        s.apply_terse(chair, &terse(10, Vec3::X, Vec3::ZERO));
        // held no more: it glides to its place like any report
        let chair = s.get(chair).expect("chair");
        assert_eq!(chair.position, Vec3::X);
        assert!(s.held_pose(chair).is_none());
        // its prims too: the simulator puts them back with it
        s.apply_terse(leg, &terse(11, Vec3::Z, Vec3::ZERO));
        assert!(s.held_pose(s.get(leg).expect("leg")).is_none());
    }

    #[test]
    fn a_local_write_or_a_change_of_parent_shows_at_once() {
        let mut s = ObjectStore::default();
        let seat = s.upsert(1, update(5, PRIM, ""));
        let idx = s.upsert(1, update(10, AVATAR, ""));
        let now = Instant::now();
        let drawn = |s: &ObjectStore| s.predicted(s.get(idx).expect("object"), now).0;
        // the build tools drag it after a report that started a correction
        s.apply_terse(idx, &terse(10, Vec3::X * 2.0, Vec3::ZERO));
        assert!(drawn(&s).x < 0.1);
        s.get_mut(idx).expect("object").position = Vec3::X * 5.0;
        near(drawn(&s), Vec3::X * 5.0);
        // sitting: the coordinates become those of the seat, nothing to fade
        let mut seated = update(10, AVATAR, "");
        seated.parent_id = 5;
        seated.position = Vec3::Z * 0.5;
        s.upsert(1, seated);
        near(drawn(&s), Vec3::Z * 0.5);
        assert!(s.get(idx).expect("object").correction.is_none());
        // a full update that leaves it where it is starts nothing
        let mut same = update(5, PRIM, "");
        same.text = "open".into();
        s.upsert(1, same);
        assert!(!s.get(seat).expect("seat").has_motion());
        // a move of more than 10 m is a move, not a correction
        s.apply_terse(seat, &terse(5, Vec3::X * 40.0, Vec3::ZERO));
        drawable_frame(&mut s, 1.0 / 60.0);
        assert!(!s.get(seat).expect("seat").has_motion());
    }

    #[test]
    fn moving_a_root_between_the_body_and_hud_drops_old_pose_and_scale_corrections() {
        let now = Instant::now();
        let half = now + Duration::from_millis(60);
        for terse_to_hud in [false, true] {
            let mut store = ObjectStore::default();
            store.upsert_at(1, update(10, AVATAR, ""), Some(now), now);
            let mut root = update(20, PRIM, "");
            root.parent_id = 10;
            root.state = 2u8.rotate_left(4);
            let idx = store.upsert_at(1, root.clone(), Some(now), now);
            root.scale = Vec3::splat(2.0);
            store.upsert_at(1, root.clone(), Some(now), now);
            drawable_frame(&mut store, 0.06);
            near(store.get(idx).unwrap().visual_scale_at(half), Vec3::splat(1.5));

            // An attachment point can change while the same avatar stays its parent.
            root.state = 31u8.rotate_left(4);
            root.position = Vec3::X * 0.2;
            root.rotation = Quat::from_rotation_z(0.5);
            if terse_to_hud {
                let mut report = terse(20, root.position, Vec3::ZERO);
                report.is_avatar = false;
                report.state = root.state;
                report.rotation = root.rotation;
                store.apply_terse_at(idx, &report, Some(half), half);
            } else {
                store.upsert_at(1, root.clone(), Some(half), half);
            }
            let object = store.get(idx).unwrap();
            let (position, rotation) = store.predicted(object, half);
            near(position, root.position);
            assert!(rotation.abs_diff_eq(root.rotation, 1e-5));
            near(object.visual_scale_at(half), root.scale);

            root.state = 2u8.rotate_left(4);
            root.position = Vec3::X * 0.4;
            store.upsert_at(1, root.clone(), Some(half), half);
            near(store.predicted(store.get(idx).unwrap(), half).0, root.position);
            // Subsequent changes on the body use the ordinary 60 ms half-life.
            root.position = Vec3::X * 0.6;
            store.upsert_at(1, root, Some(half), half);
            drawable_frame(&mut store, 0.06);
            near(
                store.predicted(store.get(idx).unwrap(), half + Duration::from_millis(60)).0,
                Vec3::X * 0.5,
            );
        }
    }

    /// A report of a HUD linkset's root prim shows at once; the prims below
    /// it fade, as they do on the body (#3369).
    #[test]
    fn a_report_shows_a_hud_linkset_root_at_once_and_damps_its_children() {
        let mut s = ObjectStore::default();
        s.upsert(1, update(10, AVATAR, ""));
        let now = Instant::now();
        let quarter = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        for (point, root_id, root_fades) in [(31u8, 20u32, false), (2u8, 40u32, true)] {
            let mut root = update(root_id, PRIM, "");
            root.parent_id = 10;
            root.state = point.rotate_left(4);
            s.upsert(1, root);
            let mut cube = update(root_id + 1, PRIM, "");
            cube.parent_id = root_id;
            let cube_idx = s.upsert(1, cube.clone());
            // llSetLinkPrimitiveParamsFast turns the card and grows it at once
            cube.rotation = quarter;
            cube.scale *= 2.0;
            s.upsert(1, cube);
            let o = s.get(cube_idx).expect("cube");
            assert!(o.correction.is_some() && o.scale_correction.is_some(), "point {point}");
            near(o.visual_scale_at(now), Vec3::ONE);
            assert!(s.predicted(o, now).1.abs_diff_eq(Quat::IDENTITY, 1e-4), "point {point}");
            // a terse report that turns the root of the linkset: shown at once
            // on a HUD, faded on the body
            let root_idx = s
                .index_of(&ObjKey {
                    region: 1,
                    local_id: root_id,
                })
                .expect("root");
            s.apply_terse(
                root_idx,
                &TerseUpdate {
                    rotation: quarter,
                    // the wire carries the attachment point on a terse report too
                    state: point.rotate_left(4),
                    is_avatar: false,
                    ..terse(root_id, Vec3::ZERO, Vec3::ZERO)
                },
            );
            let root = s.get(root_idx).expect("root");
            assert_eq!(root.correction.is_some(), root_fades, "root at point {point}");
            let shown = if root_fades { Quat::IDENTITY } else { quarter };
            assert!(s.predicted(root, now).1.abs_diff_eq(shown, 1e-4), "root at point {point}");
            // the whole report, pose and size, shows at once on a HUD
            let mut grown = update(root_id, PRIM, "");
            grown.parent_id = 10;
            grown.state = point.rotate_left(4);
            grown.rotation = quarter;
            grown.scale *= 2.0;
            s.upsert(1, grown);
            let root = s.get(root_idx).expect("root");
            let grown_to = if root_fades { Vec3::ONE } else { Vec3::ONE * 2.0 };
            near(root.visual_scale_at(now), grown_to);
            assert_eq!(root.scale_correction.is_some(), root_fades, "size at point {point}");
        }
    }

    /// A report describes the object when the datagram was read: the wait
    /// before the main thread applied it is extrapolated, not lost (item 6
    /// of the network audit).
    #[test]
    fn a_report_moves_from_the_moment_it_was_received() {
        let mut s = ObjectStore::default();
        let tick = Instant::now();
        s.advance_motion(1, 10.0);
        s.note_motion_tick(tick, 1, 1.0);
        // read 50 ms before the clocks' last tick
        let mut walker = update(10, AVATAR, "");
        walker.velocity = Vec3::X * 4.0;
        let idx = s.upsert_at(1, walker, Some(tick - Duration::from_millis(50)), tick - Duration::from_millis(50));
        let drawn = |s: &ObjectStore| s.predicted(s.get(idx).expect("walker"), tick).0;
        near(drawn(&s), Vec3::X * 0.2);
        // read 20 ms after it: there 20 ms later on the clock
        s.apply_terse_at(
            idx,
            &terse(10, Vec3::X * 30.0, Vec3::X * 4.0),
            Some(tick + Duration::from_millis(20)),
            tick + Duration::from_millis(20),
        );
        near(drawn(&s), Vec3::X * 30.0);
        s.advance_motion(1, 0.12);
        near(drawn(&s), Vec3::X * 30.4);
        // a time dilation of one half: half as far on the clock
        s.note_motion_tick(tick, 1, 0.5);
        assert!((s.report_clock(1, Some(tick - Duration::from_millis(100))) - (10.12 - 0.05)).abs() < 1e-9);
        // without a time, the clock as it is
        assert_eq!(s.report_clock(1, None), s.motion_time(1));
    }

    /// Every chain of parents ends: the store holds no loop.
    fn assert_no_parent_loop(s: &ObjectStore) {
        for (start, _) in s.iter() {
            let mut cur = start;
            for _ in 0..=s.len() {
                match s.get(cur).and_then(Object::parent_key).and_then(|k| s.index_of(&k)) {
                    Some(up) => cur = up,
                    None => break,
                }
                assert_ne!(cur, start, "slot {start} is its own ancestor");
            }
        }
    }

    fn parent_of(s: &ObjectStore, idx: usize) -> u32 {
        s.get(idx).expect("object").parent_id
    }

    #[test]
    fn a_prim_parented_to_itself_is_a_root() {
        let mut s = ObjectStore::default();
        let prim = s.upsert(1, resent(100, 5, 5, PRIM));
        assert_eq!(parent_of(&s, prim), 0);
        assert!(s.children_of(&key(1, 5)).is_empty());
        assert_eq!(s.subtree(prim), [prim]);
        // and again on its next update
        let again = s.upsert(1, resent(100, 5, 5, PRIM));
        assert_eq!((again, parent_of(&s, prim)), (prim, 0));
        assert_no_parent_loop(&s);
    }

    /// A relink whose other update is lost: the root is sent onto its old
    /// child, which still says it hangs from the root. The newest link wins
    /// (LLViewerObject::processUpdateMessage).
    #[test]
    fn a_parent_sent_onto_its_own_child_takes_the_newest_link() {
        let mut s = ObjectStore::default();
        let a = s.upsert(1, resent(100, 10, 0, PRIM));
        let b = s.upsert(1, resent(101, 11, 10, PRIM));
        s.upsert(1, resent(100, 10, 11, PRIM));
        assert_eq!((parent_of(&s, a), parent_of(&s, b)), (11, 0));
        assert_eq!(s.children_of(&key(1, 11)), [a]);
        assert!(s.children_of(&key(1, 10)).is_empty());
        assert_eq!(s.subtree(b), [b, a]);
        assert_no_parent_loop(&s);
        // B's own update comes after all: the linkset as the region has it
        s.upsert(1, resent(101, 11, 0, PRIM));
        assert_eq!(s.subtree(b), [b, a]);
    }

    #[test]
    fn a_loop_of_children_arriving_before_their_parents_is_cut() {
        // two: A waits for B, then B comes under A
        let mut s = ObjectStore::default();
        let a = s.upsert(1, resent(100, 10, 11, PRIM));
        let b = s.upsert(1, resent(101, 11, 10, PRIM));
        assert_eq!((parent_of(&s, a), parent_of(&s, b)), (0, 10));
        assert_eq!(s.subtree(a), [a, b]);
        assert_no_parent_loop(&s);
        // three: A under C under B under A
        let mut s = ObjectStore::default();
        let a = s.upsert(1, resent(100, 10, 12, PRIM));
        let b = s.upsert(1, resent(101, 11, 10, PRIM));
        let c = s.upsert(1, resent(102, 12, 11, PRIM));
        assert_eq!(parent_of(&s, a), 0, "the older link that closed the loop");
        assert_eq!((parent_of(&s, b), parent_of(&s, c)), (10, 11));
        assert_eq!(s.subtree(a), [a, b, c]);
        assert_no_parent_loop(&s);
        // an avatar in it: the seat and the avatar sitting on it
        let mut s = ObjectStore::default();
        let seat = s.upsert(1, resent(100, 10, 20, PRIM));
        let avatar = s.upsert(1, resent(1, 20, 10, AVATAR));
        assert_eq!((parent_of(&s, seat), parent_of(&s, avatar)), (0, 10));
        assert_no_parent_loop(&s);
    }

    /// An object renumbered onto the local id a child of its own waited for.
    #[test]
    fn a_renumbered_object_does_not_hang_from_its_own_child() {
        let mut s = ObjectStore::default();
        let w = s.upsert(1, resent(101, 30, 40, PRIM));
        let x = s.upsert(1, resent(100, 20, 30, PRIM));
        assert_eq!(s.upsert(1, resent(100, 40, 30, PRIM)), x);
        assert_eq!((parent_of(&s, w), parent_of(&s, x)), (0, 30));
        assert_eq!(s.subtree(w), [w, x]);
        assert_no_parent_loop(&s);
        // renumbered with another parent in the same update: no loop with
        // that parent, so what waited under the new key keeps its link
        let mut s = ObjectStore::default();
        let root = s.upsert(1, resent(102, 50, 0, PRIM));
        let w = s.upsert(1, resent(101, 30, 40, PRIM));
        let x = s.upsert(1, resent(100, 20, 30, PRIM));
        assert_eq!(s.upsert(1, resent(100, 40, 50, PRIM)), x);
        assert_eq!((parent_of(&s, w), parent_of(&s, x)), (40, 50));
        assert_eq!(s.subtree(root), [root, x, w]);
        assert_no_parent_loop(&s);
    }
}
