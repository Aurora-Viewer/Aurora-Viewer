// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/shaders/class1/deferred/cofF.glsl,
//   newview/lldrawpoolalpha.cpp, newview/lldrawpoolalpha.h,
//   newview/llface.cpp, newview/llface.h, llprimitive/llmaterial.cpp,
//   llprimitive/llmaterial.h, llprimitive/llmodel.cpp, llprimitive/llmodel.h,
//   llprimitive/llprimitive.cpp, llprimitive/llprimitive.h,
//   newview/llreflectionmap.cpp, newview/llreflectionmap.h,
//   newview/llreflectionmapmanager.cpp, newview/llreflectionmapmanager.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/llskinningutil.cpp, newview/llskinningutil.h,
//   newview/llviewerdisplay.cpp, newview/llviewerdisplay.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h, llmath/llvolume.cpp,
//   llmath/llvolume.h, newview/llvovolume.cpp, newview/llvovolume.h,
//   newview/app_settings/shaders/class1/avatar/objectSkinV.glsl,
//   newview/pipeline.cpp,
//   newview/app_settings/shaders/class3/deferred/reflectionProbeF.glsl,
//   newview/app_settings/shaders/class1/deferred/skyF.glsl,
//   newview/app_settings/shaders/class1/deferred/skyV.glsl,
//   newview/app_settings/shaders/class3/deferred/spotLightF.glsl
//     Copyright (C) 2005-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llvopartgroup.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Plain data shared between the world and the renderer.

use crate::HudView;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};

// Both the geometry workers and the renderer use this exact GPU representation.
pub use aurora_mesh::vertex::{SkinVertex, Vertex, own_normals, pack_skin_weight, pack_snorm, pack_tangent, unpack_tangent};

/// Pack the four influences of a vertex in parallel. Keep the same
/// half-step rule as [`pack_skin_weight`], including tiny weights.
#[inline(always)]
pub fn pack_skin_weights(weights: [f32; 4]) -> [u16; 4] {
    let v = Vec4::from_array(weights);
    // An unordered lane maps to zero, matching the scalar integer cast.
    let twice = Vec4::select(v.cmpgt(Vec4::ZERO), v.min(Vec4::ONE), Vec4::ZERO) * 131070.;
    // In [2^23, 2^24) adjacent f32 values are consecutive integers.
    // Adding the bias gives either floor(twice) or its successor.
    // Move to the successor exactly when we got the floor. The low
    // 17 bits now hold floor(twice)+1, including 131071 for weight 1.
    let bias = Vec4::splat(8388608.);
    let biased = twice + bias;
    let increment = Vec4::select((biased - bias).cmple(twice), Vec4::ONE, Vec4::ZERO);
    (biased + increment).to_array().map(|value| (value.to_bits() >> 1) as u16)
}

/// Terrain has no skeleton: its parallel stream holds octahedral
/// normal/tangent directions (two snorm16 values each): the normal in the
/// joint bytes, the tangent in the first two weights (the last two stay 0).
/// This keeps the Legacy Viewer's terrain frame without reducing it to snorm8
/// or deriving the tangent from the normal. No GPU binding is added.
pub fn pack_terrain_frame(normal: Vec3, tangent: Vec3) -> SkinVertex {
    let pack = |v: Vec3| {
        let v = v / v.abs().element_sum().max(1e-20);
        let mut p = v.truncate();
        if v.z < 0.0 {
            p = (glam::Vec2::ONE - glam::Vec2::new(p.y, p.x).abs())
                * glam::Vec2::new(if p.x < 0.0 { -1.0 } else { 1.0 }, if p.y < 0.0 { -1.0 } else { 1.0 });
        }
        [
            (p.x.clamp(-1.0, 1.0) * 32767.0).round() as i16,
            (p.y.clamp(-1.0, 1.0) * 32767.0).round() as i16,
        ]
    };
    let [nx, ny] = pack(normal).map(i16::to_le_bytes);
    let [tx, ty] = pack(tangent);
    SkinVertex {
        joints: [nx[0], nx[1], ny[0], ny[1]],
        weights: [tx as u16, ty as u16, 0, 0],
    }
}

pub fn unpack_terrain_frame(frame: SkinVertex) -> (Vec3, Vec3) {
    let unpack = |x: i16, y: i16| {
        let (x, y) = (f32::from(x) / 32767.0, f32::from(y) / 32767.0);
        let mut n = Vec3::new(x, y, 1.0 - x.abs() - y.abs());
        if n.z < 0.0 {
            n.x = (1.0 - y.abs()) * if x < 0.0 { -1.0 } else { 1.0 };
            n.y = (1.0 - x.abs()) * if y < 0.0 { -1.0 } else { 1.0 };
        }
        n.normalize_or(Vec3::Z)
    };
    let j = frame.joints;
    (
        unpack(i16::from_le_bytes([j[0], j[1]]), i16::from_le_bytes([j[2], j[3]])),
        unpack(frame.weights[0] as i16, frame.weights[1] as i16),
    )
}

/// One mesh joint of a skinned mesh (LLMeshSkinInfo): its inverse bind
/// matrix and the joint of the owner's palette that drives it. The
/// skinning matrix is `palette[flags[1] + joint] * inverse_bind`, as
/// LLSkinningUtil::initSkinningMatrixPalette.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct SkinBind {
    pub inverse_bind: [[f32; 4]; 4],
    /// x is the palette joint. For animation-only copies y is the original joint for weather and picking.
    pub joint: [u32; 4],
}

pub mod flags {
    pub const FULLBRIGHT: u32 = 1;
    pub const ALPHA_MASK: u32 = 2;
    pub const ALPHA_BLEND: u32 = 4;
    pub const PBR: u32 = 8;
    pub const HIGHLIGHT: u32 = 16;
    pub const PLANAR: u32 = 32;
    /// Terrain records use four shared material record indices for PBR.
    pub const TERRAIN: u32 = 64;
    /// Vertex positions are skinned with palette `flags[1]`.
    pub const SKINNED: u32 = 128;
    /// Legacy material (LLMaterial): normal / specular maps with their own
    /// transforms (`mat_uv`, `spec_uv`, `legacy`).
    pub const LEGACY_MAT: u32 = 256;
    /// Legacy "emissive mask" alpha mode: texture alpha = emissive amount.
    pub const EMISSIVE_MASK: u32 = 512;
    /// Texture animation (llSetTextureAnim): `anim`, `anim_xf` and `flags[3]`
    /// (see `tex_anim::RecordAnim`), evaluated by the vertex shaders.
    pub const TEX_ANIM: u32 = 1024;
    /// glTF doubleSided: HUD fragments keep back faces only when requested.
    pub const DOUBLE_SIDED: u32 = 2048;
    /// Placed by the GPU. Not skinned: `model` is relative to the anchor
    /// matrix `palettes[flags[1]]` (the posed attachment point of the
    /// wearer), composed by the vertex shaders. Skinned: the skeleton is
    /// placed by its own anchor, `palettes[flags[1] + SKELETON_ANCHOR]`,
    /// and `model` (the identity) is not read.
    pub const ANCHORED: u32 = 4096;
    /// System avatar live morphs (lip sync, body physics, facial
    /// expressions, hand poses), evaluated before skinning.
    pub const LIP_SYNC: u32 = 8192;
    pub const PORTAL_CLIP: u32 = 16384;
    /// Procedural Aurora portal surface; uses the ordinary sorted blend/glow.
    pub const PORTAL_EFFECT: u32 = 32768;
    /// Bit of flags[3], above texture animation: world and worn object
    /// geometry, excluding HUDs and the system avatar's masked body. The
    /// shadow maps also tell a rigged mesh from that body by it
    /// (object.wgsl `blend_casts`).
    pub const OBJECT_MASK_PICK: u32 = 1 << 30;
    /// Bit of flags[3], above the texture animation's 24 packed bits.
    /// World faces whose material permits Blend texture alpha only.
    pub const WORLD_BLEND_PICK: u32 = 1 << 31;
    /// Bits 24..26 of flags[3], above the texture animation: the layer rank
    /// of a rigged face (`DrawRecord::set_layer_rank`, `layer_clip` in
    /// object.wgsl).
    pub const LAYER_RANK_SHIFT: u32 = 24;
    pub const LAYER_RANK_MAX: u32 = 7;
    /// Bit of flags[3], above packed texture animation: local studio scenery
    /// is excluded from the avatar's temporary white reveal.
    pub const STUDIO_STAGE: u32 = 1 << 29;
    /// Bit of flags[3], above the layer rank: the visible-surface pick
    /// (Alt-focus, `fs_pick_visible`) keeps the face's clear texels. Set
    /// for a legacy material in emissive mask mode whatever the face's
    /// alpha, as LLVOVolume::lineSegmentIntersect ignores texture alpha
    /// there, also where `EMISSIVE_MASK` is dropped for a transparent face.
    pub const PICK_IGNORES_ALPHA: u32 = 1 << 28;
    /// Bit 27 of flags[3]. World clicks skip this volume outside Build.
    pub const IGNORE_OBJECT_PICK: u32 = 1 << 27;
}

pub const PORTAL_HALF_WIDTH: f32 = 1.0;
pub const PORTAL_HALF_HEIGHT: f32 = 1.5;
pub const PORTAL_SURFACE_SCALE: f32 = 1.16;

/// One vector keeps the cut local without growing every world-face record:
/// center.xyz, and the horizontal entry normal on a signed diamond perimeter.
/// Decoding needs only normalization, no per-fragment trigonometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PortalClip {
    pub data: [f32; 4],
}

impl PortalClip {
    pub fn new(center: Vec3, normal: Vec3) -> Option<Self> {
        if !center.is_finite() || !normal.is_finite() || normal.z.abs() > 1e-5 {
            return None;
        }
        let normal = normal.try_normalize()?;
        let mut direction = normal.y / (normal.x.abs() + normal.y.abs());
        if normal.x < 0.0 {
            direction = if normal.y < 0.0 { -1.0 } else { 1.0 } * (2.0 - direction.abs());
        }
        Some(Self {
            data: center.extend(direction).to_array(),
        })
    }

    pub fn normal(self) -> Vec3 {
        let code = self.data[3];
        let y = if code.abs() > 1.0 {
            code.signum() * (2.0 - code.abs())
        } else {
            code
        };
        Vec3::new(1.0 - code.abs(), y, 0.0).normalize()
    }

    /// CPU picking uses the same finite aperture as every GPU surface pass.
    pub fn keeps_point(self, point: Vec3) -> bool {
        let local = point - Vec3::from_slice(&self.data[..3]);
        let normal = self.normal();
        if local.dot(normal) >= -0.0001 {
            return true;
        }
        let across = local.dot(Vec3::new(-normal.y, normal.x, 0.0)) / PORTAL_HALF_WIDTH;
        let height = local.z / PORTAL_HALF_HEIGHT;
        across * across + height * height > 1.0
    }
}

/// Layout of a skeleton's palette in the palettes buffer: its joints (the
/// 159 bones and collision volumes, the 47 body attachment points, which
/// meshes are skinned to and animations turn as in the Legacy Viewer, and
/// the identity slot), then its anchors. The first anchor places the
/// skeleton itself (skeleton space to world); the scene gives the others to
/// the attachment points.
pub const SKELETON_ANCHOR: u32 = 208;

/// First matrix of the weights of a skeleton's live morphs, after its 48
/// anchors: column `k` is `palettes[base + LIVE_MORPH_WEIGHTS + k / 16][k / 4 % 4][k % 4]`.
pub const LIVE_MORPH_WEIGHTS: u32 = 256;
/// The first palette entry after a skeleton's live morph weights (four
/// matrices): the block holding the snow on the avatar (Aurora Weather;
/// the viewer's `scene/avatar_snow.rs` says what each part holds).
pub const AVATAR_SNOW: u32 = 260;
/// Matrices of that block: a header, the regions' leading joints, the
/// region of each palette entry, then six amounts per region.
pub const AVATAR_SNOW_ENTRIES: u32 = 16;
/// Regions of an avatar's snow, the first (0) taking none.
pub const AVATAR_SNOW_REGIONS: u32 = 26;
/// The palette entry after the snow block, holding enhanced water on the
/// avatar (the viewer's `scene/avatar_wet.rs`): its second column the water
/// line around it (z = x + y·px + z·py over region coordinates, w the fully
/// wet band above it, m; zero: no water near), x of its third column its
/// block of wet memory in `AVATAR_WET` plus one (0: none), and the mark in
/// its last element (`AVATAR_SNOW_MARK`) when the viewer wrote it. Apart
/// from the snow's block: the snow's header turns with the avatar, the
/// water line moves with the waves.
pub const AVATAR_WATER: u32 = AVATAR_SNOW + AVATAR_SNOW_ENTRIES;
/// Blocks of wet memory: the avatars that can be wet at once.
pub const AVATAR_WET_BLOCKS: usize = 32;
/// Entries per block: one per palette entry of a skeleton up to its
/// attachment points (joints, then anchors), a `[u32; 4]` each: eight
/// cells of wetness (unorm8) along the up the water had in the joint's
/// frame when it got wet (two snorm16 and one), and how far either way
/// they reach (snorm16, half of it: m).
pub const AVATAR_WET_JOINTS: usize = 256;
/// What the snow entry holds in its last element (w of its last column)
/// when the viewer wrote it: anything else there (the identity a palette
/// starts with, a joint's matrix, nothing written yet) is no snow. Read
/// as snow, the identity's 1.0 whitened rigged meshes and animesh (cars)
/// whose entry had not reached the GPU, whatever the weather.
pub const AVATAR_SNOW_MARK: f32 = -2.0;
/// First palette matrix of an avatar's GPU soft-tissue contact deformer
/// (3 anatomical zone/axis matrices + 1 skin-weight mask + 6 indenter slots + cheek, chest and lower motion frames).
pub const AVATAR_SOFT_DEFORM: u32 = AVATAR_WATER + 1;
/// Matrices reserved per skeleton for GPU soft-tissue contact deformation.
pub const AVATAR_SOFT_MATRICES: u32 = 13;
/// Sentinel written into `palettes[base + AVATAR_SOFT_DEFORM][3][3]` when
/// a contact or secondary motion is active on that skeleton.
pub const AVATAR_SOFT_MARK: f32 = -3.0;
/// First palette matrix of an avatar's GPU hair weight-transfer & multi-strand
/// physics field (header + head frames + 8 body un-skin matrices + 2 joint-group
/// bitfields + 6x2 strand splines + 7 GPU body/world collision guard matrices).
pub const AVATAR_HAIR_PHYSICS: u32 = AVATAR_SOFT_DEFORM + AVATAR_SOFT_MATRICES;
/// Matrices reserved per skeleton for GPU hair physics deformation.
pub const AVATAR_HAIR_MATRICES: u32 = 65;
/// Sentinel written into `palettes[base + AVATAR_HAIR_PHYSICS][3][3]` when
/// hair physics is active on that skeleton.
pub const AVATAR_HAIR_MARK: f32 = -4.0;
/// Authored Bento ear, tail and fitted volume transforms for pelvic accessories.
/// Separate from the 206 body/attachment joints and their identity entry.
pub const AVATAR_PELVIC_POSE: u32 = AVATAR_HAIR_PHYSICS + AVATAR_HAIR_MATRICES;
pub const AVATAR_PELVIC_MATRICES: u32 = 15;
/// Two ears, neckline and two wrists. Matrices carry pivot, axis and motion.
pub const AVATAR_JEWELRY: u32 = AVATAR_PELVIC_POSE + AVATAR_PELVIC_MATRICES;
pub const AVATAR_JEWELRY_MATRICES: u32 = 5;
pub const AVATAR_JEWELRY_MARK: f32 = -5.0;
/// Two hand bounds, each followed by five three-column finger contacts.
pub const AVATAR_FINGER_CONTACTS: u32 = AVATAR_JEWELRY + AVATAR_JEWELRY_MATRICES;
pub const AVATAR_FINGER_MATRICES: u32 = 8;
/// Palette entries per skeleton.
pub const PALETTE_STRIDE: u32 = AVATAR_FINGER_CONTACTS + AVATAR_FINGER_MATRICES;

/// How long an object's change of level of detail fades (ms): its old faces
/// dissolve as its new ones appear (`DrawRecord::lod_fade`, object.wgsl
/// `LOD_FADE_MS`; the viewer's `scene/lod_fade.rs`).
pub const LOD_FADE_MS: u32 = 250;

/// The value of `DrawRecord::identity[3]` for a record taking part in a
/// change of level that started at `start_ms` on the renderer's
/// `AnimClock`: the new faces' ([`DrawRecord::LOD_FADE_IN`]) or the old
/// ones' ([`DrawRecord::LOD_FADE_OUT`]). The start loses its two low bits
/// (4 ms at most) to the mode; 0 is none.
pub fn lod_fade_value(mode: u32, start_ms: u32) -> u32 {
    if mode & 3 == 0 { 0 } else { (start_ms & !3) | (mode & 3) }
}

/// Per-face GPU record (must match `DrawRecord` in common.wgsl).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct DrawRecord {
    pub model: [[f32; 4]; 4],
    pub base_color: [f32; 4],
    pub emissive: [f32; 4],
    pub uv_st: [f32; 4],
    pub params: [f32; 4],
    pub tex: [u32; 4],
    pub flags: [u32; 4],
    /// Legacy and PBR materials: normal map scale s, t, offset s, t.
    pub mat_uv: [f32; 4],
    /// Legacy material: specular map scale s, t, offset s, t (PBR: the
    /// metallic-roughness map's).
    pub spec_uv: [f32; 4],
    /// Legacy material: normal rotation, specular rotation, glossiness
    /// (exponent / 255), environment intensity (/ 255). PBR: normal,
    /// metallic-roughness and emissive map rotations, then 0 for full
    /// lighting or -1 to keep just glTF base colour and coverage.
    pub legacy: [f32; 4],
    /// Legacy material: specular light color (rgb, linear). PBR: emissive
    /// map scale s, t, offset s, t.
    pub spec_color: [f32; 4],
    /// Texture animation (flag `TEX_ANIM`): time origin on the renderer's
    /// `AnimClock` (ms; the frozen counter's f32 bits at rate 0), start,
    /// length, rate (f32 bits). `flags[3]` holds mode | size_x << 8 | size_y << 16.
    pub anim: [u32; 4],
    /// Texture animation: the texture entry's transform parts the animation
    /// leaves alone (`tex_anim::RecordAnim::constants`).
    pub anim_xf: [f32; 4],
    /// The rez effect of an object appearing (the viewer's `scene/rez.rs`):
    /// x the `AnimClock` ms it started at, y its mode (`rez_mode`) in the
    /// low byte, the line's length in ms above it (12 bits) and a look of
    /// its own in the 4 bits above (0: the frame's), z and w the world
    /// height of the object's bottom and its height (f32 bits).
    pub rez: [u32; 4],
    /// Finite portal cut: center.xyz and encoded horizontal entry direction.
    /// Only active with PORTAL_CLIP; zero is also a valid opening at the origin.
    pub portal_clip: [f32; 4],
    /// x: the face's identity for the order-independent transparency
    /// ([`oit_tie`]: the object's full id and the face's index hashed, the
    /// same on every launch; the stochastic masks are seeded by it and the
    /// triangle, oit_stochastic.rs). y: the prim's scene index plus one,
    /// shared by all its faces in the selection outline (zero is background).
    /// z: [`DrawRecord::MARKS`] and a rigged face's product range
    /// (skin_products.rs). w: its part in a change of its
    /// object's level of detail ([`lod_fade_value`], 0: none).
    pub identity: [u32; 4],
    /// Hair kind, one-based card-response block, first vertex and accessory tag.
    /// Low nibble 1 keeps the authored pelvic pose, 2..=4 are earrings,
    /// necklaces and bracelets. Jewelry bits 4 and 5 fix a known left or right side.
    /// Earrings use y and z for the fitted left and right pins instead of hair cards.
    /// Necklaces use y for the hinge distance forward (mm) and z for the resting incline (mrad).
    /// Bits 8..15 and 16..23 of w hold left and right hoop lengths in mm (0 for flexible drops).
    pub hair: [u32; 4],
}

/// The identity of a face for the order-independent transparency
/// (`DrawRecord::identity[0]`): a hash of the object's full id (its UUID,
/// not the region's local id) and of the face's index, the same on every
/// frame and every launch, whatever the order the objects were loaded in or
/// where their geometry sits (the stochastic masks are seeded by it; the
/// shader keeps the low 24 bits).
pub fn oit_tie(id: [u8; 16], face: u32) -> u32 {
    // FNV-1a over the id and the face, then a final mix so that every byte
    // reaches the low 24 bits
    let mut h: u32 = 0x811c_9dc5;
    for b in id.into_iter().chain(face.to_le_bytes()) {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^ (h >> 16)
}

/// Modes of `DrawRecord::rez` (`rez_apply` in object.wgsl).
pub mod rez_mode {
    /// Drawn as usual.
    pub const NONE: u32 = 0;
    /// Still loading: a glowing grid in the accent color.
    pub const HOLOGRAM: u32 = 1;
    /// Loaded: a line rising from its bottom reveals it.
    pub const SWEEP: u32 = 2;
    /// Leaving: the line comes down and leaves the grid.
    pub const DEREZ: u32 = 3;
    /// Loaded with no line for it: from the grid to the textures.
    pub const FADE: u32 = 4;
    /// Arriving: the line passes over it and hides nothing (a face still
    /// loading stays the grid, the others show their surface).
    pub const GLINT: u32 = 5;
}

impl Default for DrawRecord {
    fn default() -> Self {
        DrawRecord {
            model: Mat4::IDENTITY.to_cols_array_2d(),
            base_color: [1.0; 4],
            emissive: [0.0; 4],
            uv_st: [1.0, 1.0, 0.0, 0.0],
            params: [0.0, 0.0, 0.8, 0.5],
            tex: [
                crate::textures::WHITE,
                crate::textures::FLAT_NORMAL,
                crate::textures::WHITE,
                crate::textures::WHITE,
            ],
            flags: [0; 4],
            mat_uv: [1.0, 1.0, 0.0, 0.0],
            spec_uv: [1.0, 1.0, 0.0, 0.0],
            legacy: [0.0; 4],
            spec_color: [1.0, 1.0, 1.0, 0.0],
            identity: [0; 4],
            hair: [0; 4],
            anim: [0; 4],
            anim_xf: [0.0; 4],
            rez: [0; 4],
            portal_clip: [0.0; 4],
        }
    }
}

/// Shading available to a blended face in this frame's draw lists.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum BlendClass {
    #[default]
    Full,
    Diffuse,
    Pbr,
    Legacy,
}

/// Cached at record writes, before a frame knows which avatars are wet.
/// Keep the palette index small even for a million mostly opaque records.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BlendMaterial {
    Full,
    Static(BlendClass),
    Palette(BlendClass, u16),
}

impl BlendMaterial {
    pub(crate) fn of(record: &DrawRecord) -> Self {
        use flags::{ANCHORED, SKINNED};
        let class = record.blend_class();
        if class == BlendClass::Full {
            return Self::Full;
        }
        let [flags, matrix, ..] = record.flags;
        if flags & (SKINNED | ANCHORED) == 0 {
            return Self::Static(class);
        }
        // avatar_snow_base takes the root on a skin and rounds down
        // the attachment's joint. Only whole palette slots are tracked.
        if flags & SKINNED != 0 && !matrix.is_multiple_of(PALETTE_STRIDE) {
            return Self::Full;
        }
        u16::try_from(matrix / PALETTE_STRIDE).map_or(Self::Full, |slot| Self::Palette(class, slot))
    }
}

impl DrawRecord {
    /// Match the fragment shader assumptions. PBR and legacy keep all
    /// maps, while diffuse needs constant normal, specular and emissive maps.
    fn blend_class(&self) -> BlendClass {
        use crate::textures::{FLAT_NORMAL, WHITE};
        use flags::*;
        let excluded = EMISSIVE_MASK | PORTAL_EFFECT | PORTAL_CLIP | TERRAIN;
        if self.flags[0] & (ALPHA_BLEND | excluded) != ALPHA_BLEND || self.rez[1] & 0xff != rez_mode::NONE {
            return BlendClass::Full;
        }
        match self.flags[0] & (PBR | LEGACY_MAT) {
            PBR if self.legacy[3] >= 0.0 => BlendClass::Pbr,
            // display_material keeps glTF UVs, linear tint and coverage
            // when PBR lighting is off. Check the actual record as well as
            // its marker. TE glow in emissive.w has no effect on glTF here.
            PBR if self.legacy[3] == -1.0
                && self.tex[1..] == [FLAT_NORMAL, WHITE, WHITE]
                && self.params[1] == 0.0
                && self.params[2] == 1.0
                && self.emissive[..3] == [0.0; 3] =>
            {
                BlendClass::Diffuse
            }
            LEGACY_MAT => BlendClass::Legacy,
            0 if self.tex[1..] == [FLAT_NORMAL, WHITE, WHITE] => BlendClass::Diffuse,
            _ => BlendClass::Full,
        }
    }

    /// Bit of `identity[2]`: a foliage texture, a Linden tree or grass
    /// (Aurora Weather's canopy map, object.wgsl `fs_canopy`; worn objects
    /// never count).
    pub const FOLIAGE: u32 = 1;
    /// Bit of `identity[2]`: the vertices' normals are those of the face's
    /// own triangles (`own_normals`), so they tell under which angle it is
    /// seen (object.wgsl `sheet_lead`). Never on a rigged face, whose product
    /// range is beside it (skin_products.rs).
    pub const OWN_NORMALS: u32 = 1 << 19;
    /// What the scene writes in `identity[2]`; the rest is the record
    /// store's.
    pub const MARKS: u32 = Self::FOLIAGE | Self::OWN_NORMALS;

    pub fn foliage(&self) -> bool {
        self.identity[2] & Self::FOLIAGE != 0
    }

    pub fn set_foliage(&mut self, on: bool) {
        self.identity[2] = (self.identity[2] & !Self::FOLIAGE) | if on { Self::FOLIAGE } else { 0 };
    }

    pub fn set_own_normals(&mut self, on: bool) {
        self.identity[2] = (self.identity[2] & !Self::OWN_NORMALS) | if on { Self::OWN_NORMALS } else { 0 };
    }

    /// [`lod_fade_value`] mode of the faces of an object's new level: shown
    /// where the dither is below the fade's progress.
    pub const LOD_FADE_IN: u32 = 1;
    /// [`lod_fade_value`] mode of the faces of its old level: shown where
    /// the new ones are not, until they go.
    pub const LOD_FADE_OUT: u32 = 2;

    /// Its part in a change of its object's level of detail
    /// ([`lod_fade_value`], 0: none).
    pub fn lod_fade(&self) -> u32 {
        self.identity[3]
    }

    /// Keep picking metadata out of flags[0]'s packed HUD zoom and out of
    /// flags[3]'s texture-animation mode and dimensions.
    pub fn set_world_blend_pick(&mut self, enabled: bool) {
        self.flags[3] = (self.flags[3] & !flags::WORLD_BLEND_PICK) | if enabled { flags::WORLD_BLEND_PICK } else { 0 };
    }

    pub fn set_ignore_object_pick(&mut self, ignored: bool) {
        self.flags[3] = (self.flags[3] & !flags::IGNORE_OBJECT_PICK) | if ignored { flags::IGNORE_OBJECT_PICK } else { 0 };
    }

    /// Layer rank (0..=`flags::LAYER_RANK_MAX`) of a face that may lie
    /// exactly on another one, such as a worn layer made from the body's own
    /// mesh: the vertex shaders pull a higher rank toward the camera by a few
    /// depth steps (`layer_clip`), so the same layer wins on every face and
    /// after every rebuild, whatever the order of the draw records.
    pub fn set_layer_rank(&mut self, rank: u32) {
        let mask = flags::LAYER_RANK_MAX << flags::LAYER_RANK_SHIFT;
        self.flags[3] = (self.flags[3] & !mask) | ((rank.min(flags::LAYER_RANK_MAX)) << flags::LAYER_RANK_SHIFT);
    }

    /// Upper 16 bits of flags.x: visual HUD zoom in units of 1/4096.
    /// Zero means 1. The shader removes it from planar texture generation,
    /// before materials and animations, without enlarging every GPU record.
    pub fn set_hud_zoom(&mut self, zoom: f32) {
        let packed = if zoom == 1.0 {
            0
        } else {
            (zoom.clamp(0.1, 8.0) * 4096.0).round() as u32
        };
        self.flags[0] = (self.flags[0] & 0xffff) | (packed << 16);
    }

    /// Index of the anchor matrix that places the record (flag `ANCHORED`):
    /// the one its model is relative to, or its skeleton's when skinned.
    pub fn anchor(&self) -> Option<u32> {
        if self.flags[0] & flags::ANCHORED == 0 {
            return None;
        }
        Some(if self.flags[0] & flags::SKINNED != 0 {
            self.flags[1] + SKELETON_ANCHOR
        } else {
            self.flags[1]
        })
    }

    /// Place the record from anchor matrix `anchor`, or in the world. A
    /// skinned record keeps its palette in `flags[1]`: its anchor is that
    /// palette's own (`SKELETON_ANCHOR`), whatever is asked.
    pub fn set_anchor(&mut self, anchor: Option<u32>) {
        let skinned = self.flags[0] & flags::SKINNED != 0;
        match anchor {
            Some(a) => {
                self.flags[0] |= flags::ANCHORED;
                if !skinned {
                    self.flags[1] = a;
                }
            }
            None => {
                self.flags[0] &= !flags::ANCHORED;
                if !skinned {
                    self.flags[1] = 0;
                }
            }
        }
    }
}

/// One indexed draw referring to a record slot.
#[derive(Debug, Clone, Copy)]
pub struct DrawCmd {
    pub index_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub record: u32,
    /// World bounding sphere (center, radius) for the GPU occlusion test;
    /// radius 0 = never culled.
    pub bounds: [f32; 4],
}

impl DrawCmd {
    pub fn with_bounds(mut self, center: Vec3, radius: f32) -> Self {
        self.bounds = center.extend(radius).to_array();
        self
    }
}

/// One selected prim whose coverage must survive overlap with other prims.
#[derive(Debug, Clone)]
pub struct OutlinePrim {
    /// Face commands in the enclosing `OutlinePrims::draws`.
    pub draws: std::ops::Range<usize>,
    /// Bounding sphere in world or HUD coordinates. A zero radius requires
    /// the full viewport because the geometry has no reliable static bound.
    pub bounds: [f32; 4],
    pub root: bool,
}

/// Faces are contiguous per prim, with no allocation per selected object.
#[derive(Debug, Default)]
pub struct OutlinePrims {
    pub prims: Vec<OutlinePrim>,
    pub draws: Vec<DrawCmd>,
}

impl OutlinePrims {
    pub fn push(&mut self, root: bool, bounds: [f32; 4], draws: impl IntoIterator<Item = DrawCmd>) {
        let start = self.draws.len();
        self.draws.extend(draws);
        if self.draws.len() > start {
            self.prims.push(OutlinePrim {
                draws: start..self.draws.len(),
                bounds,
                root,
            });
        }
    }

    /// Join the lists from two independent scene workers.
    pub fn append(&mut self, other: &mut Self) {
        let offset = self.draws.len();
        for prim in &mut other.prims {
            prim.draws.start += offset;
            prim.draws.end += offset;
        }
        self.draws.append(&mut other.draws);
        self.prims.append(&mut other.prims);
    }

    pub fn clear(&mut self) {
        self.prims.clear();
        self.draws.clear();
    }

    fn copy_from(&mut self, src: &Self) {
        self.prims.clone_from(&src.prims);
        self.draws.clone_from(&src.draws);
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(crate) struct DrawIndexedIndirect {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

impl From<&DrawCmd> for DrawIndexedIndirect {
    fn from(d: &DrawCmd) -> Self {
        DrawIndexedIndirect {
            index_count: d.index_count,
            instance_count: 1,
            first_index: d.first_index,
            base_vertex: d.base_vertex,
            first_instance: d.record,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ShadowCaster {
    pub cmd: DrawCmd,
    pub center: Vec3,
    pub radius: f32,
    /// Shadow casters: the face is masked or blended, its shadow is alpha
    /// tested (`fs_shadow`); the others are drawn depth only.
    pub alpha: bool,
    /// The face is drawn on both its sides (a double-sided material): it
    /// casts from both, where a one-sided face casts from its side turned
    /// to the light only (`shadow_cull::path::SIDES`).
    pub two_sided: bool,
}

/// How faint a blended fragment `RiggedBlendDepth::Exact` still composes in
/// its exact place. A fainter one is of the haze of its pixel
/// (blend_exact.rs): mixed with the other faint ones between the nearest and
/// the farthest of them, at a fraction of the cost. What the haze gets wrong
/// is the alpha of one of its fragments times another alpha, so the finer
/// levels show no difference and the coarser ones a slight one where many
/// soft layers lie on one another (hair, foliage, veils).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BlendPrecision {
    /// From 8/255 of alpha (3 %).
    #[default]
    Full,
    /// From 16/255 (6 %).
    High,
    /// From 32/255 (13 %).
    Balanced,
    /// From 64/255 (25 %).
    Fast,
}

impl BlendPrecision {
    /// The alpha, in 255ths, up to which a fragment takes no slot
    /// (`BlendOrderInfo::faint` of object.wgsl).
    pub fn faint(self) -> u32 {
        match self {
            BlendPrecision::Full => 8,
            BlendPrecision::High => 16,
            BlendPrecision::Balanced => 32,
            BlendPrecision::Fast => 64,
        }
    }
}

/// Bounds on raw texture alpha times base alpha in the rigged passes.
/// `Half` and `Opaque` are upper bounds only. Even `Opaque` can have
/// holes. The uniform variants also exclude every texel below 0.5.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RiggedCoverage {
    Fringe,
    Half,
    Opaque,
    UniformHalf,
    UniformOpaque,
}

impl RiggedCoverage {
    /// Only these fixed slot numbers have a permanent one-texel texture
    /// with full alpha. A streaming slot may point at such a layer for
    /// one frame and change without any write to the draw record.
    pub(crate) fn fixed_alpha(slot: u32) -> bool {
        use crate::textures::{BLACK, FLAT_NORMAL, MISSING, PLACEHOLDER, WHITE};
        matches!(slot, WHITE | FLAT_NORMAL | BLACK | PLACEHOLDER | MISSING)
    }

    pub(crate) fn of(record: &DrawRecord) -> Self {
        let alpha = record.base_color[3];
        // depth_contact gives the solid core of a portal full coverage.
        // fs_blend handles its surface before testing the split.
        if record.flags[0] & flags::PORTAL_EFFECT != 0 || !alpha.is_finite() {
            return Self::Opaque;
        }
        // UNORM texture alpha is at most one. Leave equality to the shader.
        if alpha < 0.5 {
            return Self::Fringe;
        }
        match (Self::fixed_alpha(record.tex[0]), alpha < 0.95) {
            (false, true) => Self::Half,
            (false, false) => Self::Opaque,
            (true, true) => Self::UniformHalf,
            (true, false) => Self::UniformOpaque,
        }
    }
}

/// How the blended faces of rigged meshes (`DrawLists::blend_depth`) write
/// depth.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RiggedBlendDepth {
    /// From 1/255 of alpha as they are drawn, into the scene depth, as the
    /// Legacy Viewer (LLDrawPoolAlpha::forwardRender(true), #499).
    #[default]
    Write,
    /// Only where at least half covered, in a depth pass before their
    /// colour, which is then drawn without depth (#556). A layer of mesh
    /// hair drawn first is then hidden behind every strand of the layers
    /// over it that is half covered or more: a strand at 70 % shows what
    /// lies behind the hair through it, not the layer under it (#935).
    HalfCovered,
    /// From 1/255 as they are drawn, as the Legacy Viewer, but into a copy
    /// of the scene depth (#948): the layers of one hair compose in their
    /// drawing order, and the scene depth then takes them only where at
    /// least half covered, so that the glass, water and particles drawn
    /// after them are not hidden by a soft fringe (#556). But a soft strand
    /// edge drawn first then hides the strands drawn after it behind it: the
    /// triangles of one face, not drawn back to front (the Legacy Viewer
    /// reorders them for the vertex cache, LLVolumeFace::cacheOptimize),
    /// leave shards where the scene behind shows through the hair (#935).
    Layered,
    /// Their depth where nearly opaque (95 %) before any of their colour;
    /// then run by run (`DrawLists::blend_depth_runs`: the meshes worn on
    /// one attachment point of one skeleton) their colour, depth tested,
    /// and their depth where at least half covered, which the runs drawn
    /// after them and the rest of the scene see. A layer is hidden only
    /// behind what nearly covers it, the triangles of one face and the
    /// meshes of one point never hide each other by a faint edge (#935),
    /// a mesh of another point drawn after them (a body under the hair) is
    /// hidden behind their strands from 50 % on, as with `HalfCovered`;
    /// no halo (#556). But a strand between 50 and 95 % hides nothing drawn
    /// after it: an inner layer drawn after the outer one, darker, showed
    /// over it in patches the shape of its triangles (#935).
    Runs,
    /// In their drawing order (`DrawCmd`s in the Legacy Viewer's order, the
    /// triangles of a mesh in its order, `aurora_assets::legacy_triangle_order`),
    /// object by object (`DrawLists::blend_depth_runs`): first its texels at
    /// least half covered, each writing its depth as it is drawn, as the
    /// Legacy Viewer from 1/255; then its fainter texels, depth tested,
    /// writing nothing. A strand hides what is drawn after it behind it only
    /// where it is at least half covered: hair made inner layer first
    /// composes as its creator saw it, a layer drawn after another and
    /// behind it no longer shows over it (#935), a soft edge hides nothing
    /// (no shards, #935 after #948), and the scene depth holds the hair
    /// where half covered only (no halo, #556). Within one object the
    /// fringes come after all of its strands. But a fainter texel hides
    /// nothing drawn after it: under a sheer dress whose alpha wavers around
    /// one half, a layer drawn after it (a body add-on) showed through in
    /// speckles, hidden where the dress is half covered, over it elsewhere
    /// (#1300).
    Split,
    /// `Split`, one object per run, into a copy of the scene depth
    /// (`Targets::blend_layers`), each run's fringes then writing their depth
    /// there from 1/255 (#1300): a mesh drawn after another and behind it is
    /// hidden by any of its texels, as with the Legacy Viewer's 1/255, while
    /// the texels of one object still never hide each other by a soft edge
    /// (no shards, #935). The scene depth then takes the rigged faces where
    /// half covered only, for the glass, water and particles drawn after
    /// them (no halo, #556).
    Layers,
    /// Every blended face of the view, rigged or not, composed in the true
    /// order of its fragments at each pixel, whatever order the faces are
    /// drawn in (blend_exact.rs): a pass files where each fragment lies and
    /// its alpha in the front of its pixel, a second one adds each
    /// fragment's colour scaled by what the fragments in front of it let
    /// through. What is in front is in front, whatever the kind of object:
    /// no shards (#935), no layer over another (#935), no halo (#556), and
    /// faces that cross or fold over themselves are right too. Every layer
    /// shows through the ones in front of it as far as their alpha lets it,
    /// a body add-on under a sheer dress included (#1300). The scene depth
    /// still takes the rigged faces where half covered, for the particles
    /// drawn after them.
    Exact,
}

/// Visible draws for a frame, built by the world.
#[derive(Default)]
pub struct DrawLists {
    /// Select clipped depth/shadow variants only while an avatar is entering.
    pub portal_clipping: bool,
    /// Invisible water exclusion surfaces, in the CPU culling fallback.
    pub water_exclusion: Vec<DrawCmd>,
    /// Own HUD attachments, drawn after post-processing with their own depth.
    pub hud_view: Option<HudView>,
    pub hud_opaque: Vec<DrawCmd>,
    pub hud_blend: Vec<DrawCmd>,
    pub hud_debug_red: Vec<DrawCmd>,
    pub hud_debug_blue: Vec<DrawCmd>,
    /// Classic terrain (detail textures).
    pub terrain: Vec<DrawCmd>,
    /// PBR terrain (glTF materials), opaque: its own shader.
    pub terrain_pbr: Vec<DrawCmd>,
    /// PBR terrain whose alpha needs to be tested in the depth prepass.
    pub terrain_mask: Vec<DrawCmd>,
    pub opaque: Vec<DrawCmd>,
    /// Local creation hologram: depth tested, without writing pick depth,
    /// casting shadows or entering reflections / probes.
    pub creation_preview: Vec<DrawCmd>,
    /// Collision shapes of the build selection, depth tested without
    /// affecting world depth, picking, shadows or reflections.
    pub physics_shapes: Vec<DrawCmd>,
    pub opaque_two_sided: Vec<DrawCmd>,
    pub mask: Vec<DrawCmd>,
    pub mask_two_sided: Vec<DrawCmd>,
    pub water: Vec<DrawCmd>,
    pub water_events: Vec<crate::WaterEvent>,
    pub water_contacts: Vec<crate::WaterEvent>,
    pub water_ground: crate::WaterGround,
    /// The wind's sea this frame (water_sea.rs): the swell every water
    /// sampler shares.
    pub water_sea: crate::water_sea::Sea,
    /// The sea grid's shore map asked for this frame (water_shore.rs), with
    /// the meshes drawn into it; its cells come back a few frames later in
    /// `Renderer::shore_maps`.
    pub water_shore: Option<crate::water_shore::ShoreRequest>,
    /// The Sea panel's Spray (1: as a real sea throws; 0: none): how much
    /// fuzz the breaking crests carry (water_effects.rs `crest_mist`).
    pub water_spray: f32,
    /// Rain prototype: the terrain's heights around the camera.
    pub rain_ground: crate::RainGround,
    /// Aurora Weather's fog: the ground it pools on.
    pub fog_ground: FogGround,
    /// Sorted back to front, the first `blend_depth` apart (below).
    pub blend: Vec<DrawCmd>,
    /// The blended faces under the water while the camera is above it, back
    /// to front, the rigged first: drawn before the water and the scene copy
    /// it refracts, writing depth, without glow (POOL_ALPHA_PRE_WATER). A
    /// face crossing the surface is in both lists, clipped to each side.
    pub blend_under_water: Vec<DrawCmd>,
    /// The first `blend_depth` entries of `blend` are rigged faces (worn
    /// rigged meshes, animesh): drawn before the other blended faces and
    /// writing depth, so that a layer in front (mesh hair) hides what is
    /// behind it (eyelashes) whatever the order of the two objects
    /// (LLDrawPoolAlpha::render: forwardRender(true) first, depth written).
    pub blend_depth: usize,
    /// Filled at packet submission from this frame's draw records, in
    /// the order of the rigged prefix. Missing entries keep every face.
    pub blend_coverage: Vec<RiggedCoverage>,
    /// Blend shader classes in draw order. Empty before packet submission.
    /// Missing entries use full shading.
    pub blend_materials: Vec<BlendClass>,
    /// How those rigged faces write their depth.
    pub blend_depth_mode: RiggedBlendDepth,
    /// `RiggedBlendDepth::Exact` is what is asked, but the faces are given
    /// sorted while the video memory has no room for it
    /// (`RenderStats::blend_exact_refused`): it is tried again.
    pub blend_exact_held: bool,
    /// The chosen Exact order was unavailable even before allocating
    /// the fronts (MSAA or a device without the early depth test).
    pub blend_exact_blocked: bool,
    /// `RiggedBlendDepth::Exact`: from which alpha a fragment is composed
    /// in its exact place.
    pub blend_precision: BlendPrecision,
    /// `RiggedBlendDepth::Runs` (one attachment point), `Split` (one object
    /// per point) and `Layers` (one object): where each run of faces ends
    /// in the first `blend_depth` entries of `blend` (increasing, the last
    /// one `blend_depth`).
    pub blend_depth_runs: Vec<u32>,
    /// `RiggedBlendDepth::Layers`: the ends, among `blend_depth_runs`, of the
    /// runs drawn writing their depth on the copy only where nearly opaque
    /// (eyelashes and brows drawn before the hair, #2121; increasing).
    pub blend_depth_quiet: Vec<u32>,
    /// Per `blend` entry: the face has glow (drawn into the glow right
    /// after it, as LLDrawPoolAlpha's emissives).
    pub blend_glow: Vec<bool>,
    /// Per `blend` entry: select the unculled twin only for double-sided faces.
    pub blend_double_sided: Vec<bool>,
    /// Per `blend` entry: the avatar it belongs to is marked with water or
    /// snow. Filled as the frame is handed over, with the marks its palettes
    /// went out with; empty where nobody is.
    pub blend_weather: Vec<bool>,
    /// Per `blend_under_water` entry: the same sidedness rule before water.
    pub blend_under_double_sided: Vec<bool>,
    pub shadow_casters: Vec<ShadowCaster>,
    /// Aurora Weather, CPU lists only: what the rain's shelter map takes in
    /// its square around the camera, shadows or not: what stands still
    /// (no avatar, worn, rigged or physical object), blended faces too (a
    /// glass roof), as the GPU culling's shelter bin (cull.wgsl).
    pub shelter_casters: Vec<ShadowCaster>,
    /// Terrain chunks casting shadows: drawn depth only like the opaque
    /// casters, else with the terrain's own alpha test (`fs_shadow_terrain`),
    /// never through `fs_shadow`.
    pub terrain_shadow_casters: Vec<ShadowCaster>,
    /// Opaque and alpha-masked draws for the planar reflection passes
    /// (water and mirror); drawn without face culling, alpha tested.
    /// With their bounds: each reflection pass culls them to its own frustum.
    pub reflection: Vec<ShadowCaster>,
    /// Blended faces for the mirror, in view or not, with their bounds
    /// (`DrawCmd::bounds`): the first `reflection_blend_rigged` are rigged
    /// faces in the Legacy Viewer's order (drawn first, writing depth, as
    /// `blend_depth`), the others in any order (the mirror sorts them back
    /// to front from its own camera).
    pub reflection_blend: Vec<DrawCmd>,
    pub reflection_blend_rigged: usize,
    /// `reflection` without avatars, their attachments and animesh: what a
    /// static reflection probe captures (LLViewerWindow::cubeSnapshot).
    pub probe: Vec<ShadowCaster>,
    /// The blended faces of those objects: a capture does not draw them, its
    /// shadow map does.
    pub probe_blend: Vec<ShadowCaster>,
    pub reflection_terrain: Vec<DrawCmd>,
    /// `reflection_terrain` of the PBR regions (their own shader).
    pub reflection_terrain_pbr: Vec<DrawCmd>,
    /// Particles, sorted back to front.
    pub particles: Vec<ParticleInstance>,
    /// Non-blended faces with glow (LL PASS_GLOW): drawn again to
    /// accumulate the glow amount in the scene alpha, before the blended
    /// faces (which dim the glow behind them).
    pub glow: Vec<DrawCmd>,
    /// Glowing faces drawn opaque here but in LL's alpha pool (rigged or
    /// glowing faces whose texture has an alpha channel, LLFace::canRenderAsMask):
    /// each first dims the glow under it by its alpha, then adds its own,
    /// so stacked body / clothing layers do not add up.
    pub glow_alpha: Vec<DrawCmd>,
    /// The faces that are lights (glowing, full bright, of a light prim), while
    /// the lens draws discs (`DepthOfField::highlights`): drawn once more into
    /// the mask it knows them by (bokeh.rs). Empty otherwise.
    pub lens_lights: Vec<DrawCmd>,
    /// Debug "Show transparency" (LLDrawPoolAlpha::renderDebugAlpha):
    /// blended, alpha-masked and invisible faces in translucent red...
    pub debug_red: Vec<DrawCmd>,
    /// ... and faces masked by their material in blue.
    pub debug_blue: Vec<DrawCmd>,
    /// Dev Toolbox "Pass and alpha per face": opaque faces in green, faces
    /// left hidden (fully transparent) in yellow; masked ones go to
    /// `debug_blue`, blended ones to `debug_red`.
    pub debug_green: Vec<DrawCmd>,
    pub debug_yellow: Vec<DrawCmd>,
    /// Parcel ownership and property lines, on existing terrain geometry.
    pub land_overlay: Vec<DrawCmd>,
    /// Hide build highlights behind scene depth. Applies to world and HUD objects.
    pub selection_occlusion: bool,
    /// Detailed build selection, root in yellow and linked children in blue.
    pub select_root: Vec<DrawCmd>,
    pub select_child: Vec<DrawCmd>,
    pub hud_select_root: Vec<DrawCmd>,
    pub hud_select_child: Vec<DrawCmd>,
    /// Build selection outlines. All faces of a prim share its record identity
    /// and use the colour of its root or child role.
    pub select_outline_root: Vec<DrawCmd>,
    pub select_outline_child: Vec<DrawCmd>,
    pub hud_select_outline_root: Vec<DrawCmd>,
    pub hud_select_outline_child: Vec<DrawCmd>,
    /// Independently outlined prims: every prim when showing through walls,
    /// or prims with transparent faces when testing against scene depth.
    pub select_outline_prims: OutlinePrims,
    pub hud_select_outline_prims: OutlinePrims,
    /// Selected texture faces (LLPipeline::renderSelectedFaces).
    pub select_faces: Vec<DrawCmd>,
    pub hud_select_faces: Vec<DrawCmd>,
    /// The faces of `select_faces` / `hud_select_faces` picked with the
    /// build tool's Select face mode: they also get the face-select
    /// pattern laid along their texture mapping (LLFace::renderSelected).
    pub select_pattern: Vec<DrawCmd>,
    pub hud_select_pattern: Vec<DrawCmd>,
    /// The poser subject's skinned faces, while a part is hovered: the part
    /// is kept on them by its joints (`FrameParams::part_joints`).
    pub part_faces: Vec<DrawCmd>,
    /// LiveMesh's Fit lab (fit_clip.rs): the garment's faces, and the
    /// faces of the bodies that wear it, on the avatars it is checked on.
    pub fit_garment: Vec<DrawCmd>,
    pub fit_body: Vec<DrawCmd>,
    /// Impostor pictures to take this frame (at most `IMPOSTOR_CAPTURES`).
    pub impostor_captures: Vec<ImpostorCapture>,
    /// Impostor cards to draw.
    pub impostor_sprites: Vec<ImpostorSprite>,
    /// GPU draw lists this frame (gpu_cull.rs): the opaque and masked main
    /// draws, the object shadow casters and the reflection / probe draws
    /// are culled by the GPU from the scene's tables, so those lists hold
    /// only what the CPU still draws (terrain). None: CPU lists only.
    pub gpu: Option<crate::gpu_cull::GpuCullView>,
}

/// Impostor atlas: square tiles of `IMPOSTOR_TILE` pixels.
pub const IMPOSTOR_TILE: u32 = 256;
/// A physical page holds sixteen pictures (8 MiB). Keep this in sync with
/// `impostor_tiles_per_row` in object.wgsl.
pub const IMPOSTOR_TILES_PER_ROW: u32 = 4;
pub(crate) const IMPOSTOR_PAGE_TILES: u32 = IMPOSTOR_TILES_PER_ROW * IMPOSTOR_TILES_PER_ROW;
/// The initial number of slots in the scene, independent of GPU pages.
pub const IMPOSTOR_TILES: u32 = 64;
/// At most 128 MiB of pictures. Offscreen pictures are reclaimed first.
pub const IMPOSTOR_MAX_TILES: u32 = 256;
/// A visible avatar waiting for a picture uses a cheap silhouette card.
pub const IMPOSTOR_PENDING: u32 = 1 << 30;
/// Impostor pictures taken per frame.
pub const IMPOSTOR_CAPTURES: usize = 2;

/// Picture of an avatar for its impostor: an orthographic view framing its
/// bounding sphere, seen from the camera.
#[derive(Debug, Clone)]
pub struct ImpostorCapture {
    pub tile: u32,
    pub eye: Vec3,
    pub view: Mat4,
    /// Half size of the framed square (m).
    pub half: f32,
    /// Depth range from the eye (m).
    pub depth: f32,
    pub opaque: Vec<DrawCmd>,
    pub blend: Vec<DrawCmd>,
}

/// Flag of `ImpostorSprite::tile`: the picture is all fullbright (the
/// silhouette of an avatar over the complexity limit), so its card takes no
/// haze on a classic sky, as the silhouette drawn in full.
pub const IMPOSTOR_FULLBRIGHT: u32 = 1 << 31;

/// Impostor card: `center ± right ± up` (half extents, world space).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ImpostorSprite {
    pub center: [f32; 3],
    /// Atlas tile, with `IMPOSTOR_FULLBRIGHT`.
    pub tile: u32,
    pub right: [f32; 3],
    pub up: [f32; 3],
    /// Wearer's draw record for camera focus. `u32::MAX` leaves the
    /// card out of the pick, independently of its picture or atlas slot.
    pub record: u32,
}

impl DrawLists {
    /// An Exact view can temporarily arrive sorted while short of memory.
    pub(crate) fn split_materials(&self) -> bool {
        !self.blend_exact_held && matches!(self.blend_depth_mode, RiggedBlendDepth::Split | RiggedBlendDepth::Layers)
    }

    /// Keep a mixed or incomplete indirect draw on the full shader. Never
    /// turn alternating materials into extra commands to switch pipelines.
    pub(crate) fn color_only_run(&self, run: std::ops::Range<u32>) -> bool {
        self.blend_materials
            .get(run.start as usize..run.end as usize)
            .is_some_and(|faces| !faces.is_empty() && faces.iter().all(|&class| class == BlendClass::Diffuse))
    }

    /// Remove build object decorations from a photo while retaining HUD
    /// attachments and the other lists used by photo tools.
    pub(crate) fn clear_object_highlights(&mut self) {
        self.selection_occlusion = false;
        self.select_root.clear();
        self.select_child.clear();
        self.hud_select_root.clear();
        self.hud_select_child.clear();
        self.select_outline_root.clear();
        self.select_outline_child.clear();
        self.hud_select_outline_root.clear();
        self.hud_select_outline_child.clear();
        self.select_outline_prims.clear();
        self.hud_select_outline_prims.clear();
    }

    /// Remove viewer dressing while retaining geometry, particles and required vision restrictions.
    pub(crate) fn strip_viewer_overlays(&mut self) {
        self.hud_view = None;
        self.hud_opaque.clear();
        self.hud_blend.clear();
        self.hud_debug_red.clear();
        self.hud_debug_blue.clear();
        self.creation_preview.clear();
        self.physics_shapes.clear();
        self.debug_red.clear();
        self.debug_blue.clear();
        self.debug_green.clear();
        self.debug_yellow.clear();
        self.land_overlay.clear();
        self.clear_object_highlights();
        self.select_faces.clear();
        self.hud_select_faces.clear();
        self.select_pattern.clear();
        self.hud_select_pattern.clear();
        self.part_faces.clear();
        self.fit_garment.clear();
        self.fit_body.clear();
    }
    /// Make `self` a copy of `src`, keeping the memory `self` already has:
    /// the lists of a frame packet, filled again every frame.
    pub fn copy_from(&mut self, src: &DrawLists) {
        self.hud_view = src.hud_view;
        self.hud_opaque.clone_from(&src.hud_opaque);
        self.hud_blend.clone_from(&src.hud_blend);
        self.hud_debug_red.clone_from(&src.hud_debug_red);
        self.hud_debug_blue.clone_from(&src.hud_debug_blue);
        self.terrain.clone_from(&src.terrain);
        self.terrain_pbr.clone_from(&src.terrain_pbr);
        self.terrain_mask.clone_from(&src.terrain_mask);
        self.portal_clipping = src.portal_clipping;
        self.opaque.clone_from(&src.opaque);
        self.creation_preview.clone_from(&src.creation_preview);
        self.physics_shapes.clone_from(&src.physics_shapes);
        self.opaque_two_sided.clone_from(&src.opaque_two_sided);
        self.mask.clone_from(&src.mask);
        self.mask_two_sided.clone_from(&src.mask_two_sided);
        self.water.clone_from(&src.water);
        self.water_exclusion.clone_from(&src.water_exclusion);
        self.blend.clone_from(&src.blend);
        self.blend_under_water.clone_from(&src.blend_under_water);
        self.blend_glow.clone_from(&src.blend_glow);
        self.blend_double_sided.clone_from(&src.blend_double_sided);
        self.blend_weather.clone_from(&src.blend_weather);
        self.blend_under_double_sided.clone_from(&src.blend_under_double_sided);
        self.blend_depth = src.blend_depth;
        self.blend_coverage.clone_from(&src.blend_coverage);
        // Classification belongs to the submitted records of this packet.
        self.blend_materials.clear();
        self.blend_depth_mode = src.blend_depth_mode;
        self.blend_exact_held = src.blend_exact_held;
        self.blend_exact_blocked = src.blend_exact_blocked;
        self.blend_precision = src.blend_precision;
        self.blend_depth_runs.clone_from(&src.blend_depth_runs);
        self.blend_depth_quiet.clone_from(&src.blend_depth_quiet);
        self.shadow_casters.clone_from(&src.shadow_casters);
        self.shelter_casters.clone_from(&src.shelter_casters);
        self.terrain_shadow_casters.clone_from(&src.terrain_shadow_casters);
        self.reflection.clone_from(&src.reflection);
        self.reflection_blend.clone_from(&src.reflection_blend);
        self.reflection_blend_rigged = src.reflection_blend_rigged;
        self.probe.clone_from(&src.probe);
        self.probe_blend.clone_from(&src.probe_blend);
        self.reflection_terrain.clone_from(&src.reflection_terrain);
        self.reflection_terrain_pbr.clone_from(&src.reflection_terrain_pbr);
        self.particles.clone_from(&src.particles);
        self.water_events.clone_from(&src.water_events);
        self.water_contacts.clone_from(&src.water_contacts);
        self.water_ground.clone_from(&src.water_ground);
        self.water_sea = src.water_sea;
        self.water_shore.clone_from(&src.water_shore);
        self.water_spray = src.water_spray;
        self.rain_ground.clone_from(&src.rain_ground);
        self.fog_ground.clone_from(&src.fog_ground);
        self.glow.clone_from(&src.glow);
        self.glow_alpha.clone_from(&src.glow_alpha);
        self.lens_lights.clone_from(&src.lens_lights);
        self.debug_red.clone_from(&src.debug_red);
        self.debug_blue.clone_from(&src.debug_blue);
        self.debug_green.clone_from(&src.debug_green);
        self.debug_yellow.clone_from(&src.debug_yellow);
        self.land_overlay.clone_from(&src.land_overlay);
        self.selection_occlusion = src.selection_occlusion;
        self.select_root.clone_from(&src.select_root);
        self.select_child.clone_from(&src.select_child);
        self.hud_select_root.clone_from(&src.hud_select_root);
        self.hud_select_child.clone_from(&src.hud_select_child);
        self.select_outline_root.clone_from(&src.select_outline_root);
        self.select_outline_child.clone_from(&src.select_outline_child);
        self.hud_select_outline_root.clone_from(&src.hud_select_outline_root);
        self.hud_select_outline_child.clone_from(&src.hud_select_outline_child);
        self.select_outline_prims.copy_from(&src.select_outline_prims);
        self.hud_select_outline_prims.copy_from(&src.hud_select_outline_prims);
        self.select_faces.clone_from(&src.select_faces);
        self.hud_select_faces.clone_from(&src.hud_select_faces);
        self.select_pattern.clone_from(&src.select_pattern);
        self.hud_select_pattern.clone_from(&src.hud_select_pattern);
        self.part_faces.clone_from(&src.part_faces);
        self.fit_garment.clone_from(&src.fit_garment);
        self.fit_body.clone_from(&src.fit_body);
        self.impostor_captures.clone_from(&src.impostor_captures);
        self.impostor_sprites.clone_from(&src.impostor_sprites);
        self.gpu = src.gpu;
    }

    pub fn clear(&mut self) {
        self.hud_view = None;
        self.hud_opaque.clear();
        self.hud_blend.clear();
        self.hud_debug_red.clear();
        self.hud_debug_blue.clear();
        self.terrain.clear();
        self.terrain_pbr.clear();
        self.terrain_mask.clear();
        self.portal_clipping = false;
        self.opaque.clear();
        self.creation_preview.clear();
        self.physics_shapes.clear();
        self.opaque_two_sided.clear();
        self.mask.clear();
        self.mask_two_sided.clear();
        self.water.clear();
        self.water_exclusion.clear();
        self.blend.clear();
        self.blend_under_water.clear();
        self.blend_depth = 0;
        self.blend_coverage.clear();
        self.blend_materials.clear();
        self.blend_depth_mode = RiggedBlendDepth::default();
        self.blend_exact_held = false;
        self.blend_exact_blocked = false;
        self.blend_precision = BlendPrecision::default();
        self.blend_depth_runs.clear();
        self.blend_depth_quiet.clear();
        self.shadow_casters.clear();
        self.shelter_casters.clear();
        self.terrain_shadow_casters.clear();
        self.reflection.clear();
        self.reflection_blend.clear();
        self.reflection_blend_rigged = 0;
        self.probe.clear();
        self.probe_blend.clear();
        self.reflection_terrain.clear();
        self.reflection_terrain_pbr.clear();
        self.particles.clear();
        self.water_events.clear();
        self.water_contacts.clear();
        self.water_ground = Default::default();
        self.water_shore = None;
        self.rain_ground = Default::default();
        self.fog_ground = Default::default();
        self.glow.clear();
        self.blend_glow.clear();
        self.blend_double_sided.clear();
        self.blend_weather.clear();
        self.blend_under_double_sided.clear();
        self.glow_alpha.clear();
        self.lens_lights.clear();
        self.debug_red.clear();
        self.debug_blue.clear();
        self.debug_green.clear();
        self.debug_yellow.clear();
        self.land_overlay.clear();
        self.clear_object_highlights();
        self.select_faces.clear();
        self.hud_select_faces.clear();
        self.select_pattern.clear();
        self.hud_select_pattern.clear();
        self.part_faces.clear();
        self.fit_garment.clear();
        self.fit_body.clear();
        self.impostor_captures.clear();
        self.impostor_sprites.clear();
        self.gpu = None;
    }

    pub fn total(&self) -> usize {
        self.water_exclusion.len()
            + self.hud_opaque.len()
            + self.hud_blend.len()
            + self.hud_debug_red.len()
            + self.hud_debug_blue.len()
            + self.terrain.len()
            + self.terrain_pbr.len()
            + self.terrain_mask.len()
            + self.opaque.len()
            + self.creation_preview.len()
            + self.physics_shapes.len()
            + self.opaque_two_sided.len()
            + self.mask.len()
            + self.mask_two_sided.len()
            + self.water.len()
            + self.blend.len()
            + self.blend_under_water.len()
    }
}

/// One particle quad (instance data, 80 bytes): facing the camera, or for a
/// ribbon (`particle_flags::RIBBON`) the segment between two links, flat in
/// the world.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Default)]
pub struct ParticleInstance {
    /// The quad's centre; for a ribbon, the particle's end of the segment.
    pub pos: [f32; 3],
    /// Bindless texture slot.
    pub texture: u32,
    pub size: [f32; 2],
    /// `particle_flags` bits.
    pub flags: u32,
    /// Straight RGBA, sRGB encoded.
    pub color: [u8; 4],
    /// Orientation axis of a velocity-aligned particle or of a line; for a
    /// ribbon, the width of the particle's end: its direction, as long as
    /// the ribbon is wide there.
    pub axis: [f32; 3],
    pub glow: f32,
    /// Ribbons: the parent's end of the segment, and its glow.
    pub prev_pos: [f32; 3],
    pub prev_glow: f32,
    /// Ribbons: the width of the parent's end, as `axis` is the particle's.
    pub prev_axis: [f32; 3],
    /// Ribbons: the colour of the parent's end, as `color`.
    pub prev_color: [u8; 4],
}

pub mod particle_flags {
    /// Not lit by the environment.
    pub const EMISSIVE: u32 = 1;
    /// Additive blending (destination factor ONE).
    pub const ADDITIVE: u32 = 2;
    /// Quad facing the camera, stretched along its world-space `axis`.
    pub const AXIS: u32 = 4;
    /// Velocity-oriented billboard: project its axis onto the viewing plane.
    pub const FOLLOW_VELOCITY: u32 = 8;
    /// A segment of a line of light (the weather's lightning): with `AXIS`,
    /// soft across its width only, so that segments end to end make one
    /// unbroken line instead of a string of beads.
    pub const LINE: u32 = 16;
    /// A ribbon's segment, flat in the world between the particle's end
    /// (`pos`, `axis`, `color`, `glow`) and its parent's (`prev_*`), as
    /// LLVOPartGroup::getGeometry draws it: it does not turn to the camera,
    /// and does not fade where it lies on a surface.
    pub const RIBBON: u32 = 32;
    /// A light pillar (Aurora Weather's), with `AXIS`: a bright core in a
    /// soft halo across its width, brightest where it starts and fading
    /// toward its top. The colour's alpha is where it starts on its height:
    /// 0 at its foot (the lamp, the axis's start), 255 at its top.
    pub const PILLAR: u32 = 64;
    /// No picture of its own, or not here yet: the default particle, a soft
    /// round dot, whatever the slot. Slot 0 alone does not say so: it is the
    /// plain white of "Blank" too, which fills its quad.
    pub const DOT: u32 = 256;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointLight {
    pub position: Vec3,
    pub radius: f32,
    /// Linear color premultiplied by intensity.
    pub color: Vec3,
    pub falloff: f32,
    /// A light with a texture lights its frustum only, through the texture.
    pub projector: Option<Projector>,
    /// Half the diagonal of the prim the light shines from (m): what lies
    /// that near the light (its bulb, its lamp's body) does not shadow it in
    /// the traced light (rt_lights.wgsl). 0 for lights of no prim.
    pub source_radius: f32,
    /// What the light shines from, the same number at every frame, for what
    /// follows a light from a frame to the next (how far it moved, for the
    /// history of its traced shadow): its prim's object index plus one, the
    /// `CullFace::object` of the prim's faces plus one, which its traced
    /// rays pass (rt_lights.wgsl `light_blocked`). 0 for lights of no prim,
    /// which stay where they are.
    pub source_id: u32,
}

impl PointLight {
    /// Whether it takes light away instead of giving it: its colour is below
    /// zero, a studio light's that darkens.
    pub fn takes_light(&self) -> bool {
        self.color.min_element() < 0.0
    }
}

/// Frustum and texture of a projector (a prim light with a light texture),
/// as LLPipeline::setupSpotLight gives them to spotLightF.glsl (originally
/// LGPL 2.1, Linden Research / Firestorm), in world space instead of screen
/// space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projector {
    /// World to the projected texture: after the divide by w, x and y are
    /// in 0..1 inside the frustum; z < 0 (before the divide) behind its
    /// near plane.
    pub matrix: Mat4,
    /// Apex of the frustum (angular attenuation is taken from it).
    pub origin: Vec3,
    /// Direction the projector points to (the prim's -Z).
    pub direction: Vec3,
    /// The top of its image (the prim's +Y): it turns with the prim about
    /// `direction`, which stays.
    pub up: Vec3,
    /// Distance from the apex to the face of the prim the light leaves.
    pub near: f32,
    /// Depth of the frustum, from that face to its far plane.
    pub range: f32,
    /// Distance from the light at which the texture starts to blur.
    pub focus: f32,
    pub ambiance: f32,
    /// Texture table slot of the projected texture.
    pub texture: u32,
    /// World to the clip space of the projector's shadow map (depth 0 at
    /// its near plane, 1 at its reach), as LLPipeline::generateSunShadow
    /// draws the shadow of a projector.
    pub shadow_matrix: Mat4,
    /// Radius of the light (m): its shadows soften with the distance from
    /// what casts them, those of its map (softbox_shadow.wgsl) and those of
    /// its traced rays, which go to a disc of this radius (rt_lights.wgsl
    /// `light_size`). 0: a lamp without a size.
    pub light_radius: f32,
}

/// The radius of a light whose size, in metres from edge to edge, is `value`
/// (`AURORA_PROJECTOR_SIZE`): 0.3 to 2 m; 0, no size, for anything that is
/// not a positive number.
fn radius_of_size(value: Option<&str>) -> f32 {
    match value.and_then(|v| v.trim().parse::<f32>().ok()) {
        Some(size) if size.is_finite() && size > 0.0 => size.clamp(0.3, 2.0) * 0.5,
        _ => 0.0,
    }
}

/// The radius every projector is made with, read once: `AURORA_PROJECTOR_SIZE`,
/// to see and measure the softbox's shadows on any projector. A studio softbox
/// then takes its own size (the viewer's snapshot/placed_lights.rs).
fn radius_from_env() -> f32 {
    static RADIUS: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *RADIUS.get_or_init(|| radius_of_size(std::env::var("AURORA_PROJECTOR_SIZE").ok().as_deref()))
}

/// A projector of the frame's light list that casts shadows: Firestorm draws
/// the shadows of two projectors at a time (LLPipeline::mShadowSpotLight).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotShadow {
    /// Index of the projector in `FrameParams::lights`.
    pub light: u32,
    /// 0 to 1: its shadows fade in when the projector takes one of the two
    /// shadow maps, and out when another one takes it.
    pub fade: f32,
}

impl Projector {
    /// The frustum of a prim at `position` turned by `rotation`, of size
    /// `scale`: it leaves the prim's -Z face and reaches `reach` (the
    /// light's radius x 1.5) from the prim. `params`: field of view
    /// (radians, vertical), focus and ambiance (LLLightImageParams).
    pub fn new(position: Vec3, rotation: glam::Quat, scale: Vec3, reach: f32, params: Vec3, texture: u32) -> Projector {
        // a null field of view has no frustum (LL divides by its tangent)
        let fov = params.x.clamp(0.01, 3.1);
        let scale = scale.max(Vec3::splat(1e-3));
        let direction = (rotation * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
        // near plane: the -Z face; the apex is where a frustum of this
        // field of view has the face's height
        let face = position + direction * (scale.z * 0.5);
        let near = (scale.y * 0.5) / (fov * 0.5).tan();
        let origin = face - direction * near;
        let far = (reach + near - scale.z).max(near + 1e-3);
        let light_to_world = Mat4::from_rotation_translation(rotation, origin);
        // glm::perspective(fov, width / height, near, far)
        let f = 1.0 / (fov * 0.5).tan();
        let aspect = scale.x / scale.y;
        let perspective = Mat4::from_cols(
            Vec4::new(f / aspect, 0.0, 0.0, 0.0),
            Vec4::new(0.0, f, 0.0, 0.0),
            Vec4::new(0.0, 0.0, (far + near) / (near - far), -1.0),
            Vec4::new(0.0, 0.0, 2.0 * far * near / (near - far), 0.0),
        );
        // clip space (-1..1) to texture space (0..1)
        let bias = Mat4::from_translation(Vec3::splat(0.5)) * Mat4::from_scale(Vec3::splat(0.5));
        // the shadow map: from just past the face to the light's reach
        let (sn, sf) = (near + 0.01, near + reach.max(0.02));
        let shadow_perspective = Mat4::from_cols(
            Vec4::new(f / aspect, 0.0, 0.0, 0.0),
            Vec4::new(0.0, f, 0.0, 0.0),
            Vec4::new(0.0, 0.0, sf / (sn - sf), -1.0),
            Vec4::new(0.0, 0.0, sn * sf / (sn - sf), 0.0),
        );
        Projector {
            shadow_matrix: shadow_perspective * light_to_world.inverse(),
            matrix: bias * perspective * light_to_world.inverse(),
            origin,
            direction,
            up: (rotation * Vec3::Y).normalize_or(Vec3::Y),
            near,
            range: far - near,
            focus: params.y,
            ambiance: params.z,
            texture,
            light_radius: radius_from_env(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AntiAliasing {
    None,
    Fxaa,
    /// Multisampling with the given sample count (2, 4 or 8).
    Msaa(u32),
    Taa,
    /// SMAA 1x, preset high (Firestorm RenderFSAAType 2).
    Smaa,
    /// AMD FidelityFX Super Resolution 3.1 (fsr.rs) in the place of TAA,
    /// the world drawn at the size of its quality mode.
    Fsr(FsrQuality),
}

/// FSR's quality modes (FfxFsr3UpscalerQualityMode): how much smaller than
/// the display the world is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsrQuality {
    /// At the display size: FSR as an anti-aliasing only.
    NativeAa,
    Quality,
    Balanced,
    Performance,
    UltraPerformance,
}

impl FsrQuality {
    /// The display size over the render size
    /// (ffxFsr3UpscalerGetUpscaleRatioFromQualityMode).
    pub fn ratio(self) -> f32 {
        match self {
            FsrQuality::NativeAa => 1.0,
            FsrQuality::Quality => 1.5,
            FsrQuality::Balanced => 1.7,
            FsrQuality::Performance => 2.0,
            FsrQuality::UltraPerformance => 3.0,
        }
    }
}

/// A photo drawn at its own size (snapshot window): the frame that carries
/// it is drawn offscreen at `width` x `height` instead of the window, with
/// the same passes, then read back (LLViewerWindow::rawSnapshot, without
/// its tiles: one pass while the card holds the size).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotSpec {
    pub width: u32,
    pub height: u32,
    /// The interface drawn over the scene, scaled from the window by
    /// `height / window height` (RenderUIInSnapshot).
    pub interface: bool,
    /// HUD attachments drawn (RenderHUDInSnapshot), laid out for the whole
    /// `photo`.
    pub huds: bool,
    /// The whole photo's size, which a tile's GTAO resolution follows:
    /// tiles of different sizes, at full and half resolution side by
    /// side, would differ along their border.
    pub photo: (u32, u32),
    /// A face of a 360° capture: the capture camera's step
    /// (`CAPTURE_CAMERAS`). The frame is copied into the capture's cube on
    /// the GPU and answers nothing; the main thread does not wait for it, and
    /// the faces share one set of render targets (equirect.rs).
    pub cube: Option<u8>,
    /// The photo this frame is of, which its GPU time comes back with
    /// ([`SnapshotTime`]); 0 where nobody asks.
    pub id: u32,
    /// A preview, drawn again and again and kept by nobody: what the blended
    /// faces' order has no memory for, it is drawn without, as the window is.
    pub preview: bool,
    /// Another frame of the same picture follows ([`PictureSum`]): nothing of
    /// this one is read back, nobody waits for it, and the render targets are
    /// kept for the next one, as between the faces of a 360° capture.
    pub more: bool,
}

/// The GPU time of a photo or capture frame (`RenderStats::gpu_snapshot`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapshotTime {
    /// `SnapshotSpec::id`.
    pub id: u32,
    pub size: (u32, u32),
    pub ms: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tonemapper {
    /// Khronos PBR Neutral (Second Life's tone mapper).
    KhronosNeutral,
    Aces,
}

/// Quality settings applied with `Renderer::apply_settings`.
/// The ambient occlusion method (Preferences › Graphics).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AoMethod {
    /// The Legacy Viewer's screen-space occlusion (ssao.wgsl), its two
    /// levels from `ssao`.
    Legacy,
    /// Ground-truth ambient occlusion (gtao.rs), quality 0 low … 3 ultra.
    Gtao { quality: u8 },
}

/// How finely the G-buffer keeps the normals the reflections read
/// (Preferences › Graphics › Reflections; renderer.rs `gbuf_format`). The
/// Legacy Viewer keeps its deferred normals in 16 bits whatever is drawn
/// (LLPipeline::addDeferredAttachments, indra/newview/pipeline.cpp); Aurora
/// keeps them so where it shows, and lets the user decide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NormalPrecision {
    /// High while the reflections are traced, Standard otherwise: a traced
    /// ray shows the steps of 8 bits as terraces on a smooth face, where
    /// the screen-space reflections' own march hides them (measured: little
    /// to see between the two).
    #[default]
    Auto,
    /// 8 bits per channel.
    Standard,
    /// 16 bits per channel: 4 bytes more per pixel and per sample.
    High,
}

impl NormalPrecision {
    /// Whether the G-buffer keeps 16 bits per channel. `ssr`: the
    /// reflections are on (a G-buffer the rain alone asks for wets the
    /// ground and mirrors nothing: 8 bits); `traced`: they are traced on
    /// this device.
    pub fn high(self, ssr: bool, traced: bool) -> bool {
        ssr && match self {
            NormalPrecision::Auto => traced,
            NormalPrecision::Standard => false,
            NormalPrecision::High => true,
        }
    }
}

/// What is ray-traced (rt_shadows.rs), on a device opened with ray
/// queries ([`RayTracingSupport`]): Preferences › Graphics › Ray tracing,
/// experimental and off by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RayTracing {
    /// The sun's and the moon's shadows of the main view, in the shadow
    /// maps' place (with the sun shadows only). The others trace the scene
    /// it builds: none without it.
    pub shadows: bool,
    /// The local lights' shadows.
    pub lights: bool,
    /// The indirect light, in the screen-space one's place.
    pub indirect: bool,
    /// The reflections, in the screen-space ones' place (with `ssr` only).
    pub reflections: bool,
}

/// What Preferences › Graphics › Ray tracing sets of the traced shadows
/// beside the effects ([`RayTracing`]): nothing a change of it makes anew.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RtTuning {
    /// The sun's shadows' softness: the size of the disc its rays aim at,
    /// 1 the real sun's (half a degree), 0 sharp.
    pub sun_softness: f32,
    /// The lamps' shadows' softness: their size, 1 as rt_lights.wgsl
    /// measures it from the prim (`light_size`), 0 sharp.
    pub lamp_softness: f32,
    /// How many of the frame's first lights (the nearest and brightest,
    /// `LightList`'s order) cast traced shadows; the others light
    /// unshadowed, as the Legacy Viewer's point lights.
    pub lamps: u32,
    /// The lamps' cost against their noise, for the ray tracing quality
    /// (rt_shadows.rs `LampQuality`; the defaults are its High, the
    /// pass as it was before them): the neighbours whose samples a pixel
    /// reuses (rt_lights.wgsl `neighbours`, 0 to 4), and the denoiser's
    /// à-trous passes over their share (1 to 4).
    pub lamp_reuse: u32,
    pub lamp_denoise: u32,
    /// The further rays the traced sun may send a frame at sharp shadows'
    /// edges, for each 1024 pixels of the view (rt_lights.wgsl
    /// `sun_more_count`): what the thin shadows' steadiness may cost,
    /// whatever the view shows. 0 for none; the ray tracing quality sets it
    /// (rt_shadows.rs `LampQuality`).
    pub sun_more: u32,
    /// The projectors cast traced shadows (the Legacy Viewer's "Sun/Moon +
    /// Projectors" shadow detail, Aurora's projector shadows option).
    pub projectors: bool,
    /// The traced indirect light's global illumination probes (gi.rs):
    /// more bounces, and the sky's light kept out of closed rooms as far as
    /// `sky_kept` asks for it. `AURORA_GI=0` leaves them out whatever this
    /// says.
    pub probes: bool,
    /// How much of the sky's ambient the places the probes find closed keep
    /// (gi.rs `ambient_share`), 0 to 1. 1 by default: a place keeps the
    /// ambient it has without ray tracing, as it was built for; at 0 its
    /// lamps, its glow and the light that comes in light it alone. The
    /// probes' alone: the viewer leaves it at 1 without them.
    pub sky_kept: f32,
    /// Where the reflection probes hold the light of a place's lamps and
    /// the traced light bounces it too, a face takes the larger of the two
    /// (common.wgsl `ambient_with_bounce`), not their sum.
    pub larger_bounce: bool,
    // The traced indirect light's cost, set by the ray tracing quality
    // (High is the default, as before the qualities: Medium 3, 1024, 2;
    // Low 4, 512, 1). Each lowers its cost and keeps it on.
    /// The screen pixels a side of a traced pixel of the indirect light
    /// (rt_gi.wgsl `params.grid`): 2, one ray for each 2x2; 3 and 4 trace a
    /// ninth and a sixteenth of the screen's pixels, upsampled through the
    /// depth as at 2. Every pass of it follows (the reuse, the denoiser, the
    /// probes' sight of the sky). Changing it makes its textures anew.
    pub gi_step: u32,
    /// The global illumination probes updated a frame (gi.rs `BUDGET` at
    /// most): fewer, and each follows a change of the light more slowly.
    pub gi_probe_updates: u32,
    /// The neighbours whose picks the indirect light's reuse weighs
    /// (rt_gi.wgsl `NEIGHBOURS`, 1 or 2): one shadow ray each.
    pub gi_neighbours: u32,
}

impl Default for RtTuning {
    fn default() -> Self {
        RtTuning {
            sun_softness: 1.0,
            lamp_softness: 1.0,
            lamps: 64,
            lamp_reuse: 4,
            lamp_denoise: 4,
            sun_more: 64,
            projectors: true,
            probes: true,
            sky_kept: 1.0,
            larger_bounce: true,
            gi_step: 2,
            gi_probe_updates: crate::gi::BUDGET,
            gi_neighbours: 2,
        }
    }
}

/// The traced indirect light's knobs of each ray tracing quality, Low,
/// Medium then High (`RtTuning::gi_step`, `gi_probe_updates`,
/// `gi_neighbours`): High is the image before the qualities. Medium traces
/// 4/9 of its rays and Low a quarter; Low also updates a quarter of the
/// probes a frame and weighs one neighbour's pick.
pub const GI_QUALITIES: [(u32, u32, u32); 3] = [
    (4, crate::gi::BUDGET / 4, 1),
    (3, crate::gi::BUDGET / 2, 2),
    (2, crate::gi::BUDGET, 2),
];

impl RtTuning {
    /// This tuning with the traced indirect light of quality `quality`
    /// (0 Low, 1 Medium, 2 High; past 2, High): [`GI_QUALITIES`].
    pub fn with_gi_quality(self, quality: usize) -> Self {
        let (gi_step, gi_probe_updates, gi_neighbours) = GI_QUALITIES[quality.min(GI_QUALITIES.len() - 1)];
        RtTuning {
            gi_step,
            gi_probe_updates,
            gi_neighbours,
            ..self
        }
    }

    /// `AURORA_RT_GI_QUALITY=low|medium|high` (docs/TESTING.md): the
    /// indirect light's quality for this launch, to measure each.
    pub fn gi_quality_from_env() -> Option<usize> {
        gi_quality_named(std::env::var("AURORA_RT_GI_QUALITY").ok()?.as_str())
    }

    /// `AURORA_RT_SUN_SOFTNESS=<0 to 4>` (docs/TESTING.md): the traced
    /// sun's softness for this launch, in place of Preferences', to see a
    /// tester's setting without writing the shared settings.
    pub fn sun_softness_from_env() -> Option<f32> {
        softness_named(std::env::var("AURORA_RT_SUN_SOFTNESS").ok()?.as_str())
    }

    /// `AURORA_GI=0` (docs/TESTING.md): the launch leaves the probes out
    /// whatever Preferences say.
    pub fn probes_off_from_env() -> bool {
        std::env::var("AURORA_GI").is_ok_and(|v| v.trim() == "0")
    }

    /// `AURORA_RT_SKY_KEPT=<0 to 100>` (docs/TESTING.md): `sky_kept` for
    /// this launch in percent, in place of Preferences'.
    pub fn sky_kept_from_env() -> Option<f32> {
        percent_named(std::env::var("AURORA_RT_SKY_KEPT").ok()?.as_str())
    }

    /// `AURORA_RT_LARGER_BOUNCE=0|1` (docs/TESTING.md): `larger_bounce` for
    /// this launch; `0` compares the rule with the sum it replaced.
    pub fn larger_bounce_from_env() -> Option<bool> {
        switch_named(std::env::var("AURORA_RT_LARGER_BOUNCE").ok()?.as_str())
    }
}

/// `AURORA_PROBE_CLOUD_AMBIENT=0|1` (docs/TESTING.md):
/// [`RenderSettings::probe_cloud_ambient`] for this launch.
pub fn probe_cloud_ambient_from_env() -> Option<bool> {
    switch_named(std::env::var("AURORA_PROBE_CLOUD_AMBIENT").ok()?.as_str())
}

/// The local exposure's settings (local_exposure.rs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalExposureSettings {
    pub on: bool,
    /// 0 to 1: how much of it, and of what it gives the shadows back (0:
    /// the bright parts alone are held back).
    pub strength: f32,
    pub shadows: f32,
}

impl Default for LocalExposureSettings {
    fn default() -> Self {
        LocalExposureSettings {
            on: true,
            strength: 1.0,
            shadows: 1.0,
        }
    }
}

impl LocalExposureSettings {
    /// With `AURORA_LOCAL_EXPOSURE=0|1` and `AURORA_LOCAL_EXPOSURE_STRENGTH`
    /// (0 to 100) in place of Preferences' for this launch, and
    /// `AURORA_LOCAL_EXPOSURE_SHADOWS` (0 to 100), which has no setting
    /// (docs/TESTING.md).
    pub fn for_launch(self) -> Self {
        let read = |name: &str| std::env::var(name).ok();
        let share = |name: &str, or: f32| read(name).and_then(|v| percent_named(&v)).unwrap_or(or);
        LocalExposureSettings {
            on: read("AURORA_LOCAL_EXPOSURE").and_then(|v| switch_named(&v)).unwrap_or(self.on),
            strength: share("AURORA_LOCAL_EXPOSURE_STRENGTH", self.strength),
            shadows: share("AURORA_LOCAL_EXPOSURE_SHADOWS", self.shadows),
        }
    }
}

/// A percentage, 0 to 100, as a share of 1.
fn percent_named(value: &str) -> Option<f32> {
    let percent: f32 = value.trim().parse().ok()?;
    (0.0..=100.0).contains(&percent).then_some(percent / 100.0)
}

fn switch_named(value: &str) -> Option<bool> {
    match value.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

fn softness_named(value: &str) -> Option<f32> {
    value.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

fn gi_quality_named(name: &str) -> Option<usize> {
    match name.trim().to_ascii_lowercase().as_str() {
        "low" => Some(0),
        "medium" => Some(1),
        "high" => Some(2),
        _ => None,
    }
}

/// Whether the device can ray-trace: what Preferences › Graphics › Ray
/// tracing shows of the graphics card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RayTracingSupport {
    /// The device was opened with ray queries: the options apply at once.
    Ready,
    /// The graphics card has ray queries and the device was opened without
    /// them, for a launch that never traces (`AURORA_RT_SHADOWS=0`).
    NotOpened,
    /// The device is the VR runtime's: no ray tracing in a run set up for
    /// VR.
    Vr,
    /// The graphics card or its driver has no ray queries.
    #[default]
    Unsupported,
}

/// The model DLSS draws with (NVIDIA's render presets, Streamline's
/// `sl::DLSSPreset`): NVIDIA's own choice per mode by
/// default (K for DLAA, Quality and Balanced, M for Performance, L for
/// Ultra Performance in SDK 310.6), which a driver update may change; a
/// named one is pinned in every mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DlssModel {
    #[default]
    Default,
    /// Preset K: the best image of the lighter models.
    K,
    /// Preset L: sharper and steadier, at a higher cost (RTX 40 and later).
    L,
    /// Preset M: close to L's image at nearer K's cost (RTX 40 and later).
    M,
}

impl DlssModel {
    /// Its `sl::DLSSPreset` value.
    pub fn preset(self) -> u32 {
        match self {
            DlssModel::Default => 0,
            DlssModel::K => 11,
            DlssModel::L => 12,
            DlssModel::M => 13,
        }
    }
}

/// The model DLSS Ray Reconstruction draws with (`RenderSettings::dlss_rr`;
/// NVIDIA's `NVSDK_NGX_RayReconstruction_Hint_Render_Preset`
/// in `nvsdk_ngx_defs_dlssd.h`): NVIDIA's own choice by default, F (RR 2)
/// with driver 310.9.0 (DLSS's on-screen indicator); D
/// and E are the first transformer models, E the one for a depth-of-field
/// guide, which Aurora does not give it (its depth of field comes after the
/// upscale). A, B and C were removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DlssRrModel {
    #[default]
    Default,
    D,
    E,
    F,
}

impl DlssRrModel {
    /// Its `NVSDK_NGX_RayReconstruction_Hint_Render_Preset` value.
    pub fn preset(self) -> u32 {
        match self {
            DlssRrModel::Default => 0,
            DlssRrModel::D => 4,
            DlssRrModel::E => 5,
            DlssRrModel::F => 6,
        }
    }
}

/// NVIDIA Reflex with DLSS (`RenderSettings::dlss_reflex`; `sl::ReflexMode`
/// in sl_reflex.h): the renderer waits before it reads the input so that
/// the GPU's queue stays short, Boost also keeps the GPU's clocks up. Frame
/// generation needs at least On, which it runs whatever this says
/// ([`DlssReflex::with_fg`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum DlssReflex {
    #[default]
    Off,
    On,
    Boost,
}

impl DlssReflex {
    /// What runs: frame generation running raises Off to On (NVIDIA's
    /// DLSS-G guide: Reflex in low-latency mode whenever frame generation
    /// is on); On and Boost stay as chosen.
    pub fn with_fg(self, fg: bool) -> Self {
        if fg { self.max(DlssReflex::On) } else { self }
    }

    /// Its `sl::ReflexMode` value: eOff, eLowLatency, eLowLatencyWithBoost.
    pub fn sl_mode(self) -> u32 {
        match self {
            DlssReflex::Off => 0,
            DlssReflex::On => 1,
            DlssReflex::Boost => 2,
        }
    }

    /// The viewer's setting for the mode ([`DlssReflex::from_index`]'s).
    pub fn index(self) -> u8 {
        self as u8
    }

    /// The viewer's setting (0 Off, 1 On, 2 On + Boost); anything else Off.
    pub fn from_index(i: u8) -> Self {
        match i {
            1 => DlssReflex::On,
            2 => DlssReflex::Boost,
            _ => DlssReflex::Off,
        }
    }

    /// `AURORA_DLSS_REFLEX`'s value: `0`/`off`, `1`/`on`, `2`/`boost`
    /// (any case); None for anything else, empty included.
    pub fn parse(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "0" | "off" => Some(DlssReflex::Off),
            "1" | "on" => Some(DlssReflex::On),
            "2" | "boost" => Some(DlssReflex::Boost),
            _ => None,
        }
    }
}

/// Whether Apple MetalFX can draw (metalfx.rs): what Preferences › Graphics ›
/// Anti-aliasing shows of it. Its frame interpolation answers with the same
/// (metalfx_fg.rs, macOS 26 and later), for the generated frames.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MetalFxSupport {
    /// The device has MetalFX's temporal upscaler: the setting applies at once.
    Ready,
    /// This Mac's GPU or macOS version has no MetalFX temporal upscaler.
    NoDevice,
    /// MetalFX would not make a scaler for the window's size, or the video
    /// memory refused its textures: FSR draws, and the log says why. Ready
    /// again once a scaler is made (a new size, a new quality mode). The
    /// frame interpolation: no frame is generated.
    Failed,
    /// Not macOS: MetalFX is Apple's.
    #[default]
    NotMacOs,
}

/// Whether DLSS can draw: what Preferences › Graphics › FSR shows of it.
/// DLSS is in builds with the `dlss` feature only, from files the user
/// adds (`dlss.rs`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DlssSupport {
    /// The device was opened with the DLSS extensions: the setting applies at
    /// once.
    Ready,
    /// `AURORA_DLSS=0` kept Streamline out for this run.
    Off,
    /// The user's files are there and the device was opened without Streamline
    /// (not an NVIDIA card, or the driver refused it): the log says why.
    NoDevice,
    /// The user's files are not in the folder (`GpuInfo::dlss_folder`).
    NoFiles,
    /// The device was opened for DLSS, but Streamline would not start, make DLSS
    /// or evaluate it: FSR draws, and the log says why. Changes while the
    /// viewer runs ([`crate::dlss_support`]); Preferences' button tries
    /// again ([`crate::dlss_retry`]).
    Failed,
    /// The user's files are there, but the VR headset's device was opened
    /// without the DLSS extensions (Streamline's query failed for it): FSR draws
    /// while the headset owns the device, and the log says why.
    Vr,
    /// The user's files are there, but the device was opened after a
    /// device loss without Streamline: Streamline was still busy on the lost device, in
    /// a call that had not returned, and is not called beside it; or a
    /// render thread was left behind in a GPU call, its DLSS kept (for the
    /// rest of the run). FSR draws until the viewer restarts (or, after a
    /// loss, another device opens). On Windows also after a loss that left
    /// Streamline started on the lost device: the next device opens with the
    /// extensions, but DLSS stays off until the viewer restarts.
    Busy,
    /// A build without the `dlss` feature.
    #[default]
    NotBuilt,
}

/// Why Streamline said DLSS frame generation cannot run on this device
/// (`slIsFeatureSupported`, and on Windows Reflex): what Preferences says
/// under the setting in place of a reason it cannot know
/// ([`crate::dlss_fg_unavailable`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DlssFgUnavailable {
    /// Windows' hardware-accelerated GPU scheduling is off
    /// (`eErrorOSDisabledHWS`).
    GpuSchedulingOff,
    /// Windows is older than 10 20H1 (`eErrorOSOutOfDate`).
    WindowsOutOfDate,
    /// The NVIDIA driver is too old for it (`eErrorDriverOutOfDate`).
    DriverOutOfDate,
    /// The DLSS folder has no frame generation library, or it would not
    /// load (`eErrorFeatureMissing`, `eErrorFeatureFailedToLoad`).
    FilesMissing,
    /// The graphics card has no frame generation
    /// (`eErrorAdapterNotSupported`, `eErrorFeatureNotSupported`).
    Card,
    /// Any other answer: its `sl::Result` name, for the user to pass on.
    Other(&'static str),
}

/// What drew a frame in FSR's place ([`RenderStats::dlss_drawing`]): the
/// setting still says FSR 3.1 (DLSS is a choice inside it, and FSR draws
/// whenever DLSS cannot), so the reports name what drew instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DlssDrawing {
    /// DLSS super resolution, from a smaller render size.
    Dlss,
    /// DLAA: DLSS at the display size (render scale 100 %).
    Dlaa,
    /// DLSS Ray Reconstruction, at any render size: it also denoises the
    /// traced lighting.
    Rr,
    /// Apple MetalFX's temporal upscaler, on macOS (metalfx.rs).
    MetalFx,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderSettings {
    /// Requested per-eye XR size, bounded by runtime limits.
    pub vr_resolution: Option<[u32; 2]>,
    pub vr_gamma: f32,
    pub vr_vibrancy: f32,
    /// Percentage of the window resolution used by the world; UI stays native.
    pub render_scale_percent: u32,
    pub water_effects: crate::WaterEffects,
    pub aa: AntiAliasing,
    /// With FSR: RCAS's strength (0..1), none without RCAS.
    pub fsr_sharpness: Option<f32>,
    /// With FSR: NVIDIA DLSS draws the upscaled frame in FSR's place, when
    /// the device was opened for it (`DlssSupport::Ready`).
    pub dlss: bool,
    /// With FSR, on macOS: Apple MetalFX's temporal upscaler draws the
    /// upscaled frame in FSR's place, where the device has it
    /// (`MetalFxSupport::Ready`).
    pub metalfx: bool,
    /// With MetalFX: it reads FSR's generated reactive mask, so the blended
    /// faces, the particles and the water leave no trail (experimental, off
    /// by default; macOS 14.4 and later, metalfx.rs).
    pub metalfx_reactive: bool,
    /// With DLSS: its Ray Reconstruction denoises the ray-traced light in
    /// the renderer's place, from guides the scene pass draws
    /// ([`Self::rr_guides`]).
    pub dlss_rr: bool,
    /// With DLSS: its frame generation shows frames made between each two
    /// drawn, paced by the screen ([`Self::frame_generation`]).
    pub dlss_fg: bool,
    /// How many: 1 to 5 for each one drawn (2x to 6x), fewer where they
    /// cannot be had (fg_count.rs).
    pub dlss_fg_frames: u32,
    /// With DLSS: NVIDIA Reflex, at least On while frame generation runs
    /// ([`DlssReflex::with_fg`]).
    pub dlss_reflex: DlssReflex,
    /// The model DLSS draws with.
    pub dlss_model: DlssModel,
    /// The model Ray Reconstruction draws with, when it draws.
    pub dlss_rr_model: DlssRrModel,
    /// Frame generation (frame_gen.rs): with TAA or FSR, on Vulkan.
    pub fsr_fg: bool,
    /// Frame generation by Apple MetalFX's frame interpolator
    /// (metalfx_fg.rs): with any anti-aliasing, on macOS 26 and later.
    pub metalfx_fg: bool,
    pub tonemapper: Tonemapper,
    /// "HDR and Emissive" (RenderDisableVintageMode, which drives
    /// RenderHDREnabled and RenderEnableEmissiveBuffer). Off, the Legacy
    /// Viewer's "vintage" image: no exposure, tone mapping nor sharpening
    /// (LLPipeline::gammaCorrect), no emissive on the PBR faces drawn into
    /// its G-buffer (HAS_EMISSIVE) and reflection probes in 8 bits.
    pub hdr: bool,
    /// Shadow map resolution per cascade (0 = shadows off).
    pub shadow_resolution: u32,
    /// With the shadows off, the resolution the weather's shelter map is
    /// made for (twice its side; 0: the smallest): deep snow is shaped by it.
    pub shelter_resolution: u32,
    /// Maximum simultaneous projector shadow maps (0 disables them).
    pub projector_shadow_limit: u8,
    /// Screen-space ambient occlusion: 0 off, 1 low, 2 high.
    pub ssao: u8,
    /// How the occlusion `ssao` turns on is computed.
    pub ao_method: AoMethod,
    /// With GTAO: its occlusion as a visibility bitmask and one bounce of
    /// light from the surfaces around (gtao.rs, `main_bitmask`).
    pub screen_indirect: bool,
    /// Its strength (1 = one physical bounce of a Lambert surface).
    pub screen_indirect_intensity: f32,
    /// Screen-space contact shadows of the sun or the moon (contact_shadows.rs),
    /// with the sun shadows only.
    pub contact_shadows: bool,
    /// Soft sun shadows (soft_shadows.rs, experimental): the penumbra of the
    /// sun's shadows widens with the distance of the caster, from a
    /// screen-space mask drawn once per frame. Off: the shadows are exactly
    /// the ones of before (nothing is created or drawn).
    pub soft_shadows: bool,
    /// Geometric specular anti-aliasing of the objects' highlights
    /// (common.wgsl `specular_aa_roughness`, AURORA_SPECULAR_AA).
    pub specular_aa: bool,
    /// Planar water reflections: fraction of the screen resolution (0 = off).
    pub water_reflection_scale: f32,
    /// Mirrors (reflection probes flagged as mirror): fraction of the screen
    /// resolution (0 = off).
    pub mirror_scale: f32,
    /// Screen-space reflections on glossy surfaces.
    pub ssr: bool,
    /// The precision of the normals they read.
    pub normal_precision: NormalPrecision,
    pub ray_tracing: RayTracing,
    /// Set by the renderer alone (rt_aside.rs): `ray_tracing` is what the user
    /// asks, and nothing is traced while the video memory has no room for it.
    pub ray_tracing_aside: bool,
    /// The traced shadows' softness and lamps.
    pub rt_tuning: RtTuning,
    /// The reflection probes' irradiance captures keep the cloud cover's
    /// share of the sky's ambient (probes.rs `cloud_ambient`), as the Second
    /// Life viewer's do: always, but for `AURORA_PROBE_CLOUD_AMBIENT=0`.
    pub probe_cloud_ambient: bool,
    /// Whether a scene is dark, for the automatic exposure, is told by its
    /// log-average luminance, which stays put as lamps enter and leave the
    /// view (exposure.wgsl `dark_factor`), not by its average.
    pub exposure_steady_dark: bool,
    /// The local exposure (local_exposure.rs).
    pub local_exposure: LocalExposureSettings,
    /// Rain prototype: the G-buffer of the screen-space reflections is drawn
    /// while it rains, even with them off, for the wet surfaces' smooth
    /// facings and materials (the reflections themselves only with `ssr`).
    pub rain_surfaces: bool,
    /// Anisotropic texture filtering (1 = off, 2, 4, 8, 16).
    pub anisotropy: u16,
    /// Reflection probe cube slots, the default probe included
    /// (RenderReflectionProbeCount; 1..=probes::MAX_PROBES).
    pub probe_slots: u32,
    /// GPU occlusion culling (UseOcclusion).
    pub occlusion: bool,
    /// The stochastic transparency (oit_stochastic.rs), the "Stochastic"
    /// choice of the order of transparent surfaces: the blended faces drawn
    /// with depth-based stochastic transparency rather than in the per-face
    /// sorted order (`scene/blend_order.rs`, #3060) or the exact one
    /// (blend_exact.rs), in every anti-aliasing mode. Off (the default),
    /// nothing of the method is made, or kept.
    pub oit: bool,
    /// The photo window is open: the shader paths its photo quality turns on
    /// stay compiled whether or not a frame uses them
    /// (`ShaderPaths::kept_for_photo`), in the window's own renderer (not the
    /// second camera's nor the VR eyes'). It changes nothing drawn.
    pub photo_paths: bool,
}

impl RenderSettings {
    /// `other` asks for the same shadow atlas (`Backend::make_shadows`).
    pub(crate) fn asks_same_atlas(&self, other: &RenderSettings) -> bool {
        (self.shadow_resolution, self.shelter_resolution, self.projector_shadow_limit)
            == (other.shadow_resolution, other.shelter_resolution, other.projector_shadow_limit)
    }

    /// The frame draws the G-buffer (normal, roughness, metallic) for SSR
    /// or the rain; the renderer draws it for Ray Reconstruction's guides
    /// too (renderer.rs, `rr_wanted`).
    pub fn gbuffer(&self) -> bool {
        self.ssr || self.rain_surfaces
    }

    /// DLSS Ray Reconstruction is asked for (`dlss_rr`, unless
    /// `AURORA_DLSS_RR` says otherwise): DLSS draws the FSR frames on a
    /// device opened with Ray Reconstruction's extensions. The renderer
    /// draws its guides, the G-buffer with a base colour beside it, when Streamline
    /// has not refused it and something is traced (renderer.rs,
    /// `rr_wanted`); super resolution draws otherwise.
    pub fn rr_guides(&self) -> bool {
        matches!(self.aa, AntiAliasing::Fsr(_))
            && crate::dlss::wanted(self.dlss)
            && crate::dlss::rr_wanted(self.dlss_rr)
            && crate::dlss::rr_device()
    }

    /// DLSS frame generation runs (`dlss_fg`, unless `AURORA_DLSS_FG` says
    /// otherwise): DLSS draws the FSR frames and Streamline, started on the
    /// device, supports it. On Linux (sl-ngx, a prototype) the renderer
    /// draws the frame aside and presents it after the generated ones, under
    /// Fifo (dlss_fg.rs); on
    /// Windows Streamline, which loaded it at its start, makes the frames
    /// at the present (dlss.rs, `Dlss::fg_present`).
    pub fn frame_generation(&self) -> bool {
        matches!(self.aa, AntiAliasing::Fsr(_))
            && crate::dlss::wanted(self.dlss)
            && crate::dlss::fg_wanted(self.dlss_fg)
            && crate::dlss::fg_ready()
    }
}

impl Default for RenderSettings {
    fn default() -> Self {
        RenderSettings {
            vr_resolution: None,
            vr_gamma: 1.0,
            vr_vibrancy: 1.0,
            render_scale_percent: 100,
            water_effects: crate::WaterEffects::default(),
            // the state `Renderer::new` makes its targets for (its
            // pipelines are the first settings'), not the viewer's default (SMAA, in its own settings)
            aa: AntiAliasing::Msaa(4),
            fsr_sharpness: Some(0.8),
            dlss: false,
            metalfx: false,
            metalfx_reactive: false,
            dlss_rr: false,
            dlss_fg: false,
            dlss_fg_frames: 1,
            dlss_reflex: DlssReflex::Off,
            dlss_model: DlssModel::Default,
            dlss_rr_model: DlssRrModel::Default,
            fsr_fg: false,
            metalfx_fg: false,
            tonemapper: Tonemapper::KhronosNeutral,
            hdr: true,
            shadow_resolution: 2048,
            shelter_resolution: 0,
            projector_shadow_limit: 2,
            ssao: 1,
            ao_method: AoMethod::Legacy,
            screen_indirect: false,
            screen_indirect_intensity: 1.0,
            contact_shadows: false,
            soft_shadows: false,
            specular_aa: true,
            water_reflection_scale: 0.25,
            mirror_scale: 0.25,
            ssr: false,
            normal_precision: NormalPrecision::default(),
            ray_tracing: RayTracing::default(),
            ray_tracing_aside: false,
            rt_tuning: RtTuning::default(),
            probe_cloud_ambient: true,
            exposure_steady_dark: true,
            local_exposure: LocalExposureSettings::default(),
            rain_surfaces: false,
            anisotropy: 8,
            probe_slots: 32,
            occlusion: true,
            oit: false,
            photo_paths: false,
        }
    }
}

/// Atmospheric sky parameters (EEP "legacy haze" model, the one Second
/// Life's sky shaders use). Colors are in the shaders' sRGB-like space.
#[derive(Debug, Clone, Copy)]
pub struct SkyParams {
    /// Direction towards the dominant light (sun, or moon at night), z-up,
    /// with z clamped to >= -0.1.
    pub light_norm: Vec3,
    /// Light color of the sky dome and clouds (sunlight, or moonlight * 0.7
    /// in skyV.glsl).
    pub sunlight: Vec3,
    /// Light color of objects, terrain and water (LLPipeline mSunDiffuse /
    /// mMoonDiffuse: the sky's sunlight scaled so its largest component is
    /// at most 1, then clamped; black when neither sun nor moon is up).
    pub object_sunlight: Vec3,
    /// Sky gamma: Firestorm's legacyGamma on skies without reflection probe
    /// ambiance (post process, 1 = no change).
    pub gamma: f32,
    pub ambient: Vec3,
    pub blue_horizon: Vec3,
    pub blue_density: Vec3,
    pub haze_horizon: f32,
    pub haze_density: f32,
    pub density_multiplier: f32,
    pub distance_multiplier: f32,
    pub max_y: f32,
    pub glow: Vec3,
    pub sun_moon_glow_factor: f32,
    pub cloud_shadow: f32,
    pub cloud_color: Vec3,
    pub cloud_scale: f32,
    pub cloud_variance: f32,
    /// xy: scrolled position, z: density.
    pub cloud_pos_density1: Vec3,
    pub cloud_pos_density2: Vec3,
    pub dome_offset: f32,
    pub dome_radius: f32,
    /// Sky brightness scale (`sky_hdr_scale`).
    pub hdr_scale: f32,
    /// Classic sky (no reflection probe ambiance): SL lights objects with
    /// its legacy model and does not tone map.
    pub classic: bool,
    /// Reflection probe ambiance is 0: no tone mapping (Firestorm no_post).
    pub no_post: bool,
    /// The sky's reflection probe ambiance, the least every probe has: how
    /// much of a face's ambient the Second Life viewer takes from the probes
    /// around it, the rest staying the sky's own (gi.rs `ambient_share`).
    pub probe_ambiance: f32,
    /// The sky ambient keeps its colour at full strength, as the first PBR
    /// release lit it (an experimental setting): the classic and linear
    /// shading paths read it (common.wgsl
    /// `colored_sky_ambient`), the HDR one gets it in the hemisphere colours.
    pub colored_ambient: bool,
    /// True sun / moon directions (for their discs).
    pub sun_dir: Vec3,
    pub moon_dir: Vec3,
    pub sun_scale: f32,
    pub moon_scale: f32,
    pub moon_brightness: f32,
    pub star_brightness: f32,
    /// Bindless slots (0 = none): cloud noise, sun, moon.
    pub cloud_texture: u32,
    pub sun_texture: u32,
    pub moon_texture: u32,
    /// Rainbow strength (moisture level, 0 with neither sun nor moon up),
    /// droplet radius and 22° halo strength (ice level), as skyF.glsl.
    pub moisture_level: f32,
    pub droplet_radius: f32,
    pub ice_level: f32,
    /// Bindless slots (0 = none) of the rainbow and halo textures.
    pub rainbow_texture: u32,
    pub halo_texture: u32,
    /// Night sky: which stars and how they are turned (stars.rs).
    pub stars: crate::stars::StarFrame,
    /// Session-local studio sky, zero outside Avatar Studio. sRGB navy /
    /// teal / violet / indigo; w values: enabled / yaw / time / white reveal.
    pub studio_aurora: [[f32; 4]; 4],
}

impl Default for SkyParams {
    /// Second Life's default midday sky.
    fn default() -> Self {
        let sun = Vec3::new(0.0, 0.7, 0.7).normalize();
        SkyParams {
            light_norm: sun,
            sunlight: Vec3::new(0.7342, 0.7815, 0.8999),
            object_sunlight: Vec3::new(0.7342, 0.7815, 0.8999),
            gamma: 1.0,
            ambient: Vec3::new(0.25, 0.25, 0.25),
            blue_horizon: Vec3::new(0.4954, 0.4954, 0.6399),
            blue_density: Vec3::new(0.2447, 0.4487, 0.7599),
            haze_horizon: 0.1899,
            haze_density: 0.6999,
            density_multiplier: 0.0001799,
            distance_multiplier: 0.8,
            max_y: 1605.0,
            glow: Vec3::new(5.0, 0.001, -0.4799),
            sun_moon_glow_factor: 1.0,
            cloud_shadow: 0.2699,
            cloud_color: Vec3::splat(0.4099),
            cloud_scale: 0.4199,
            cloud_variance: 0.0,
            cloud_pos_density1: Vec3::new(1.0, 0.526, 1.0),
            cloud_pos_density2: Vec3::new(1.0, 0.526, 1.0),
            dome_offset: 0.96,
            dome_radius: 15000.0,
            hdr_scale: 1.0,
            classic: true,
            no_post: true,
            probe_ambiance: 0.0,
            colored_ambient: false,
            sun_dir: sun,
            moon_dir: -sun,
            sun_scale: 1.0,
            moon_scale: 1.0,
            moon_brightness: 0.5,
            star_brightness: 250.0,
            cloud_texture: 0,
            sun_texture: 0,
            moon_texture: 0,
            moisture_level: 0.0,
            droplet_radius: 800.0,
            ice_level: 0.0,
            rainbow_texture: 0,
            halo_texture: 0,
            stars: crate::stars::StarFrame::default(),
            studio_aurora: [[0.0; 4]; 4],
        }
    }
}

/// Water appearance (EEP water track).
#[derive(Debug, Clone, Copy)]
pub struct WaterParams {
    /// Fog color (sRGB) and density (`water_fog_density`).
    pub fog_color: Vec3,
    pub fog_density: f32,
    pub underwater_fog_mod: f32,
    pub fresnel_scale: f32,
    pub fresnel_offset: f32,
    pub blur_multiplier: f32,
    pub normal_scale: Vec3,
    pub wave1: glam::Vec2,
    pub wave2: glam::Vec2,
    /// Bindless slot of the wave normal map (0 = analytic waves).
    pub normal_texture: u32,
}

impl Default for WaterParams {
    fn default() -> Self {
        WaterParams {
            fog_color: Vec3::new(0.0156, 0.149, 0.2509),
            fog_density: 2.0,
            underwater_fog_mod: 0.25,
            fresnel_scale: 0.3999,
            fresnel_offset: 0.5,
            blur_multiplier: 0.04,
            normal_scale: Vec3::splat(2.0),
            wave1: glam::Vec2::new(1.05, -0.42),
            wave2: glam::Vec2::new(1.11, -1.16),
            normal_texture: 0,
        }
    }
}

/// A planar mirror (reflection probe flagged as mirror, SL "hero probe").
#[derive(Debug, Clone, Copy)]
pub struct MirrorParams {
    pub point: Vec3,
    /// Plane normal (the probe's local +Z), facing the camera.
    pub normal: Vec3,
    /// World -> probe box local space ([-0.5, 0.5]^3 inside).
    pub world_to_box: Mat4,
}

/// Camera and environment for one frame.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct OverlayEffect {
    pub color: [f32; 4],
    pub texture: [u32; 4],
}

/// Rain prototype: the weather settings the wet ground follows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RainLook {
    /// Puddles gather on level ground; in snow, the snow settles.
    pub puddles: bool,
    /// How far the wet ground and its puddles are drawn (m); in snow, the
    /// snow lying.
    pub distance: f32,
    /// The wind now (m/s): the drops' slant.
    pub wind: [f32; 2],
    /// How far the wind has carried the drops so far (m).
    pub drift: [f32; 2],
    /// How far the wind has blown along its own way so far (m: its speed
    /// summed over time; the sand snakes drift by it).
    pub run: f32,
    /// The way the wind blows, steady (unit; zero: `wind`'s): without the
    /// swing of its gusts, which turned the sand snakes about the region's
    /// corner and swept them from side to side.
    pub heading: [f32; 2],
    /// The sand snakes' wind frame's offset (m, `WindFrame::step` along
    /// `heading_angle`): one for every view (the VR eyes, a second window),
    /// turned about the one camera, so that they all draw the same sand.
    pub wind_frame: [f32; 2],
    /// How much of the weather is drawn: 0 low, 1 medium, 2 high (the
    /// drops and splashes, the distant rain's layers, the puddles' ring
    /// layers and their reflections).
    pub quality: u32,
    /// What falls is snow, with the flakes' size scale (0.5 to 2; 0: rain):
    /// flakes instead of drops, nothing wets.
    pub snow: f32,
    /// The lying snow's detail texture (normal and height): its bindless
    /// slot, 0 for none.
    pub snow_detail: u32,
    /// Enhanced water's foam texture (a lace and its thickness): its
    /// bindless slot, 0 for none (the foam is then the procedural pattern).
    pub water_foam: u32,
    /// The broken snow round footprints (normal and height): its bindless
    /// slot, 0 for none.
    pub snow_rough: u32,
    /// How far the weather lying on the ground is drawn at most (m): the
    /// farther of the puddles' and the snow's distances. The wetness
    /// memory's square covers it (128, 256 or 512 m).
    pub memory_reach: f32,
    /// How far the snow lying on the ground is drawn (m), whatever falls
    /// now: while it snows and while it melts after (it was twice the
    /// puddles' distance then, past what the memory covers: the snow
    /// stopped in a line). `memory_reach` covers it while it settles.
    pub snow_distance: f32,
    /// Deep snow's reach around my avatar at High weather quality (m, 10 to
    /// 40); Low and Medium keep their share of it (two thirds, 13/15).
    pub deep_reach: f32,
    /// How deep snow lies in the open at least (0..1): `AURORA_SNOW_LYING`'s
    /// floor for demo captures, else 0.
    pub snow_lying: f32,
    /// Snow lying on the ground is drawn ("Snow settles"), whatever falls
    /// now: off, none at once, nor while what lay melts after the weather
    /// turned to rain or cleared (the memory keeps it, unseen).
    pub snow_settles: bool,
    /// Footprints are kept in the lying snow.
    pub footprints: bool,
    /// Their map: how wide (m, 32 to 64: the wider, the coarser) and where
    /// its centre is (my avatar: a camera zoomed out keeps them).
    pub trail_extent: f32,
    pub trail_centre: [f32; 2],
    /// Puddles freeze while it snows or snow lies (they neither drain nor
    /// dry while frozen).
    pub ice: bool,
    /// Deep snow (experimental): the lying snow's surface traced with
    /// parallax, its lumps and footprints standing up from what it lies on.
    pub deep_snow: bool,
    /// The lightning lighting the sky from where it struck: x, y the way to
    /// it (unit), z the sine of the glow's height in the sky, w how bright
    /// (0: none).
    pub lightning: [f32; 4],
    /// The aurora in the night sky (aurora_map.rs, env.wgsl `aurora_sky`): x
    /// how bright (0: none, 1 a strong display), y the way it stands (rad,
    /// clockwise from north), z the height of its foot (0 on the horizon, 1
    /// overhead), w its colours (0 green, 1 green under violet, 2 green under
    /// red, 3 the brand's teal under violet).
    pub aurora: [f32; 4],
    /// Feet set down this frame: x, y (m), the foot's heading (rad), its half
    /// length (m); the first `snow_stamp_count`.
    pub snow_stamps: [[f32; 4]; SNOW_STAMPS],
    pub snow_stamp_count: u32,
    /// The soles' heights (m), the stamps' order: a foot presses only
    /// where it stands on the snow (a flying avatar's feet press nothing).
    pub snow_stamp_z: [f32; SNOW_STAMPS],
    /// This frame starts the weather's memory again: no snow lying, the
    /// ground dry, no puddles (the Weather window's clean-up button).
    pub clean: bool,
    /// This frame starts it again full of snow: lying everywhere as deep as
    /// a long snowfall leaves it (the snow-fill button).
    pub fill: bool,
    /// The colour of what falls, and of what it leaves (Aurora Weather's
    /// tint): white and opaque draw what was drawn before it.
    pub tint: WeatherTint,
    /// Where the wind stands between its lulls (0) and its gusts (1): the
    /// one gust curve the drops, the fog and the debris share.
    pub gust: f32,
    /// How fast what falls falls (1 as before; ash 0.6).
    pub fall_speed: f32,
    /// How far flakes swing as they fall (1 as before; ash 1.8).
    pub flutter: f32,
    /// The snow lying melts once the fall stops (off for ash).
    pub fall_melts: bool,
    /// Sand blowing (the debris' sand, 0..1): it gathers in drifts as snow
    /// does (sand-coloured, the snow's tint), and snakes along the ground.
    pub sand: f32,
    /// How much of what falls the camera sees (0..1): 1 near my avatar,
    /// fading to 0 as the camera goes far above it or far away (the
    /// viewer's `weather::fall_seen`). The drops, the flakes and the
    /// distant rain fade with it and are not drawn at 0; what lies on the
    /// ground and the wetness memory go on as they were.
    pub fall_seen: f32,
}

/// The colour and opacity of the rain and the snow (Aurora Weather's tint),
/// linear RGB: the drops, the puddles and the wet ground they fill, the
/// flakes, the lying snow and the snow on avatars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeatherTint {
    /// The rain's colour (linear) and opacity (0..2; 1 as before).
    pub rain: [f32; 4],
    /// How thick the rain's liquid is (0..1; 0 the clear water of before,
    /// 1 as thick as paint: drops not seen through, puddles of its own
    /// colour, hardly a mirror).
    pub thickness: f32,
    /// The snow's colour (linear) and opacity (0..2; 1 as before).
    pub snow: [f32; 4],
}

impl WeatherTint {
    /// Clear rain and white snow: what was drawn before the tint.
    pub const NONE: WeatherTint = WeatherTint {
        rain: [1.0; 4],
        thickness: 0.0,
        snow: [1.0; 4],
    };

    /// The frame uniform's `weather_tint` (common.wgsl): [0] the rain,
    /// [1] the snow, [2] x the liquid's thickness, y the gust, z 1 (set: a
    /// frame left zeroed, a preview's, takes no tint), w the sand blowing;
    /// [3] x the fall's speed, y the flakes' flutter (scales, 1 as before).
    pub fn uniform(&self, gust: f32, fall_speed: f32, flutter: f32, sand: f32) -> [[f32; 4]; 4] {
        let clamp = |c: [f32; 4]| [c[0].max(0.0), c[1].max(0.0), c[2].max(0.0), c[3].clamp(0.0, 2.0)];
        [
            clamp(self.rain),
            clamp(self.snow),
            [self.thickness.clamp(0.0, 1.0), gust.clamp(0.0, 1.0), 1.0, sand.clamp(0.0, 1.0)],
            [fall_speed.clamp(0.1, 3.0), flutter.clamp(0.0, 4.0), 0.0, 0.0],
        ]
    }
}

impl Default for WeatherTint {
    fn default() -> Self {
        WeatherTint::NONE
    }
}

/// The most feet set down in the snow in one frame.
pub const SNOW_STAMPS: usize = 16;

/// A pattern drawn in the wind's own frame (stretched along it: the sand
/// snakes, the sea's whitecap patches and foam streaks) lies at `R·p + c`,
/// `R` turning a place `p` (m) into the wind's frame (along it, across it:
/// `dir`, then `dir.perp()`). A turn of the wind turns it about the camera,
/// where it is seen, not about the region's corner, where a wind that kept
/// turning swept it sideways by metres a second; the camera moving leaves it
/// where it lies.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WindFrame {
    /// The camera it last turned about (m) and the frame's coordinates
    /// there; none before the first step.
    pivot: Option<(glam::DVec2, glam::DVec2)>,
}

impl WindFrame {
    /// Moved on to the camera at `camera` (m) under a wind blowing toward
    /// `dir`: the offset `c` (m) of `R·p + c`.
    pub fn step(&mut self, camera: glam::Vec2, dir: glam::Vec2) -> [f32; 2] {
        let dir = dir.try_normalize().unwrap_or(glam::Vec2::X).as_dvec2();
        let to = |v: glam::DVec2| glam::DVec2::new(v.dot(dir), v.dot(dir.perp()));
        let camera = if camera.is_finite() {
            camera.as_dvec2()
        } else {
            self.pivot.map_or(glam::DVec2::ZERO, |p| p.0)
        };
        // the frame's coordinates at the camera: turned about the camera
        // before (they stay), then carried with its step
        let at = match self.pivot {
            Some((was, at)) => at + to(camera - was),
            None => to(camera),
        };
        self.pivot = Some((camera, at));
        (at - to(camera)).as_vec2().to_array()
    }
}

impl RainLook {
    /// The angle of the wind's steady way (rad, from +x; `heading`, else
    /// `wind`'s, else 0), as the frame's `weather_tint[3].w` gives it.
    pub fn heading_angle(&self) -> f32 {
        let pick = |v: [f32; 2]| {
            let v = glam::Vec2::from(v);
            (v.is_finite() && v.length_squared() > 1e-6).then(|| v.to_angle())
        };
        pick(self.heading).or_else(|| pick(self.wind)).unwrap_or(0.0)
    }
}

impl Default for RainLook {
    fn default() -> Self {
        Self {
            puddles: true,
            distance: 38.0,
            wind: [0.0; 2],
            drift: [0.0; 2],
            run: 0.0,
            heading: [0.0; 2],
            wind_frame: [0.0; 2],
            quality: 2,
            snow: 0.0,
            snow_detail: 0,
            water_foam: 0,
            snow_rough: 0,
            memory_reach: 60.0,
            snow_distance: 60.0,
            deep_reach: 15.0,
            snow_lying: 0.0,
            snow_settles: true,
            footprints: false,
            trail_extent: 32.0,
            trail_centre: [0.0; 2],
            ice: false,
            deep_snow: false,
            lightning: [0.0; 4],
            aurora: [0.0; 4],
            snow_stamps: [[0.0; 4]; SNOW_STAMPS],
            snow_stamp_count: 0,
            snow_stamp_z: [0.0; SNOW_STAMPS],
            clean: false,
            fill: false,
            tint: WeatherTint::NONE,
            gust: 0.0,
            fall_speed: 1.0,
            flutter: 1.0,
            fall_melts: true,
            sand: 0.0,
            fall_seen: 1.0,
        }
    }
}

/// What Aurora Weather's wind blows about (debris.rs): the user's choice,
/// as the viewer cannot know the place (a forest, a city street, a desert).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebrisKind {
    /// Leaves falling from the foliage around (canopy map).
    #[default]
    Leaves,
    /// Sand streaming past near the ground.
    Sand,
    /// Paper and litter tumbling along a street.
    Paper,
    /// Embers rising and glowing.
    Embers,
    /// Dust motes hanging in the air, glinting in the sun.
    Motes,
}

impl DebrisKind {
    /// Its number in debris_sim.wgsl (`DK_*`; 0 is none).
    pub fn index(self) -> u32 {
        match self {
            DebrisKind::Leaves => 1,
            DebrisKind::Sand => 2,
            DebrisKind::Paper => 3,
            DebrisKind::Embers => 4,
            DebrisKind::Motes => 5,
        }
    }
}

/// Aurora Weather's debris this frame (debris.rs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DebrisLook {
    pub kind: DebrisKind,
    /// How much of it (0..1): a share of the pool, more in the wind.
    pub density: f32,
    /// The pool's size: 0 low, 1 medium, 2 high (the weather's quality).
    pub quality: u32,
    /// Leaves with no foliage near: a thin stream from upwind (else none).
    pub stream: bool,
    /// Its size scale (0.5..2, 1 as made).
    pub size: f32,
    /// The user's own pictures (bindless slots, 0 for none; the leading
    /// ones used): [0] for the leaves, [1] for the paper. With none, the
    /// shapes drawn in the shader.
    pub pictures: [[u32; 8]; 2],
}

impl Default for DebrisLook {
    fn default() -> Self {
        DebrisLook {
            kind: DebrisKind::Leaves,
            density: 0.5,
            quality: 2,
            stream: false,
            size: 1.0,
            pictures: [[0; 8]; 2],
        }
    }
}

/// How Aurora Weather's fog is drawn (fog.rs): its cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FogTier {
    /// Height fog worked out on each surface, no volume: nearly free.
    Height,
    /// The froxel volume, lit by the sun (its shadows: god rays) and the sky.
    Volumetric,
    /// The volume lit by the local lights too (neon through fog).
    #[default]
    VolumetricLights,
}

/// Aurora Weather's fog for a frame (fog.rs). `FrameParams::fog` None: no
/// fog, nothing allocated nor run, the image of before.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogLook {
    pub tier: FogTier,
    /// The weather's quality (0 low, 1 medium, 2 high): the volume's
    /// resolution and reach.
    pub quality: u32,
    /// How thick, 0..1 (the slider; fog.rs `base_extinction`).
    pub density: f32,
    /// The region's sky haze scales it: a hazy sky, a thicker fog.
    pub from_sky: bool,
    /// How fast it thins with height above the ground it pools on (m: the
    /// height over which it falls to a third).
    pub height: f32,
    /// Its own colour (linear RGB, the light it scatters); None: white, the
    /// sky's light alone colours it as it does the haze.
    pub color: Option<[f32; 3]>,
    /// The scattering's lean toward the light (Henyey-Greenstein g, 0
    /// even to 0.9 a tight glow around each light).
    pub anisotropy: f32,
    /// How far the wind has carried it (m, world x and y).
    pub drift: [f32; 2],
    /// Seconds of the UTC day: the noise's slow change, the same for every
    /// viewer at the same moment.
    pub clock: f32,
    /// The south-west corner of the camera's region on the grid (m): the
    /// noise is anchored to the grid, the same wisps at the same place.
    pub region_origin: [f64; 2],
}

/// Aurora Weather's fog: the ground it pools on, in a square around the
/// camera (`FOG_GROUND_SIZE` cells a side, row by row from `origin`). Per
/// cell: x the terrain (or the water above it), y that ground smoothed over
/// tens of metres, the level the fog fills up to. Empty: none (the camera's
/// ground level everywhere).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FogGround {
    pub origin: [f32; 2],
    pub extent: f32,
    pub heights: std::sync::Arc<[[f32; 2]]>,
}

/// Cells a side of [`FogGround`].
pub const FOG_GROUND_SIZE: u32 = 256;

/// A photo drawn in tiles reads GTAO's depth of the whole photo beyond
/// each tile: a tile drawn alone has no scene past its guard band, and near
/// the camera GTAO's radius (0.73 m) spans thousands of pixels, so its
/// horizon search read the border's depth again for a wall, light and dark
/// steps along the seams. The farther a sample, the coarser the depth level
/// it reads: a whole frame at a fraction of the photo's size serves them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PhotoContext {
    /// Outside a tiled photo: a context kept from one is freed.
    #[default]
    None,
    /// The whole photo, drawn small before its tiles: GTAO's depth levels
    /// are kept.
    Record,
    /// A tile: GTAO's samples past it read the kept depth.
    Use,
}

/// A photo drawn in parts (`FrameParams::photo_job`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhotoJob {
    /// Another for each photo: two of one size may follow each other with
    /// no frame between them.
    pub id: u64,
    /// The pixels of its largest part, its tiles' context included until
    /// it is drawn: what the video memory has to hold.
    pub pixels: u64,
}

/// Camera and environment for one frame.
#[derive(Debug, Clone)]
pub struct FrameParams {
    /// Session-local scripted vision effects; empty keeps the normal render path.
    pub rlva_spheres: Vec<SphereEffect>,
    pub rlva_resolution_divisor: u32,
    pub rlva_overlays: Vec<OverlayEffect>,
    /// Linear RGBA from the UI palette for selected-face overlays.
    pub selection_color: [f32; 4],
    /// The rez effect's colors (`rez_apply` in object.wgsl): the brand
    /// gradient of the UI palette, linear, from the line's leading edge to
    /// its trail; the first entry's w is the look (1 grid, 2 scanlines,
    /// 3 wireframe).
    pub rez_gradient: [[f32; 4]; 3],
    /// Brief coverage highlight, zero once the material can be read unaltered.
    pub selection_pulse: f32,
    /// Logical halo width scaled to display pixels.
    pub selection_scale: f32,
    /// Texture slot of the face-select pattern (the grid asset
    /// IMG_FACE_SELECT) once it is loaded; 0 while it loads and offline,
    /// where the shader draws its procedural stand-in.
    pub face_select_texture: u32,
    /// The poser's hovered part (Aurora's own): bit j for the skeleton's
    /// palette joint j, drawn on `part_faces` in `part_color` (linear RGBA)
    /// as a selection's halo with a light tint inside.
    pub part_joints: [u32; 8],
    pub part_color: [f32; 4],
    /// LiveMesh's Fit lab clipping map on `fit_body` (fit_clip.rs): off
    /// when None.
    pub fit_clip: Option<crate::FitClipParams>,
    /// Palette-joint part classes (0 occluder, 1 body, 2 face, 3/4 hands,
    /// 5 wings, 6 tail), eight four-bit classes per word. The shader sums
    /// each part's weights and interpolates them before picking a part.
    pub part_classes: [u32; 32],
    /// The pixel whose visible part of `part_faces` to read back
    /// (part_pick.rs): the cursor while Ctrl hovers the subject.
    pub part_pick: Option<[u32; 2]>,
    pub view: Mat4,
    /// VR pivot policy; ignored by the desktop renderer.
    pub vr_rig: crate::stereo_view::RigMode,
    /// Region-local coordinate identity for feedback consumed by locomotion.
    pub vr_origin: Option<u64>,
    pub vr_revision: u64,
    pub proj: Mat4,
    /// A photo drawn in tiles: the part of it this frame draws, `proj`
    /// being this times the whole photo's projection (the viewer's
    /// `snapshot::tile_matrix`); identity otherwise. The sun's cascades
    /// and their casters are fitted to the whole photo, so that every tile
    /// reads the shadow maps of one pass.
    pub photo_tile: Mat4,
    /// How many times taller, in pixels, the image is than the viewfinder's
    /// view of the same field: 1 in the window, the photo's height over
    /// the viewfinder's in a photo. The screen-space effects measured in
    /// pixels (the contact shadows) keep their size in the image with it.
    pub photo_scale: f32,
    /// How many times its size the photo is drawn, to be reduced once
    /// complete (the photo quality's supersampling); 1 otherwise. The
    /// sharpening reads the neighbours of the reduced photo's pixels: one
    /// pixel apart, the reduction averaged most of it away.
    pub photo_reduced: u32,
    /// The whole photo's depth around the tiles (`PhotoContext`).
    pub photo_context: PhotoContext,
    /// A photo is being drawn in parts (the viewer's photo job, from its
    /// first part asked to its last taken), the frames between its parts
    /// included: the renderer keeps the pipelines and the captures'
    /// Ray Reconstruction state it began with until it is over.
    pub photo_job: Option<PhotoJob>,
    /// The Director renders a film offline, the window's frames between
    /// the film's included: one capture from its first frame to its last
    /// for the captures' Ray Reconstruction (`dlss::snapshot_begins`). Its
    /// number, another for each film.
    pub film_job: Option<u64>,
    /// This frame is one of that film's: the film's time since the one
    /// before it, which the exposure eases by. Set from its request
    /// (`FilmRequest::dt`).
    pub film_dt: Option<f32>,
    /// The view is of another place than the last frame's (a teleport's
    /// arrival): the local exposure takes its level at once.
    pub exposure_cut: bool,
    pub camera_pos: Vec3,
    pub near: f32,
    pub far: f32,
    pub fov_y: f32,
    pub time: f32,
    /// The instant the rez effects and the portal swirl are drawn at
    /// (`AnimClock`): held for a photo in tiles, else None for now.
    pub anim_at: Option<std::time::Instant>,
    /// The instant the animated textures are drawn at: held for a photo
    /// in tiles and while the photo mode freezes the world (whose objects
    /// still rez in as the camera finds them), else None for now.
    pub tex_anim_at: Option<std::time::Instant>,
    pub sun_dir: Vec3,
    pub sun_visible: f32,
    pub sun_color: Vec3,
    pub sky_zenith: Vec3,
    pub sky_horizon: Vec3,
    pub ground_color: Vec3,
    pub fog_color: Vec3,
    pub fog_density: f32,
    pub exposure: f32,
    /// The automatic exposure held where it is (the photo viewfinder's
    /// AE-L), as for a photo.
    pub exposure_lock: bool,
    /// Share of the tone mapped color over the exposed linear one on skies
    /// that are not classic (RenderTonemapMix, 0.7 in the Legacy Viewer).
    pub tonemap_mix: f32,
    /// Contrast adaptive sharpening strength (0 = off; Firestorm RenderCASSharpness).
    pub sharpen: f32,
    /// Screen-space glow of faces with a glow value (RenderGlow).
    pub glow: bool,
    /// Aurora's bloom (bloom.rs): the share of the light over the
    /// threshold spread around the bright parts, 0 = off.
    pub bloom: f32,
    /// Aurora's sun and moon shafts (sun_shafts.rs): their strength, 0 =
    /// off (`AURORA_SUN_RAYS` overrides it).
    pub sun_rays: f32,
    pub water_height: f32,
    /// Aurora's own, with the far terrain: past an area (min x, min y, max
    /// x, max y: the connected regions' water) the water lies at another
    /// height, the void water's at the area's sea level
    /// (scene/water.rs), and what is under it there is seen through it.
    /// None: `water_height` everywhere, as LLVOVoidWater.
    pub void_water: Option<([f32; 4], f32)>,
    pub shadows: bool,
    /// With `shadows`, the projectors' maps alone: the sun casts none (its
    /// cascades stay empty), and there are no contact shadows nor anything
    /// traced. The Avatar Studio's, where only the user's studio lights cast
    /// shadows and most of the world the ray tracer holds is not drawn.
    pub projector_shadows_only: bool,
    /// Distance covered by the shadow cascades.
    pub shadow_distance: f32,
    /// With soft shadows: the size of the light, 1 = 2.3 degrees across (the
    /// real sun, 0.53 degrees, is a softness of 0.23), 0 = a light with no size, the shadows
    /// of before (the Preferences' value, or the photo's own).
    pub shadow_softness: f32,
    /// How dark the sun's shadows are, 1 = as before, 0 = no shadow (the
    /// Preferences' value, or the photo's own).
    pub shadow_intensity: f32,
    /// Shared: the passes of a frame copy its parameters, not the list.
    pub lights: std::sync::Arc<Vec<PointLight>>,
    /// Those of `lights` that stand for several lamps at one spot, their
    /// colours added up ([`crate::light_list::used`]), by their place, and the
    /// part of that colour that the strongest of the lamps gives.
    pub lights_merged: std::sync::Arc<Vec<(u32, f32)>>,
    /// The user allows more lights than the frame's uniform holds, so another
    /// frame's `lights` may be more, however few these are (lamp_casters.rs).
    pub lights_long: bool,
    /// The projectors of `lights` that cast shadows (drawn with `shadows`).
    pub spot_shadows: [Option<SpotShadow>; crate::projector_shadows::MAX_PROJECTOR_SHADOWS],
    pub clear_color: Vec4,
    pub sky: SkyParams,
    pub water: WaterParams,
    pub mirror: Option<MirrorParams>,
    pub probes: ProbeFrame,
    /// Debug: triangle edges over the scene.
    pub wireframe: bool,
    /// Debug: glow amount view (red = glow x10, green x2) instead of the image.
    pub debug_glow: bool,
    /// Comparison ([`BlendDiscard::Alternate`]): this frame lights the
    /// invisible fragments of the blended faces before dropping them.
    pub blend_late_discard: bool,
    /// Comparison ([`crate::light_tiles::LightCulling::Alternate`]): this
    /// frame's fragments walk the whole light list.
    pub all_lights: bool,
    /// Comparison ([`crate::probes::ProbeWalk::Alternate`]): this frame's
    /// fragments walk the whole probe list.
    pub probe_walk_list: bool,
    /// Debug views and checks asked from the interface.
    pub debug: DebugRender,
    /// Depth of field (RenderDepthOfField); None: off, at no cost.
    pub dof: Option<DepthOfField>,
    /// Motion blur (motion_blur.rs, Aurora's own); None: off, at no cost.
    pub motion_blur: Option<MotionBlur>,
    /// The frame's part in a picture made of several (picture_sum.rs); None,
    /// a frame like any other, at no cost.
    pub sum: Option<PictureSum>,
    /// The same for the poses of a strobe (strobe.rs); never with `sum`.
    pub strobe: Option<StrobeFrame>,
    /// The trails of the lights moved through the photo, laid over the picture
    /// that `sum` shows (light_trail.rs).
    pub trails: std::sync::Arc<[TrailSegment]>,
    /// The same for a picture seen through a true lens (true_lens.rs), `dof` being
    /// then what is left to each of its points; never with `sum` nor `strobe`.
    pub lens: Option<LensPicture>,
    /// A cut-out photo (cutout.rs): no sky, terrain or water, no glow, and
    /// what is drawn keeps its coverage, in the snapshot's alpha or over a
    /// checkerboard on the live view.
    pub cutout: bool,
    /// The flat color (linear RGB) the live view of a cut-out frame shows
    /// where nothing is drawn, instead of the checkerboard: a key color to
    /// film against (the Director's green screen). A snapshot keeps its
    /// alpha whatever this says.
    pub cutout_key: Option<[f32; 3]>,
    /// The live view of a cut-out frame keeps its coverage in its alpha, as
    /// a snapshot does (straight color over black on the screen): a film
    /// recorded from it has a transparent background.
    pub cutout_alpha: bool,
    /// Rain prototype: how hard it rains, 0 (none) to 1 (a downpour).
    pub rain: f32,
    /// The 3D drawing is paused (gaming mode, a window behind on a busy
    /// card or past the driver's memory budget: the viewer's busy_pause.rs):
    /// nothing of the scene is drawn, so nothing falls and the weather's
    /// memory holds still. What lies on the ground (wet, puddles, snow,
    /// footprints) is kept as it was, not dried or melted, and goes on from
    /// there once the drawing comes back (its steps' time is capped at a
    /// second, `RainWet::advance`).
    pub scene_paused: bool,
    /// The sun's shadows are on in the settings, and off in this frame only
    /// because the world is not on screen yet (the login and loading
    /// screens): the world's first frame turns them on.
    pub shadows_to_come: bool,
    /// Aurora Weather: the footprints kept in the region, oldest first, each
    /// x, y (m), heading (rad), half length (m), the sole's height (m), the
    /// snow fallen when it was pressed (`snow_fallen`'s count), how hard it
    /// presses, its width over its length. They are the last of the
    /// `snow_prints_total` kept so far (only those after the ones already
    /// drawn are drawn again); `snow_prints_epoch` changes when they all
    /// go at once.
    pub snow_prints: Option<std::sync::Arc<Vec<[f32; 8]>>>,
    pub snow_prints_total: u64,
    pub snow_prints_epoch: u64,
    /// How much snow has fallen so far (seconds of falling, times how hard):
    /// a print fills in as it grows.
    pub snow_fallen: f32,
    /// Rain prototype: the puddles and how far the wet ground is drawn.
    pub rain_look: RainLook,
    /// The sky's rendering type is hidden (the viewer's Advanced ›
    /// Rendering types): the view starts from `clear_color` instead.
    pub hide_sky: bool,
    /// Hide the water's optical effects with its surface (Advanced › Rendering types).
    pub hide_water: bool,
    /// The photo's look (looks.rs), over the image once tone mapped; None:
    /// none, at no cost.
    pub look: Option<crate::looks::PhotoLook>,
    /// The photo filters' catalogue pictures (look_thumbs.rs): a new still
    /// and one look drawn on it; None: none, at no cost (their images are
    /// let go after a while).
    pub look_thumbs: Option<crate::look_thumbs::ThumbRequest>,
    /// Volumetric clouds in the place of the Legacy Viewer's flat layer
    /// (clouds.rs); None: the Legacy layer, with nothing else running.
    pub clouds: Option<CloudsFrame>,
    /// Aurora Weather's fog (fog.rs); None: none, at no cost.
    pub fog: Option<FogLook>,
    /// Aurora Weather's debris (debris.rs); None: none, at no cost.
    pub debris: Option<DebrisLook>,
    /// The light of gifts around who receives them (gift_light.rs), the
    /// latest first; empty: none, at no cost.
    pub gift_lights: Vec<crate::gift_light::GiftLight>,
    /// Planet curvature (curvature.rs, Aurora's own): the planet's radius
    /// in metres; None: the flat regions, as the Legacy Viewer draws them.
    pub curvature: Option<f32>,
    /// The land past the draw distance (far_terrain.rs, Aurora's own); None:
    /// none, at no cost.
    pub far_terrain: Option<crate::far_terrain::FarFrame>,
    /// A square of the land around to draw from above with this frame
    /// (far_survey.rs), for the far terrain or the maps.
    pub survey: Option<std::sync::Arc<crate::far_survey::Survey>>,
    /// Whether squares are surveyed at all: the surveyor stays, its pictures
    /// still on their way are delivered. Off, it is dropped.
    pub surveying: bool,
}

impl FrameParams {
    /// Put `lights` in another order ([`reorder`]).
    pub(crate) fn reorder_lights(&mut self, order: &[usize]) {
        reorder(&mut self.lights, &mut self.spot_shadows, &mut self.lights_merged, order);
    }
}

/// Put `lights` in another order: the place each had, `order` holding all.
/// What names a light by its place, a shadow map and one that stands for
/// several, follows it.
fn reorder(
    lights: &mut std::sync::Arc<Vec<PointLight>>,
    shadows: &mut [Option<SpotShadow>],
    merged: &mut std::sync::Arc<Vec<(u32, f32)>>,
    order: &[usize],
) {
    *lights = std::sync::Arc::new(order.iter().map(|&from| lights[from]).collect());
    let place = |was: u32| order.iter().position(|&from| from == was as usize).map_or(was, |at| at as u32);
    for shadow in shadows.iter_mut().flatten() {
        shadow.light = place(shadow.light);
    }
    if !merged.is_empty() {
        *merged = std::sync::Arc::new(merged.iter().map(|&(light, part)| (place(light), part)).collect());
    }
}

/// The volumetric clouds' inputs that are not in the sky: where the camera
/// is on the grid, which the pattern is anchored to.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CloudsFrame {
    /// The south-west corner of the region the camera's position is relative
    /// to (metres on the grid): positions stay continuous across regions.
    pub region_origin: [f64; 2],
    /// Size of the cloud texture as loaded so far (it grows while it loads;
    /// the weather map is drawn again for it).
    pub texture_size: (u32, u32),
    /// Revision of the cloud texture's texels (`Textures::revision_of`):
    /// a reload of the same size changes it, and the weather map follows.
    pub texture_revision: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct SphereEffect {
    pub origin: Vec3,
    pub mode: u32,
    pub extend: u32,
    pub params: [f32; 4],
    pub range: [f32; 4],
}

/// The lens of the depth of field, worked out by the viewer for the frame
/// (LLPipeline::renderDoF's uniforms of cofF.glsl).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthOfField {
    /// Circle of confusion in pixels of the image for (s - z) / z, s the
    /// focus distance and z a point's distance along the view axis.
    pub coc_scale: f32,
    /// Focus distance along the view axis (m).
    pub focus: f32,
    /// The far end of the zone kept sharp (m), `focus` for a single plane:
    /// the photo viewfinder's group focus keeps every avatar between its
    /// nearest (`focus`) and its farthest sharp, the blur growing beyond
    /// each end as a lens's from its plane.
    pub focus_far: f32,
    /// Largest circle (pixels of the image; CameraMaxCoF at the window's
    /// height).
    pub max_coc: f32,
    /// Pixels of the image for each of the window's its rows cover: 1 in
    /// the window, more in a photo, never less. The circles too small to
    /// be drawn are told in the window's pixels: told in the image's, a
    /// photo blurred what its viewfinder had shown sharp.
    pub pixel: f32,
    /// Samples of the blur's gather.
    pub samples: u32,
    /// Debug: near field red, far field blue, sharp grey.
    pub debug: bool,
    /// Focus peaking (the photo viewfinder's manual focus): the sharp
    /// edges painted this linear colour.
    pub peaking: Option<[f32; 3]>,
    /// How strongly small bright points out of focus become discs of light
    /// (bokeh.rs), 0 (none) to 1.
    pub highlights: f32,
    /// The sides of the lens's opening, which what is out of focus takes the
    /// shape of: under 3, round.
    pub blades: u32,
    /// The rim of what is out of focus: -1 a soft edge, 0 even, 1 a bright
    /// ring.
    pub rim: f32,
}

/// A frame that is part of a picture made of several (picture_sum.rs): the
/// light of each one that the scene has not is added up. Aurora's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureSum {
    /// Which picture: its frames all have the same number, and no other one
    /// has it.
    pub id: u64,
    pub step: SumStep,
    pub shown: SumShown,
    /// How many frames were added to the base, with this one if it is one: a
    /// frame that never came is told by the next (`RenderStats::picture_sum`).
    pub nth: u32,
}

/// What a frame of a [`PictureSum`] is for.
///
/// The scene shown is a frame of its own, as good as any other. The light is
/// taken from plain ones ([`SumStep::plain`]), which come out the same, noise
/// and all, but for the lamps that differ: what differed for another reason
/// would be added as many times as there are frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SumStep {
    /// A frame drawn as any other, without the light to add: the scene the
    /// sum is laid over.
    Scene,
    /// The same scene drawn plainly: what the next ones are compared with. The
    /// sum is empty.
    Base,
    /// The base drawn again, the sum kept: other frames came since the last one
    /// that was compared, and the scene may not be what it was.
    Rebase,
    /// As the base, with some of the light: what it has more is added.
    Add,
    /// A frame drawn as any other, and not kept.
    Over,
}

impl SumStep {
    /// Drawn without ray tracing, volumetric clouds or anything of the frames
    /// before it, with the jitter and the noise of its base.
    pub fn plain(self) -> bool {
        matches!(self, SumStep::Base | SumStep::Rebase | SumStep::Add)
    }
}

/// The picture that comes out of a frame of a [`PictureSum`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SumShown {
    /// None: another frame of the photo follows.
    Nothing,
    /// The frame itself.
    Frame,
    /// The sum over the scene kept.
    Sum,
    /// The last picture shown, while a new one is made.
    Kept,
    /// The sum over the scene kept, for the last time: the photo's.
    Final,
}

/// Bytes of video memory a pixel of a photo takes for its [`PictureSum`]:
/// the scene, the one its frames are compared with, and the light.
pub const SUM_BYTES: u64 = 24;

/// A frame of a strobe (strobe.rs): one picture with several poses of the same
/// avatars. Aurora's own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrobeFrame {
    /// Which picture: its frames all have the same number, and no other one
    /// has it.
    pub id: u64,
    pub step: StrobeStep,
    pub shown: StrobeShown,
    pub style: StrobeStyle,
    /// How many poses are in, with this one if it is one: a frame that never
    /// came is told by the next (`RenderStats::strobe`).
    pub nth: u32,
    /// Drawn while the camera moves: a few rays in place of a photo's.
    pub quick: bool,
}

/// How the poses of a strobe make one picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrobeStyle {
    /// As if several dancers stood there: the nearer covers the farther.
    #[default]
    Solid,
    /// Each pose see-through over those before it.
    Ghosts,
}

/// What a frame of a strobe shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StrobeStep {
    /// The scene without the avatars recorded: what the poses are compared
    /// with.
    Empty,
    /// The scene with one of their poses, laid over the others at `strength`
    /// (Ghosts).
    Pose { strength: f32 },
    /// A frame drawn as any other, which joins nothing.
    Over,
}

impl StrobeStep {
    /// Compared with the picture's others: it has nothing of the frames before
    /// it, and the jitter, the noise and the clocks of the first.
    pub fn compared(self) -> bool {
        self != StrobeStep::Over
    }
}

/// The picture that comes out of a frame of a strobe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrobeShown {
    /// None: another frame of the photo follows.
    Nothing,
    /// The frame itself.
    Frame,
    /// The last whole picture, while a new one is made.
    Kept,
    /// The poses joined, this one the last: the picture shown from now on.
    Whole,
    /// The poses joined, for the last time: the photo's.
    Final,
}

/// Bytes of video memory a pixel of a photo takes for its strobe: what is solid in
/// the frame, the scene without the avatars, and the poses joined, twice, with the
/// scene under them for the Ghosts.
pub fn strobe_bytes(style: StrobeStyle) -> u64 {
    let layer = match style {
        StrobeStyle::Solid => 16,
        StrobeStyle::Ghosts => 24,
    };
    4 + 12 + 2 * layer
}

/// A frame of a picture seen through a true lens (true_lens.rs): the scene from
/// many points of the lens's opening, averaged. Aurora's own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LensPicture {
    /// Which picture: its frames all have the same number, and no other one
    /// has it.
    pub id: u64,
    pub step: LensStep,
    pub shown: LensShown,
    /// How many of its points are in, with this one if it is one: a frame that
    /// never came is told by the next (`RenderStats::lens`).
    pub nth: u32,
}

/// What a frame of a [`LensPicture`] is for. (One a frame, copied with its parameters:
/// a box would cost more than the bytes it saves.)
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LensStep {
    /// The scene seen from this point of the lens.
    Point(LensPoint),
    /// A frame drawn as any other, which joins nothing.
    Over,
}

/// The picture that comes out of a frame of a [`LensPicture`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LensShown {
    /// None: another frame of the photo follows.
    Nothing,
    /// The frame itself, the last whole picture let go.
    Frame,
    /// The last whole picture, or the frame when there is none.
    Kept,
    /// The points averaged, this one the last: the picture shown from now on.
    Whole,
    /// The points averaged, for the last time: the photo's.
    Final,
}

/// A point of a lens's opening, whose radius is 1 here: x to the right, y up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LensPoint {
    /// How many points the picture has.
    pub count: u32,
    pub at: [f32; 2],
    /// Its share of the light: those of all the points add up to 1.
    pub weight: f32,
    /// The points beside it: it stands for the patch of the opening that is
    /// nearer to it than to these.
    pub around: [[f32; 2]; LENS_AROUND],
    /// How large its patch is, against that of a point of a round opening.
    pub area: f32,
    /// The opening's sides (round under 3) and its rim, as `DepthOfField`'s.
    pub blades: u32,
    pub rim: f32,
    /// `DepthOfField::highlights` of the whole lens.
    pub highlights: f32,
    /// The whole lens's circle: `DepthOfField::coc_scale` and `focus`.
    pub circle: [f32; 2],
    /// `DepthOfField::pixel` of the whole lens.
    pub pixel: f32,
    /// The lens's radius (m).
    pub radius: f32,
    /// The view of the lens's middle, which the shadow maps are fitted to: the
    /// same for every point.
    pub middle: Mat4,
    /// The projection that goes with it: what is drawn over the picture (the sun's
    /// shafts) is of that view.
    pub middle_proj: Mat4,
}

impl LensPoint {
    /// How far beside the middle's view the lens sees at most, `z` metres away: the views
    /// of its points meet where it focuses.
    pub fn beside(&self, z: f32) -> f32 {
        self.radius * (z / self.circle[1].max(1e-3) - 1.0).abs()
    }
}

/// How many neighbours a [`LensPoint`] is told of: more than a patch has sides.
pub const LENS_AROUND: usize = 16;

/// A piece of the trail a light leaves in a photo (light_trail.rs), in render
/// space. Aurora's own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrailSegment {
    pub a: Vec3,
    pub b: Vec3,
    /// From edge to edge (m).
    pub width: f32,
    /// Linear, its brightness included.
    pub color: Vec3,
}

/// The motion blur of a frame, worked out by the viewer (motion_blur.rs).
/// Aurora's own: the Legacy Viewer draws none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionBlur {
    /// How much of each pixel's motion since the last frame the blur
    /// spreads: the shutter's open time over the frame's time (0.5: a
    /// 180° shutter).
    pub scale: f32,
    /// The longest streak, as a share of the image's height.
    pub max_share: f32,
    /// Samples of the gather along the motion.
    pub samples: u32,
}

/// Views shown instead of the image, and checks painted over it
/// (Preferences › Debug). The environment variables that ask for the same
/// still do, whatever this says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DebugRender {
    /// The shadow cascade each pixel reads, darkened by its shadow
    /// (AURORA_DEBUG_SHADOWS).
    pub shadows: bool,
    /// The ambient occlusion of the screen alone.
    pub ambient_occlusion: bool,
    /// Magenta where a local light reaches a fragment without being in
    /// its sets (AURORA_LIGHT_TILES=check).
    pub check_light_sets: bool,
    /// Magenta where a reflection probe covers a fragment without being
    /// in its sets (AURORA_PROBE_WALK=check).
    pub check_probe_sets: bool,
}

/// Where the blended faces drop their invisible fragments (`fs_blend` in
/// object.wgsl; AURORA_BLEND_EARLY_DISCARD). The image is the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendDiscard {
    /// Before the lighting (the default).
    Early,
    /// After it, as before (`0`).
    Late,
    /// Both pipelines, each frame choosing with
    /// [`FrameParams::blend_late_discard`] (`alt`).
    Alternate,
}

impl BlendDiscard {
    pub fn from_env() -> BlendDiscard {
        static MODE: std::sync::OnceLock<BlendDiscard> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| match std::env::var("AURORA_BLEND_EARLY_DISCARD").as_deref().map(str::trim) {
            Ok("0") => BlendDiscard::Late,
            Ok("alt") => BlendDiscard::Alternate,
            _ => BlendDiscard::Early,
        })
    }
}

/// One reflection probe as the scene shaders see it (reflectionProbeF.glsl
/// refSphere / refParams / refIndex / refBox, in world space).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
pub struct ProbeGpu {
    /// Influence sphere center and radius.
    pub center_radius: [f32; 4],
    /// x irradiance (ambiance) scale, y radiance scale, z fade in (0..1),
    /// w kind: 0 automatic, 1 manual sphere, -1 manual box.
    pub params: [f32; 4],
    /// x cube slot in the probe array.
    pub slot: [u32; 4],
    /// World -> unit box ([-1, 1]^3 inside) for box probes.
    pub box_inv: [[f32; 4]; 4],
}

/// One cube face to capture this frame.
#[derive(Debug, Clone, Copy)]
pub struct ProbeCapture {
    pub slot: u32,
    pub origin: Vec3,
    /// Near clip of the capture (LLReflectionMap::getNearClip).
    pub near: f32,
    /// How far from `origin` the capture draws objects (m), its far clip
    /// (RenderReflectionProbeDrawDistance in display_update_camera).
    pub reach: f32,
    /// Cube face 0..5 (+X, -X, +Y, -Y, +Z, -Z).
    pub face: u32,
    /// Default probe: sky and terrain only.
    pub sky_only: bool,
    /// Last face of the cube: filter the radiance mips into `slot` afterwards.
    pub finish: bool,
    /// What this frame draws of the face: its radiance and irradiance
    /// captures together, or one of them (`CapturePass`).
    pub pass: CapturePass,
    /// The first capture of the probe's cube: its shadow map is drawn
    /// then, and its irradiance faces start over.
    pub first: bool,
    /// What the irradiance pass multiplies the local lights by
    /// (LLReflectionMapManager::mLightScale).
    pub light_scale: f32,
}

/// The probe face a frame captured (`AURORA_PROFILE`): its cube slot (0:
/// the default probe), its face, what it drew of it, and whether it was
/// the first capture of the cube (its shadow map) or its last (the
/// filtering).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeFaceTag {
    pub slot: u32,
    pub face: u32,
    pub pass: CapturePass,
    pub first: bool,
    pub finish: bool,
}

/// GPU times of a probe capture (ms): the probe's shadow map (drawn with
/// its first capture), the radiance face, the irradiance face (a sky with
/// a probe ambiance), the filtering (after its last capture).
#[derive(Debug, Clone, Copy)]
pub struct ProbeFaceTimes {
    pub tag: ProbeFaceTag,
    pub ms: [f32; 4],
}

/// What a probe capture draws (`AURORA_PROFILE`, the GPU culling's
/// counts): the draws and triangles of each of its passes (radiance,
/// irradiance: a capture drawing both draws them twice), the draws of its
/// shadow map.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProbeCounts {
    pub draws: u32,
    pub shadow_draws: u32,
    pub triangles: u32,
}

/// Reflection probes for one frame (LLReflectionMapManager).
#[derive(Debug, Clone, Default)]
pub struct ProbeFrame {
    pub enabled: bool,
    /// Index 0 is the default (sky) probe.
    pub probes: Vec<ProbeGpu>,
    pub capture: Option<ProbeCapture>,
    /// The local lights of the probe being captured, chosen from its place
    /// and held for its whole cube: `FrameParams::lights` are the camera's,
    /// and would light the capture as the view happens to be turned.
    pub lights: Vec<PointLight>,
    /// The captures draw one pass a frame (`CapturePass`), as by default,
    /// or both together (`AURORA_PROBE_SPLIT`): what the profile counts
    /// this frame's GPU time with.
    pub split: bool,
}

/// What a frame draws of a probe's cube face. The Legacy Viewer draws one
/// pass a frame, the six irradiance faces then the six radiance faces
/// (LLReflectionMapManager::doProbeUpdate); the default probe, which sees
/// the sky and the terrain only, draws both together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CapturePass {
    /// The radiance face, then (a sky with a probe ambiance) the
    /// irradiance face.
    #[default]
    Both,
    Irradiance,
    Radiance,
}

impl CapturePass {
    pub fn radiance(self) -> bool {
        self != CapturePass::Irradiance
    }

    pub fn irradiance(self) -> bool {
        self != CapturePass::Radiance
    }

    /// Its name in the profile lines.
    pub fn name(self) -> &'static str {
        match self {
            CapturePass::Both => "both",
            CapturePass::Irradiance => "irradiance",
            CapturePass::Radiance => "radiance",
        }
    }
}

/// The shadow pass of a frame, by cascade (near to far).
#[derive(Debug, Clone, Copy, Default)]
pub struct ShadowStats {
    /// Casters drawn in each cascade, without those left out for being
    /// hidden from the light (shadow_occlusion.rs).
    pub draws: [u32; 3],
    /// Of which those of the CPU lists (with the GPU lists: the terrain).
    pub cpu_draws: [u32; 3],
    /// With AURORA_PROFILE and the GPU lists: triangles of the GPU casters,
    /// then the rigged ones (avatars, rigged meshes) and their triangles,
    /// these two before any is left out.
    pub triangles: [u32; 3],
    pub rigged_draws: [u32; 3],
    pub rigged_triangles: [u32; 3],
    /// What `GpuElement::ShadowsDepth` is made of (ms): the GPU culling,
    /// the three cascades, then the depth prepass with the occlusion; None
    /// without in-pass timestamps.
    pub gpu_ms: Option<[f32; 5]>,
}

/// What the renderer's workers do with the pipelines a change of the
/// settings asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderWork {
    /// The driver compiles at least one of the sets.
    Compiling,
    /// Every set is in the viewer's pipeline cache (pipeline_cache.rs): the
    /// driver loads it.
    Loading,
}

impl ShaderWork {
    /// From the sets being made, each said to be in the cache or not.
    pub fn of(cached: impl IntoIterator<Item = bool>) -> Option<Self> {
        cached.into_iter().fold(None, |work, cached| {
            Some(if cached && work != Some(Self::Compiling) {
                Self::Loading
            } else {
                Self::Compiling
            })
        })
    }
}

/// The video memory of the render targets that follow the image's size, as
/// last made (`RenderStats::target_memory`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TargetMemory {
    /// The world's targets, and the pixels the world is drawn at: fewer than
    /// the image's when it is upscaled.
    pub world: u64,
    pub world_pixels: u64,
    /// The anti-aliasing's (TAA, FSR, DLSS), and the pixels it draws.
    pub taa: u64,
    pub taa_pixels: u64,
    /// The lists of the exact blend order (`blend_exact.rs`) for the world's
    /// pixels while that order is on, whether this view has made them or not:
    /// a view makes them with its first blended face, and one too large for a
    /// binding of the device has none (`Renderer::blend_lists_fit`).
    pub blend_lists: u64,
}

/// The order used for the scene's transparent faces, independently of
/// whether its specialised pipelines were ready. Standard is Layers.
/// A failed Exact frame first draws its nearest-first list in reverse;
/// later packets arrive sorted while the allocation is held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BlendDraw {
    #[default]
    Unmeasured,
    Empty,
    Exact(BlendPrecision),
    Standard,
    Split,
    Stochastic,
    StandardMemory,
    StandardMsaa,
    StandardDevice,
    StandardStochasticFallback,
    ReversedMemory,
    ReversedMsaa,
    ReversedUnavailable,
    Other(RiggedBlendDepth),
    Mixed,
}

impl BlendDraw {
    /// A summary can receive no result, several together or readbacks
    /// out of order. Never attribute a mixed average to the last draw.
    pub fn include(&mut self, draw: Self) {
        if draw != Self::Unmeasured {
            *self = if *self == Self::Unmeasured || *self == draw {
                draw
            } else {
                Self::Mixed
            };
        }
    }
}

/// Per-frame statistics reported by the renderer.
#[derive(Debug, Clone, Copy, Default)]
pub struct RenderStats {
    /// The reflection probe slots the backend holds (`Probes::slots`): fewer
    /// than the settings ask for while the video memory refuses the larger
    /// set. In a headset session, those both eyes hold. 0 until the backend
    /// has answered a frame.
    pub probe_slots: u32,
    /// Which reflection probe set the frame was drawn with, a later made one
    /// having the higher number: a new set holds no capture, also when it
    /// has as many slots as the viewer already placed probes in. In a headset
    /// session, once its eyes draw, the later made of theirs, also for the
    /// frames the headset skips and the window draws. 0 until the backend has answered a
    /// frame.
    pub probe_set: u32,
    /// A swapchain image was presented, including the egui frame.
    pub presented: bool,
    /// The window's image is kept, not presented: the compositor has not
    /// shown the last frame it was given (present_gate.rs, Wayland).
    pub unshown: bool,
    /// Presentation mode of the swapchain the window is shown by (present.rs
    /// `presented`); None until the backend has answered a frame.
    pub present_mode: Option<wgpu::PresentMode>,
    /// The settings the frame was drawn with: the MSAA samples and SSR of
    /// the previous ones while the pipelines for new ones compile (#1746).
    /// None until the backend has answered a frame, and while pipelines
    /// compile (a set for another G-buffer format leaves them as asked).
    pub settings: Option<RenderSettings>,
    /// The same, given while pipelines compile too when the picture would be
    /// the same with them (`ShaderPaths::photo_waits`): what a photo waits
    /// for.
    pub photo_settings: Option<RenderSettings>,
    /// The frame wanted the stochastic order and drew the sorted one, its
    /// pipelines being made or waiting for others to compile first. False
    /// again once they are there, or cannot be made.
    pub order_pending: bool,
    /// The second camera's window asks for a picture and has none to show
    /// yet: its renderer is being made on a worker, or what it needs waits
    /// for video memory (`second_view::still_to_come`). False once its
    /// renderer cannot be made at all.
    pub second_view_preparing: bool,
    /// The video memory refused the targets of the exact order
    /// (`RiggedBlendDepth::Exact`): the blended faces are to come sorted, as
    /// for a device that cannot draw it, until there is room for them.
    pub blend_exact_refused: bool,
    /// Orders submitted since the last result, independently of GPU
    /// timestamps. Multiple orders in one result are reported as Mixed.
    pub blend_draw: BlendDraw,
    /// Pipelines are being made on a worker for a change of the settings
    /// (the scene's set, the ray tracer's), and whether the driver compiles
    /// them or loads them from the viewer's cache: the interface says so.
    /// None when none is.
    pub shader_work: Option<ShaderWork>,
    /// Aurora Weather: snow lies on the ground (local or the region's), as
    /// the footprints' map and the snow cover read it.
    pub snow_lying: bool,
    /// DLSS drew this frame (a skipped frame: the last one that reached
    /// the upscale), and in which mode; None when FSR or another
    /// anti-aliasing did (the setting alone cannot tell: FSR stands in
    /// for a DLSS that failed or is still being made).
    pub dlss_drawing: Option<DlssDrawing>,
    pub draws: u32,
    pub shadow_draws: u32,
    pub shadow: ShadowStats,
    pub triangles: u64,
    pub textures: u32,
    pub texture_bytes: u64,
    /// Texture pages (textures.rs) and their allocated memory.
    pub texture_pages: u32,
    pub texture_page_bytes: u64,
    /// The geometry arena's memory, and what the meshes take of it.
    pub geometry_bytes: u64,
    pub geometry_used: u64,
    /// Successful uploads and most recent cull counts (profiling).
    pub skin_slots: Option<crate::SkinSlotCounts>,
    pub records: u32,
    /// The GPU time of the newest frame measured, the same until a newer
    /// one comes, as for the other `gpu_*` times: an average takes
    /// `gpu_new`.
    pub gpu_ms: Option<f32>,
    /// The frames measured since the last result, each counted once
    /// (gpu_times.rs).
    pub gpu_new: crate::gpu_times::GpuSums,
    /// The world pixels of the frame `gpu_ms` measures (a photo frame's are
    /// the photo's).
    pub gpu_pixels: u64,
    /// The GPU time a photo of `gpu_pixels` is planned by: `gpu_ms`, and
    /// the rounds a photo's traced passes run that the view's frame does
    /// not (the ray-traced lamps' shadows and indirect light).
    pub gpu_photo_ms: Option<f32>,
    /// The last photo or capture frame measured, the same until the next
    /// one: the crash report's photo rows.
    pub gpu_snapshot: Option<SnapshotTime>,
    /// Video memory the render targets that follow the image's size take
    /// for each of its pixels, with the MSAA samples, the effects and the
    /// TAA history of the current settings: measured with wgpu's counters
    /// when they were last made. A photo pass needs as much for each of its
    /// pixels, besides its output and readback.
    pub target_bytes_per_pixel: Option<f32>,
    /// The same video memory in its two parts, measured then.
    pub target_memory: Option<TargetMemory>,
    /// CPU time the main thread spent on the frame's rendering (ms): the
    /// whole encoding when the renderer runs on it, only the frame packet
    /// with a render thread.
    pub cpu_encode_ms: f32,
    pub particles: u32,
    pub water_reflection: bool,
    pub mirror: bool,
    /// Draws hidden by the GPU occlusion (a frame or two late; None = off).
    pub occluded: Option<u32>,
    /// The draw lists were culled on the GPU this frame (gpu_cull.rs).
    pub gpu_cull: bool,
    /// GPU draw lists: objects in view (a frame or two late).
    pub visible_objects: Option<u32>,
    /// GPU time by kind of element (ms), in [`GpuElement::ALL`] order;
    /// None without timestamps between passes.
    pub gpu_elements: Option<[f32; GpuElement::ALL.len()]>,
    /// `gpu_elements` are timed pass by pass (Apple GPUs: no timestamps
    /// inside a pass): the terrain and sky are in the objects' time, the
    /// water surface, glow and wet ground in the blended faces'.
    pub gpu_by_pass: bool,
    /// Triangles of the blended faces of the scene pass.
    pub blend_triangles: u64,
    /// Local lights of the frame's list and its reflection probes: what a
    /// lit fragment may have to walk.
    pub lights: u32,
    pub probes: u32,
    /// The frame's fragments walked the lights of their screen tile and
    /// depth only (light_tiles.rs).
    pub light_tiles: bool,
    /// The frame's blended faces dropped their invisible fragments before
    /// the lighting ([`BlendDiscard`]).
    pub blend_early_discard: bool,
    /// The frame lit each pixel of its solid faces once (shade_once.rs).
    pub shade_once: bool,
    /// Triangles of the solid faces in view and not hidden, without those
    /// drawn apart for the water or snow on them (a frame or two late), which
    /// that choice follows.
    pub solid_triangles: u64,
    /// GPU time of the depth prepasses alone (ms), both part of
    /// [`GpuElement::ShadowsDepth`]: the single-sample prepass with the
    /// occlusion culling, and with MSAA the prepass of the multisampled
    /// depth the scene pass starts from (0 otherwise).
    pub gpu_depth: Option<[f32; 2]>,
    /// GPU time of the ambient occlusion alone (ms), part of
    /// [`GpuElement::Effects`]: the Legacy pass or GTAO's.
    pub gpu_ssao: Option<f32>,
    /// GPU time of the contact shadows alone (ms), part of
    /// [`GpuElement::Effects`].
    pub gpu_contact: Option<f32>,
    /// GPU time of the ray-traced passes (ms), part of
    /// [`GpuElement::Effects`]: their depth layer, the levels' builds, the
    /// traced shadows and lights and the indirect light; None while nothing
    /// is traced (ray tracing off, or the Shadows switch off). The traced
    /// reflections are not in it (drawn later, with the scene copy).
    pub gpu_traced: Option<f32>,
    /// The [`PictureSum`] this frame was part of, and whether every frame of it
    /// so far is in: one the video memory refused is not. None without one.
    pub picture_sum: Option<(u64, bool)>,
    /// The same for the [`StrobeFrame`].
    pub strobe: Option<(u64, bool)>,
    /// The same for the [`LensPicture`].
    pub lens: Option<(u64, bool)>,
    /// This draw submitted the traced mask. Unlike `gpu_traced` this
    /// needs no timestamp and belongs to this frame.
    pub traced: bool,
    /// GPU time of the volumetric clouds' compute passes and weather map
    /// (ms), part of [`GpuElement::TerrainSky`]; None while off.
    pub gpu_clouds: Option<f32>,
    /// GPU time of the far terrain's draws (ms), part of
    /// [`GpuElement::Objects`]; None while off.
    pub gpu_far: Option<f32>,
    /// Far terrain: patches handed to the GPU, triangles of those in view
    /// (under `AURORA_PROFILE`), video memory held (bytes).
    pub far_terrain: (u32, u32, u64),
    /// GPU time of the soft sun shadows alone (ms), part of
    /// [`GpuElement::Effects`] (0 while off).
    pub gpu_soft: Option<f32>,
    /// GPU time of the bloom levels alone (ms), part of
    /// [`GpuElement::Post`] (0 while off).
    pub gpu_bloom: Option<f32>,
    /// GPU time of the automatic exposure's dispatch, then of the local
    /// exposure's (ms), part of [`GpuElement::Post`] (0 while off).
    pub gpu_exposure: Option<[f32; 2]>,
    /// GPU time of DLSS frame generation's work (ms): its copies, the
    /// generation, the interface mix and the copies for sl-ngx's
    /// presenter, after the frame's own GPU time and not in it (None in a
    /// frame without it, or without timestamps between passes)
    pub gpu_fg: Option<f32>,
    /// GPU time of the rest of [`GpuElement::Effects`] (ms): the planar
    /// reflections (with the refracted water light), the reflection probe,
    /// the scene copy (with the cut-out pass and the submerged water
    /// particles), the SSR.
    pub gpu_effects: Option<[f32; 4]>,
    /// GPU time of [`GpuElement::Weather`] in parts (ms): the shelter map,
    /// the wetness and footprints memories, the wet ground (with the snow
    /// lying), the drops and flakes with the distant layers and the debris
    /// drawn, the fog's volume, the debris' canopy map and simulation, deep
    /// snow's surface (its depth in the prepass and its colour).
    pub gpu_weather: Option<[f32; 7]>,
    /// GPU times of the probe face of the frame measured last (None in a
    /// frame that captured none): part of the probe's effect time.
    pub gpu_probe: Option<ProbeFaceTimes>,
    /// What the probe capture of the frame the GPU culling's counts come
    /// from drew (None when it drew none, or the counts are not new).
    pub probe_counts: Option<ProbeCounts>,
    /// CPU time of each step of the renderer's frame (ms), in
    /// [`RENDER_PHASES`] order; "acquire" is the wait for the swapchain.
    /// Spent on the render thread when there is one (then they are those
    /// of the frame before: its result comes back with the next hand-over).
    pub cpu_phases: [f32; RENDER_PHASES.len()],
    /// Part of each step above its thread spent off the processor (ms):
    /// waiting for a lock, or for a core. Measured with AURORA_PROFILE,
    /// where the thread's CPU time is known (thread_cpu.rs); 0 otherwise.
    pub cpu_waits: [f32; RENDER_PHASES.len()],
    /// Interface: egui shapes of the frame, the meshes tessellated from
    /// them (one draw each) and their vertices.
    pub ui_shapes: u32,
    pub ui_meshes: u32,
    pub ui_vertices: u32,
    /// Windows of the interface outside the viewer's drawn after this
    /// frame (outside.rs), and the render thread's time on them (ms),
    /// their swapchains' images and presentations included.
    pub outside_windows: u32,
    pub outside_ms: f32,
    /// Draw commands recorded (multi-draws, fullscreen and sprite draws).
    pub draw_calls: u32,
    /// Bytes of draw records and joint palettes sent to the GPU this frame.
    pub records_uploaded: u64,
    pub palettes_uploaded: u64,
    /// Bytes of the culling tables (faces, objects, joint boxes) and of the
    /// vertices deformed in place (flexible prims) sent this frame.
    pub cull_uploaded: u64,
    pub vertices_uploaded: u64,
    /// The frame was drawn by the render thread (render_thread.rs); false
    /// with AURORA_RENDER_THREAD=0.
    pub render_thread: bool,
    /// Main thread: time to build the frame packet and hand it over (ms),
    /// without the wait below.
    pub packet_ms: f32,
    /// Main thread: time waited for the render thread to finish the frame
    /// before (back-pressure, ms); also the whole wait of a frame that
    /// carries a capture.
    pub wait_render_ms: f32,
    /// Render thread: its whole time on the frame (ms), from the packet to
    /// the end of the presentation, swapchain wait included.
    pub thread_ms: f32,
    /// Render thread: time it waited for the main thread's packet (ms).
    pub thread_idle_ms: f32,
    /// From the moment the frame began reading its input to its
    /// presentation (ms; None when it was not presented). What the GPU
    /// still has to draw after `present` is not in it.
    pub input_ms: Option<f32>,
    /// The render targets could not be made: video memory is full, the
    /// frame shows the interface alone, and they are tried again.
    pub video_memory_full: bool,
    /// Ray tracing is put aside: the video memory has room for the world but
    /// not for its targets, and it is tried again (rt_aside.rs).
    pub ray_tracing_aside: bool,
    /// wgpu refused to show the window again after DLSS frame generation,
    /// try after try (renderer.rs `configure_first`): nothing more can be
    /// drawn to it, the viewer closes.
    pub window_refused: bool,
    /// Main thread: the sleep the frame pacing asks before the next frame
    /// reads its input (pacing.rs, ms).
    pub pace_ms: f32,
    /// Bytes of the frame's write journal (writes.rs).
    pub journal_bytes: u64,
    /// Video memory work the frame carried besides its passes (main thread).
    pub memory_work: MemoryWork,
    /// GPU time outside the timed passes of the frames measured since the
    /// last result (gpu_outside.rs; AURORA_PROFILE).
    pub gpu_outside: Option<crate::gpu_outside::GpuOutside>,
}

/// Video memory work a frame carried besides its passes: what can keep the
/// GPU or its driver busy where the pass timestamps do not look
/// (AURORA_PROFILE).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryWork {
    /// Bytes the upload encoder copied from the staging chunks: streamed
    /// textures and meshes (upload.rs).
    pub staged_bytes: u64,
    /// Texture bytes moved from one page to another: compaction and
    /// reductions (textures.rs).
    pub moved_bytes: u64,
    /// Texture pages that entered the table, fresh video memory this frame
    /// writes first, and their bytes.
    pub pages_new: u32,
    pub pages_new_bytes: u64,
    /// Texture pages handed to the page thread to be destroyed, and their
    /// bytes.
    pub pages_freed: u32,
    pub pages_freed_bytes: u64,
    /// The textures' bind group was made again.
    pub rebuilt: bool,
    /// Bytes of the buffers made larger this frame (geometry arena, draw
    /// records): the new buffers whole, fresh video memory.
    pub grown_bytes: u64,
    /// Bytes of the interface's own textures written (egui's fonts and
    /// images).
    pub ui_texture_bytes: u64,
}

impl MemoryWork {
    /// Sum another frame's work into this one (`rebuilt`: either did).
    pub fn add(&mut self, other: &MemoryWork) {
        self.staged_bytes += other.staged_bytes;
        self.moved_bytes += other.moved_bytes;
        self.pages_new += other.pages_new;
        self.pages_new_bytes += other.pages_new_bytes;
        self.pages_freed += other.pages_freed;
        self.pages_freed_bytes += other.pages_freed_bytes;
        self.rebuilt |= other.rebuilt;
        self.grown_bytes += other.grown_bytes;
        self.ui_texture_bytes += other.ui_texture_bytes;
    }

    /// Short text for a log line: only what the frame did.
    pub fn text(&self) -> String {
        let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
        let mut out = Vec::new();
        if self.staged_bytes > 0 {
            out.push(format!("staged {:.1} MB", mb(self.staged_bytes)));
        }
        if self.moved_bytes > 0 {
            out.push(format!("moved {:.1} MB", mb(self.moved_bytes)));
        }
        if self.pages_new > 0 {
            out.push(format!("{} new pages {:.0} MB", self.pages_new, mb(self.pages_new_bytes)));
        }
        if self.pages_freed > 0 {
            out.push(format!("{} pages freed {:.0} MB", self.pages_freed, mb(self.pages_freed_bytes)));
        }
        if self.rebuilt {
            out.push("bind group rebuilt".to_string());
        }
        if self.grown_bytes > 0 {
            out.push(format!("buffers grown {:.0} MB", mb(self.grown_bytes)));
        }
        if self.ui_texture_bytes > 0 {
            out.push(format!("interface textures {:.0} KB", self.ui_texture_bytes as f64 / 1024.0));
        }
        if out.is_empty() {
            return "nothing".to_string();
        }
        out.join(", ")
    }
}

/// Steps of the renderer's frame (`Backend::render`), in frame order
/// (AURORA_PROFILE). `poll` is the device's poll after the present, where
/// wgpu cleans up the frames the GPU finished: the texture pages emptied
/// meanwhile give their memory back to the driver there (dedicated.rs).
pub const RENDER_PHASES: [&str; 18] = [
    "acquire",
    "tessellate",
    "resources",
    "lists",
    "setup",
    "shadows",
    "prepass",
    "ssao",
    "reflections",
    "impostors",
    "scene_a",
    "scene_b",
    "post",
    "egui",
    "finish",
    "submit",
    "present",
    "poll",
];

/// What the GPU time of a frame goes to (performance panel). Each one
/// gathers the passes and draw groups that render it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuElement {
    /// Shadow cascades, depth prepass and occlusion culling.
    ShadowsDepth,
    /// SSAO, planar reflections, reflection probes, SSR.
    Effects,
    TerrainSky,
    /// Opaque and alpha-masked faces (prims, meshes, avatars), impostors.
    Objects,
    Water,
    /// Blended faces and particles.
    Transparent,
    /// Aurora Weather: the shelter map, the memories, the wet ground and
    /// the snow lying, the drops and flakes and the debris drawn, the fog's
    /// volume, the debris' canopy map and simulation
    /// (`RenderStats::gpu_weather`).
    Weather,
    /// Glow, TAA, tone mapping, SMAA.
    Post,
}

impl GpuElement {
    /// In frame order.
    pub const ALL: [GpuElement; 8] = [
        GpuElement::ShadowsDepth,
        GpuElement::Effects,
        GpuElement::TerrainSky,
        GpuElement::Objects,
        GpuElement::Water,
        GpuElement::Transparent,
        GpuElement::Weather,
        GpuElement::Post,
    ];

    /// Short key for the profile log.
    pub fn key(self) -> &'static str {
        match self {
            GpuElement::ShadowsDepth => "shadows_depth",
            GpuElement::Effects => "effects",
            GpuElement::TerrainSky => "terrain_sky",
            GpuElement::Objects => "objects",
            GpuElement::Water => "water",
            GpuElement::Transparent => "transparent",
            GpuElement::Weather => "weather",
            GpuElement::Post => "post",
        }
    }
}

#[cfg(test)]
mod tests {
    /// The renderer may put a lamp whose shadow fades in another's place
    /// (lamp_casters.rs `make_room`): its shadow map and its part come along.
    #[test]
    fn a_light_in_another_place_keeps_its_shadow_map() {
        use super::{PointLight, SpotShadow, Vec3, reorder};
        let light = |id: u32| PointLight {
            position: Vec3::ZERO,
            radius: 1.0,
            color: Vec3::ONE,
            falloff: 0.5,
            projector: None,
            source_radius: 0.0,
            source_id: id,
        };
        let mut lights = std::sync::Arc::new((0..5).map(light).collect::<Vec<_>>());
        let mut shadows = [
            Some(SpotShadow { light: 1, fade: 0.5 }),
            None,
            Some(SpotShadow { light: 4, fade: 1.0 }),
        ];
        let mut merged = std::sync::Arc::new(vec![(0, 0.25), (4, 0.5)]);
        let named = |lights: &[PointLight], shadows: &[Option<SpotShadow>], merged: &[(u32, f32)]| {
            let id = |at: u32| lights[at as usize].source_id;
            let maps: Vec<_> = shadows.iter().map(|s| s.map(|s| (id(s.light), s.fade))).collect();
            let parts: Vec<_> = merged.iter().map(|&(at, part)| (id(at), part)).collect();
            (maps, parts)
        };
        let before = named(&lights, &shadows, &merged);
        reorder(&mut lights, &mut shadows, &mut merged, &[0, 2, 4, 3, 1]);
        assert_eq!(lights.iter().map(|l| l.source_id).collect::<Vec<_>>(), [0, 2, 4, 3, 1]);
        assert_eq!(named(&lights, &shadows, &merged), before);
        assert_eq!(shadows[2].map(|s| s.light), Some(2));
    }

    #[test]
    fn blend_weather_uses_the_same_roots_as_avatar_snow_base() {
        use BlendClass::{Diffuse, Legacy, Pbr};
        use BlendMaterial::{Full, Palette, Static};
        use flags::{ALPHA_BLEND, ANCHORED, LEGACY_MAT, PBR, SKINNED};
        assert_eq!(std::mem::size_of::<BlendClass>(), 1);
        assert_eq!(std::mem::size_of::<(BlendMaterial, u32)>(), 8);
        let classify = |kind, matrix| {
            BlendMaterial::of(&DrawRecord {
                flags: [ALPHA_BLEND | kind, matrix, 0, 0],
                tex: [7, crate::textures::FLAT_NORMAL, crate::textures::WHITE, crate::textures::WHITE],
                ..Default::default()
            })
        };
        assert_eq!(classify(0, 37), Static(Diffuse));
        assert_eq!(classify(ANCHORED, PALETTE_STRIDE + 12), Palette(Diffuse, 1));
        assert_eq!(classify(SKINNED, 2 * PALETTE_STRIDE), Palette(Diffuse, 2));
        assert_eq!(classify(SKINNED | PBR, 2 * PALETTE_STRIDE), Palette(Pbr, 2));
        assert_eq!(classify(ANCHORED | LEGACY_MAT, PALETTE_STRIDE + 12), Palette(Legacy, 1));
        assert_eq!(classify(SKINNED | ANCHORED, PALETTE_STRIDE + 1), Full);
        assert_eq!(classify(ANCHORED, u32::MAX), Full);
        assert_eq!(BlendMaterial::of(&DrawRecord::default()), Full);
    }

    #[test]
    fn blend_classes_match_the_fragment_guards() {
        use BlendClass::*;
        use flags::*;
        for (kind, class) in [(0, Diffuse), (PBR, Pbr), (LEGACY_MAT, Legacy)] {
            let mut r = DrawRecord::default();
            r.flags[0] = SKINNED | ALPHA_BLEND | kind;
            r.tex[0] = 18;
            r.emissive[3] = 0.1;
            r.rez[1] = 1 << 20;
            assert_eq!(r.blend_class(), class);
            r.flags[0] |= DOUBLE_SIDED | FULLBRIGHT | TEX_ANIM | PLANAR | ANCHORED | ALPHA_MASK;
            assert_eq!(r.blend_class(), class);
            for flag in [EMISSIVE_MASK, PORTAL_EFFECT, PORTAL_CLIP, TERRAIN, ALPHA_BLEND] {
                let mut changed = r;
                changed.flags[0] ^= flag;
                assert_eq!(changed.blend_class(), Full, "{class:?}, flag {flag}");
            }
            for map in 1..=3 {
                let mut changed = r;
                changed.tex[map] = 23;
                assert_eq!(
                    changed.blend_class(),
                    if class == Diffuse { Full } else { class },
                    "{class:?}, texture {map}"
                );
            }
            r.rez[1] |= rez_mode::DEREZ;
            assert_eq!(r.blend_class(), Full);
        }
        let mut r = DrawRecord::default();
        r.flags[0] = ALPHA_BLEND | PBR | LEGACY_MAT;
        assert_eq!(r.blend_class(), Full);
        r.flags[0] = ALPHA_BLEND | PBR | TEX_ANIM | DOUBLE_SIDED | ALPHA_MASK;
        r.emissive[3] = 0.6;
        r.legacy[3] = -1.0;
        assert_eq!(r.blend_class(), Full);
        r.params[2] = 1.0;
        assert_eq!(r.blend_class(), Diffuse);
        r.tex[0] = 18;
        assert_eq!(r.blend_class(), Diffuse);
        for map in 1..=3 {
            let mut changed = r;
            changed.tex[map] = 23;
            assert_eq!(changed.blend_class(), Full);
        }
        let mut changed = r;
        changed.params[1] = 0.1;
        assert_eq!(changed.blend_class(), Full);
        changed = r;
        changed.emissive[2] = 0.1;
        assert_eq!(changed.blend_class(), Full);
        for unlit in [-0.5, f32::NAN] {
            r.legacy[3] = unlit;
            assert_eq!(r.blend_class(), Full);
        }
    }

    #[test]
    fn split_materials_are_local_to_a_complete_draw_and_a_single_packet() {
        use super::{BlendClass::*, DrawLists, RiggedBlendDepth::*};
        let mut packet = DrawLists::default();
        for order in [Write, HalfCovered, Layered, Runs, Split, Layers, Exact] {
            packet.blend_depth_mode = order;
            packet.blend_exact_held = false;
            assert_eq!(packet.split_materials(), matches!(order, Split | Layers));
            packet.blend_exact_held = true;
            assert!(!packet.split_materials());
        }
        packet.blend_materials.extend([Full, Diffuse, Diffuse, Legacy, Diffuse, Pbr]);
        assert!(packet.color_only_run(1..3));
        assert!(packet.color_only_run(4..5));
        for range in [0..3, 1..4, 2..5, 3..4, 4..6, 5..6, 4..7, 1..1] {
            assert!(!packet.color_only_run(range));
        }
        let mut other = DrawLists::default();
        other.blend_materials.push(Diffuse);
        packet.copy_from(&other);
        assert!(packet.blend_materials.is_empty());
        other.clear();
        assert!(other.blend_materials.is_empty());
    }

    #[test]
    fn a_projector_size_is_read_in_metres_edge_to_edge() {
        use super::radius_of_size;
        assert_eq!(radius_of_size(None), 0.0);
        assert_eq!(radius_of_size(Some("1")), 0.5);
        assert_eq!(radius_of_size(Some(" 0.1 ")), 0.15); // 0.3 m at least
        assert_eq!(radius_of_size(Some("9")), 1.0); // 2 m at most
        for none in ["wide", "0", "-1", "NaN", "inf"] {
            assert_eq!(radius_of_size(Some(none)), 0.0, "{none}");
        }
    }

    #[test]
    fn a_wind_frame_turns_about_the_camera_and_stays_put_as_it_moves() {
        use super::WindFrame;
        use glam::Vec2;
        let place = |c: [f32; 2], dir: Vec2, p: Vec2| {
            let dir = dir.normalize();
            Vec2::new(p.dot(dir), p.dot(dir.perp())) + Vec2::from(c)
        };
        let mut frame = WindFrame::default();
        let east = Vec2::new(1.0, 0.2);
        let p = Vec2::new(200.0, 150.0);
        let first = frame.step(Vec2::new(30.0, 40.0), east);
        // the camera walks: the pattern stays where it lies
        let walked = frame.step(Vec2::new(180.0, 120.0), east);
        assert!((place(first, east, p) - place(walked, east, p)).length() < 1e-3);
        // the wind turns a quarter round: the pattern under the camera
        // stays, one 50 m off moves 50 m · the angle, not the region's
        // corner's 220 m
        let cam = Vec2::new(180.0, 120.0);
        let north = east.perp();
        let turned = frame.step(cam, north);
        assert!((place(walked, east, cam) - place(turned, north, cam)).length() < 1e-3);
        let near = cam + Vec2::new(30.0, 40.0);
        let moved = (place(turned, north, near) - place(walked, east, near)).length();
        assert!(moved < 50.0 * std::f32::consts::SQRT_2 + 1e-3, "{moved}");
        // a camera that is not finite changes nothing
        assert_eq!(frame.step(Vec2::NAN, north), turned);
    }

    #[test]
    fn the_sand_snakes_follow_the_steady_wind_not_its_swing() {
        use super::RainLook;
        let look = |heading: [f32; 2], wind: [f32; 2]| {
            RainLook {
                heading,
                wind,
                ..RainLook::default()
            }
            .heading_angle()
        };
        let swung = glam::Vec2::from_angle(0.18).rotate(glam::Vec2::Y) * 12.0;
        // the steady way, whatever the gust's swing
        assert!((look([0.0, 1.0], swung.into()) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        // none known: the wind's own; nothing at all: along +x
        assert!((look([0.0; 2], [-3.0, 0.0]) - std::f32::consts::PI).abs() < 1e-6);
        assert_eq!(look([0.0; 2], [0.0; 2]), 0.0);
        assert_eq!(look([f32::NAN, 1.0], [0.0; 2]), 0.0);
    }

    /// The line of a long GPU wait names only what a frame did.
    #[test]
    fn memory_work_names_what_the_frame_did() {
        use super::MemoryWork;
        assert_eq!(MemoryWork::default().text(), "nothing");
        let w = MemoryWork {
            staged_bytes: 3 << 20,
            pages_new: 2,
            pages_new_bytes: 60 << 20,
            rebuilt: true,
            ..Default::default()
        };
        assert_eq!(w.text(), "staged 3.0 MB, 2 new pages 60 MB, bind group rebuilt");
        let mut sum = w;
        sum.add(&MemoryWork {
            grown_bytes: 1 << 30,
            ..Default::default()
        });
        assert_eq!(
            sum.text(),
            "staged 3.0 MB, 2 new pages 60 MB, bind group rebuilt, buffers grown 1024 MB"
        );
    }

    /// The interface says "loading" only when every set being made is in
    /// the cache: one the driver compiles is what takes the time.
    #[test]
    fn shader_work_is_compiling_as_soon_as_one_set_is_not_cached() {
        use super::ShaderWork::{self, Compiling, Loading};
        assert_eq!(ShaderWork::of([]), None);
        assert_eq!(ShaderWork::of([true]), Some(Loading));
        assert_eq!(ShaderWork::of([false]), Some(Compiling));
        assert_eq!(ShaderWork::of([true, true]), Some(Loading));
        assert_eq!(ShaderWork::of([true, false]), Some(Compiling));
        assert_eq!(ShaderWork::of([false, true]), Some(Compiling));
    }

    /// Frame generation raises Reflex Off to On and leaves the user's On or
    /// Boost; without it the choice holds, Off included.
    #[test]
    fn frame_generation_runs_reflex_at_least_on() {
        use super::DlssReflex::{Boost, Off, On};
        assert_eq!(super::DlssReflex::default(), Off);
        assert_eq!(Off.with_fg(true), On);
        assert_eq!(On.with_fg(true), On);
        assert_eq!(Boost.with_fg(true), Boost);
        for mode in [Off, On, Boost] {
            assert_eq!(mode.with_fg(false), mode);
        }
        // sl::ReflexMode's values, in the setting's order
        assert_eq!([Off, On, Boost].map(super::DlssReflex::sl_mode), [0, 1, 2]);
        assert_eq!([0, 1, 2, 3, 255].map(super::DlssReflex::from_index), [Off, On, Boost, Off, Off]);
    }

    /// `AURORA_DLSS_REFLEX` takes the numbers and the names, in any case;
    /// anything else (empty included) leaves the setting alone.
    #[test]
    fn the_reflex_override_reads_numbers_and_names() {
        use super::DlssReflex::{Boost, Off, On};
        for (v, mode) in [("0", Off), ("off", Off), ("1", On), (" On ", On), ("2", Boost), ("BOOST", Boost)] {
            assert_eq!(super::DlssReflex::parse(v), Some(mode), "{v}");
        }
        for v in ["", " ", "3", "low", "on+boost"] {
            assert_eq!(super::DlssReflex::parse(v), None, "{v}");
        }
    }

    #[test]
    fn the_normals_keep_16_bits_for_the_reflections_that_show_it() {
        use super::NormalPrecision::{Auto, High, Standard};
        assert_eq!(super::NormalPrecision::default(), Auto);
        // Automatic: with the traced reflections only
        assert!(Auto.high(true, true));
        assert!(!Auto.high(true, false));
        // the user's choice holds either way
        assert!(High.high(true, false) && High.high(true, true));
        assert!(!Standard.high(true, true) && !Standard.high(true, false));
        // without the reflections (the G-buffer of the rain alone), 8 bits
        for precision in [Auto, Standard, High] {
            assert!(!precision.high(false, true) && !precision.high(false, false), "{precision:?}");
        }
    }

    /// High is the default (the image before the qualities); each quality
    /// is cheaper than the one above.
    #[test]
    fn gi_qualities_go_down_from_high() {
        let high = super::RtTuning::default();
        assert_eq!(high.with_gi_quality(2), high);
        assert_eq!(high.with_gi_quality(9), high);
        let low = high.with_gi_quality(0);
        assert_eq!((low.gi_step, low.gi_probe_updates, low.gi_neighbours), (4, 512, 1));
        assert_eq!((low.lamps, low.probes), (high.lamps, high.probes));
        for q in 0..2 {
            let (a, b) = (super::GI_QUALITIES[q], super::GI_QUALITIES[q + 1]);
            assert!(a.0 > b.0 && a.1 < b.1 && a.2 <= b.2, "{a:?} {b:?}");
        }
        assert_eq!(super::gi_quality_named(" Medium "), Some(1));
        assert_eq!(super::gi_quality_named("low"), Some(0));
        assert_eq!(super::gi_quality_named("ultra"), None);
        assert_eq!(super::softness_named(" 2.95 "), Some(2.95));
        assert_eq!(super::softness_named("0"), Some(0.0));
        assert_eq!(super::softness_named("-1"), None);
        assert_eq!(super::softness_named("soft"), None);
        assert_eq!(super::softness_named("NaN"), None);
        assert_eq!(super::switch_named(" 1 "), Some(true));
        assert_eq!(super::switch_named("0"), Some(false));
        assert_eq!(super::switch_named("on"), None);
    }

    use super::*;

    #[test]
    fn four_skin_weights_match_independent_packing() {
        let check = |w: [f32; 4]| assert_eq!(pack_skin_weights(w), w.map(pack_skin_weight), "{w:?}");
        for step in 0..u16::MAX {
            let code = f32::from(step);
            let tie = (code + 0.5) / 65535.0;
            check([tie.next_down(), tie, tie.next_up(), code / 65535.0]);
        }
        check([1., 0., 0., 0.]);
        check([1., -0., f32::MIN_POSITIVE, 0.]);
        check([f32::from_bits(1), -0.8, 1.3, 1.]);
        check([f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -f32::NAN]);
    }

    #[test]
    fn terrain_frames_keep_direction_precision_in_the_skin_stream() {
        for x in -3..=3 {
            for y in -3..=3 {
                for z in -3..=3 {
                    let n = Vec3::new(x as f32, y as f32, z as f32);
                    if n.length_squared() == 0.0 {
                        continue;
                    }
                    let n = n.normalize();
                    let t = n.cross(if n.z.abs() > 0.9 { Vec3::X } else { Vec3::Z }).normalize();
                    let frame = pack_terrain_frame(n, t);
                    let (dn, dt) = unpack_terrain_frame(frame);
                    assert!(dn.distance(n) < 0.0002 && dt.distance(t) < 0.0002, "{n} {t} -> {dn} {dt}");
                }
            }
        }
        assert_eq!(std::mem::size_of::<SkinVertex>(), 12);
        assert_eq!(std::mem::size_of::<Vertex>(), 24);
    }

    /// Texture coordinates of a world point, None behind the near plane.
    fn projected(p: &Projector, at: Vec3) -> Option<Vec3> {
        let c = p.matrix * at.extend(1.0);
        (c.z >= 0.0).then(|| c.truncate() / c.w)
    }

    #[test]
    fn a_projector_lights_the_frustum_in_front_of_its_face() {
        // a prim 0.5 m wide and high, 0.2 m deep, pointing down
        let turn = glam::Quat::IDENTITY;
        let fov = std::f32::consts::FRAC_PI_2;
        let p = Projector::new(
            Vec3::new(10.0, 20.0, 30.0),
            turn,
            Vec3::new(0.5, 0.5, 0.2),
            15.0,
            Vec3::new(fov, 2.0, 0.3),
            7,
        );
        assert!((p.direction - Vec3::NEG_Z).length() < 1e-6);
        // the apex is behind the face: half its height at 45 degrees
        assert!((p.near - 0.25).abs() < 1e-6);
        assert!((p.origin - Vec3::new(10.0, 20.0, 30.0 - 0.1 + 0.25)).length() < 1e-5);
        assert!((p.range - (15.0 - 0.2)).abs() < 1e-5);
        assert_eq!((p.focus, p.ambiance, p.texture), (2.0, 0.3, 7));
        // on the axis: the middle of the texture
        let mid = projected(&p, Vec3::new(10.0, 20.0, 25.0)).expect("in front");
        assert!((mid.truncate() - glam::Vec2::splat(0.5)).length() < 1e-5, "{mid:?}");
        // at 45 degrees from the axis: its edges
        let depth = p.origin.z - 25.0;
        let edge = projected(&p, Vec3::new(10.0 + depth, 20.0, 25.0)).expect("in front");
        assert!((edge.x - 1.0).abs() < 1e-4 && (edge.y - 0.5).abs() < 1e-4, "{edge:?}");
        let low = projected(&p, Vec3::new(10.0, 20.0 - depth, 25.0)).expect("in front");
        assert!((low.x - 0.5).abs() < 1e-4 && low.y.abs() < 1e-4, "{low:?}");
        // beyond the edge: outside 0..1; above the prim: behind the near plane
        let out = projected(&p, Vec3::new(10.0 + 2.0 * depth, 20.0, 25.0)).expect("in front");
        assert!(out.x > 1.0);
        assert!(projected(&p, Vec3::new(10.0, 20.0, 31.0)).is_none());
    }

    #[test]
    fn a_projector_follows_its_prim() {
        // turned to point east (+X), twice as wide as high
        let turn = glam::Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        let p = Projector::new(Vec3::ZERO, turn, Vec3::new(1.0, 0.5, 0.1), 10.0, Vec3::new(1.0, 0.0, 0.0), 0);
        assert!((p.direction - Vec3::X).length() < 1e-5, "{:?}", p.direction);
        let mid = projected(&p, Vec3::new(5.0, 0.0, 0.0)).expect("in front");
        assert!((mid.truncate() - glam::Vec2::splat(0.5)).length() < 1e-4);
        assert!(projected(&p, Vec3::new(-5.0, 0.0, 0.0)).is_none());
        // the frustum is as wide as the prim's face is (aspect 2): at the
        // same angle, the height leaves it and the width does not
        let d = 5.0 - p.origin.x;
        let half = d * (0.5f32).tan();
        let high = projected(&p, Vec3::new(5.0, half * 1.5, 0.0)).expect("in front");
        let wide = projected(&p, Vec3::new(5.0, 0.0, half * 1.5)).expect("in front");
        let outside = |t: Vec3| !(0.0..=1.0).contains(&t.x) || !(0.0..=1.0).contains(&t.y);
        assert!(outside(high) != outside(wide), "{high:?} {wide:?}");
        // a null field of view stays finite
        let thin = Projector::new(Vec3::ZERO, turn, Vec3::ONE, 10.0, Vec3::ZERO, 0);
        assert!(thin.matrix.is_finite() && thin.near.is_finite());
        // the shadow map: depth 0 just past the face, 1 at the reach, and
        // the same axis as the projected texture
        let depth = |at: Vec3| {
            let c = p.shadow_matrix * at.extend(1.0);
            c.truncate() / c.w
        };
        let face = p.origin.x + p.near;
        assert!(depth(Vec3::new(face + 0.01, 0.0, 0.0)).z.abs() < 1e-3);
        assert!((depth(Vec3::new(face + 10.0, 0.0, 0.0)).z - 1.0).abs() < 1e-3);
        let mid = depth(Vec3::new(5.0, 0.0, 0.0));
        assert!(mid.x.abs() < 1e-4 && mid.y.abs() < 1e-4 && mid.z > 0.0 && mid.z < 1.0, "{mid:?}");
    }

    fn cmd(record: u32) -> DrawCmd {
        DrawCmd {
            index_count: 6,
            first_index: record * 6,
            base_vertex: 0,
            record,
            bounds: [0.0; 4],
        }
    }

    #[test]
    fn parallel_outline_lists_rebase_each_prim_onto_its_faces() {
        let mut left = OutlinePrims::default();
        let mut right = OutlinePrims::default();
        left.push(true, [1.0; 4], [cmd(1), cmd(2)]);
        right.push(false, [0.0; 4], []);
        right.push(false, [2.0; 4], [cmd(3)]);
        right.push(true, [3.0; 4], [cmd(4), cmd(5)]);
        left.append(&mut right);
        assert!(right.prims.is_empty() && right.draws.is_empty());
        assert_eq!(left.prims.len(), 3);
        for (prim, (faces, root, bounds)) in left.prims.iter().zip([
            (vec![1, 2], true, [1.0; 4]),
            (vec![3], false, [2.0; 4]),
            (vec![4, 5], true, [3.0; 4]),
        ]) {
            assert_eq!(left.draws[prim.draws.clone()].iter().map(|c| c.record).collect::<Vec<_>>(), faces);
            assert_eq!((prim.root, prim.bounds), (root, bounds));
        }
    }

    /// The lists of a frame packet: a full copy of the scene's lists, which
    /// the main thread rebuilds for the next frame while the render thread
    /// still reads the copy.
    #[test]
    fn packet_lists_are_a_copy_that_keeps_its_memory() {
        let mut scene = DrawLists {
            hud_view: Some(HudView::new([1600, 900], 0.5, -1.0, 2.0)),
            ..Default::default()
        };
        scene.hud_opaque.push(cmd(20));
        scene.hud_blend.push(cmd(21));
        scene.hud_debug_red.push(cmd(23));
        scene.hud_debug_blue.push(cmd(24));
        scene.terrain.push(cmd(1));
        scene.terrain_mask.push(cmd(27));
        scene.terrain_pbr.push(cmd(28));
        scene.creation_preview.push(cmd(25));
        scene.physics_shapes.push(cmd(26));
        scene.blend.extend([cmd(7), cmd(8), cmd(9)]);
        scene.blend_under_water.push(cmd(29));
        scene.blend_under_double_sided.push(true);
        scene.blend_glow.extend([false, true, false]);
        scene.blend_double_sided.extend([true, false, true]);
        scene.blend_weather.extend([false, true, true]);
        scene.blend_depth = 1;
        scene.blend_coverage.push(RiggedCoverage::Half);
        scene.glow.push(cmd(4));
        scene.selection_occlusion = true;
        scene.select_root.push(cmd(5));
        scene.hud_select_root.push(cmd(38));
        scene.hud_select_child.push(cmd(39));
        scene.select_outline_root.push(cmd(32));
        scene.select_outline_child.push(cmd(33));
        scene.hud_select_outline_root.push(cmd(34));
        scene.hud_select_outline_child.push(cmd(35));
        scene.select_outline_prims.push(true, [1.0; 4], [cmd(36)]);
        scene.hud_select_outline_prims.push(false, [2.0; 4], [cmd(37)]);
        let caster = |record| ShadowCaster {
            cmd: cmd(record),
            center: Vec3::ONE,
            radius: 2.0,
            alpha: true,
            two_sided: false,
        };
        scene.probe.push(caster(40));
        scene.probe_blend.push(caster(41));
        scene.select_faces.push(cmd(6));
        scene.hud_select_faces.push(cmd(22));
        scene.select_pattern.push(cmd(30));
        scene.hud_select_pattern.push(cmd(31));
        scene.particles.push(ParticleInstance::default());
        scene.impostor_sprites.push(ImpostorSprite {
            center: [1.0, 2.0, 3.0],
            tile: 3,
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            record: 38,
        });
        scene.impostor_captures.push(ImpostorCapture {
            tile: 3,
            eye: Vec3::ZERO,
            view: Mat4::IDENTITY,
            half: 1.0,
            depth: 4.0,
            opaque: vec![cmd(11)],
            blend: vec![cmd(12)],
        });
        scene.gpu = Some(crate::gpu_cull::GpuCullView {
            first_person: None,
            planes: [Vec4::ZERO; 6],
            eye: Vec3::ONE,
            draw_distance: 128.0,
            edge: [0.0; 2],
            shadow_distance: 64.0,
            reflection_distance: 128.0,
            pixel_scale: 900.0,
            shadows: true,
            reflections: false,
        });
        // a packet buffer coming back from an earlier, larger frame
        let mut packet = DrawLists::default();
        packet.blend.extend((0..64).map(cmd));
        packet.opaque.push(cmd(99));
        let (blend_memory, blend_room) = (packet.blend.as_ptr(), packet.blend.capacity());
        packet.copy_from(&scene);
        assert_eq!(packet.total(), scene.total());
        assert_eq!(packet.hud_view.map(HudView::matrix), scene.hud_view.map(HudView::matrix));
        assert_eq!(packet.hud_opaque[0].record, 20);
        assert_eq!(packet.hud_blend[0].record, 21);
        assert_eq!(packet.hud_debug_red[0].record, 23);
        assert_eq!(packet.hud_debug_blue[0].record, 24);
        assert_eq!(packet.creation_preview[0].record, 25);
        assert_eq!(packet.physics_shapes[0].record, 26);
        assert_eq!(packet.blend.iter().map(|c| c.record).collect::<Vec<_>>(), [7, 8, 9]);
        assert_eq!(packet.blend_under_water.iter().map(|c| c.record).collect::<Vec<_>>(), [29]);
        assert_eq!(packet.blend_under_double_sided, [true]);
        assert_eq!(packet.blend_glow, [false, true, false]);
        assert_eq!(packet.blend_double_sided, [true, false, true]);
        assert_eq!(packet.blend_weather, [false, true, true]);
        assert_eq!(packet.blend_depth, 1);
        assert_eq!(packet.blend_coverage, [RiggedCoverage::Half]);
        assert_eq!((packet.terrain.len(), packet.glow.len(), packet.select_root.len()), (1, 1, 1));
        assert!(packet.selection_occlusion);
        assert_eq!((packet.hud_select_root[0].record, packet.hud_select_child[0].record), (38, 39));
        assert_eq!(packet.terrain_mask[0].record, 27);
        assert_eq!(packet.terrain_pbr[0].record, 28);
        assert_eq!((packet.probe[0].cmd.record, packet.probe_blend[0].cmd.record), (40, 41));
        assert_eq!(packet.select_faces[0].record, 6);
        assert_eq!(packet.select_outline_root[0].record, 32);
        assert_eq!(packet.select_outline_child[0].record, 33);
        assert_eq!(packet.hud_select_outline_root[0].record, 34);
        assert_eq!(packet.hud_select_outline_child[0].record, 35);
        assert!(packet.select_outline_prims.prims[0].root);
        assert_eq!(packet.select_outline_prims.draws[0].record, 36);
        assert!(!packet.hud_select_outline_prims.prims[0].root);
        assert_eq!(packet.hud_select_outline_prims.draws[0].record, 37);
        assert_eq!(packet.hud_select_faces[0].record, 22);
        assert_eq!(packet.select_pattern[0].record, 30);
        assert_eq!(packet.hud_select_pattern[0].record, 31);
        assert_eq!((packet.particles.len(), packet.impostor_sprites.len()), (1, 1));
        assert_eq!(packet.impostor_sprites[0].record, 38);
        assert_eq!(packet.impostor_captures[0].blend[0].record, 12);
        assert_eq!(packet.gpu.map(|g| g.draw_distance), Some(128.0));
        // what the earlier frame held is gone, its memory is reused
        assert!(packet.opaque.is_empty());
        assert_eq!((packet.blend.as_ptr(), packet.blend.capacity()), (blend_memory, blend_room));
        scene.clear_object_highlights();
        assert!(scene.select_root.is_empty() && scene.hud_select_child.is_empty());
        assert!(scene.select_outline_prims.prims.is_empty() && scene.hud_select_outline_prims.prims.is_empty());
        assert_eq!(scene.hud_opaque[0].record, 20, "a photo may include HUD attachments");
        assert_eq!(scene.select_faces[0].record, 6, "other photo tool masks are independent");
        // the scene builds the next frame: the packet does not follow
        scene.clear();
        scene.blend.push(cmd(1));
        assert_eq!(packet.blend.len(), 3);
        assert!(scene.hud_view.is_none());
        assert!(scene.blend_under_water.is_empty());
        assert!(scene.blend_under_double_sided.is_empty());
        assert!(scene.hud_opaque.is_empty());
        assert!(scene.hud_debug_red.is_empty());
        assert!(scene.creation_preview.is_empty());
        assert!(scene.physics_shapes.is_empty());
        assert_eq!(packet.physics_shapes[0].record, 26);
        assert_eq!(packet.creation_preview[0].record, 25);
        assert!(scene.hud_debug_blue.is_empty());
        assert!(scene.select_faces.is_empty());
        assert!(!scene.selection_occlusion && scene.hud_select_root.is_empty() && scene.hud_select_child.is_empty());
        assert!(scene.select_outline_root.is_empty() && scene.select_outline_child.is_empty());
        assert!(scene.hud_select_outline_root.is_empty() && scene.hud_select_outline_child.is_empty());
        assert!(scene.select_outline_prims.prims.is_empty() && scene.select_outline_prims.draws.is_empty());
        assert!(scene.hud_select_outline_prims.prims.is_empty() && scene.hud_select_outline_prims.draws.is_empty());
        assert!(scene.hud_select_faces.is_empty());
        assert!(scene.select_pattern.is_empty());
        assert!(scene.hud_select_pattern.is_empty());
        assert!(packet.hud_view.is_some());
        assert_eq!(packet.hud_opaque[0].record, 20);
        assert!(packet.gpu.is_some());
        packet.copy_from(&scene);
        assert!(
            packet.physics_shapes.is_empty(),
            "Disabling physics display clears reused frame packets"
        );
        assert!(
            packet.creation_preview.is_empty(),
            "A reused packet must not retain a hidden creation hologram"
        );
    }

    /// `DrawRecord` must match the WGSL struct (std430: 4 × 4 floats for the
    /// matrix, then one 16-byte vector per field).
    #[test]
    fn draw_record_layout_matches_wgsl() {
        assert_eq!(std::mem::size_of::<DrawRecord>(), 64 + 16 * 16);
        assert_eq!(std::mem::offset_of!(DrawRecord, anim), 64 + 10 * 16);
        assert_eq!(std::mem::offset_of!(DrawRecord, anim_xf), 64 + 11 * 16);
        assert_eq!(std::mem::offset_of!(DrawRecord, rez), 64 + 12 * 16);
        assert_eq!(std::mem::offset_of!(DrawRecord, portal_clip), 64 + 13 * 16);
        assert_eq!(std::mem::offset_of!(DrawRecord, identity), 64 + 14 * 16);
        assert_eq!(std::mem::offset_of!(DrawRecord, hair), 64 + 15 * 16);
        let wgsl = crate::common_wgsl();
        let start = wgsl.find("struct DrawRecord {").expect("DrawRecord in common.wgsl");
        let body = &wgsl[start..start + wgsl[start..].find("};").expect("end of DrawRecord")];
        let fields: Vec<&str> = body
            .lines()
            .skip(1)
            .filter_map(|l| l.trim().split(':').next())
            .filter(|n| !n.is_empty())
            .collect();
        assert_eq!(
            fields,
            [
                "model",
                "base_color",
                "emissive",
                "uv_st",
                "params",
                "tex",
                "flags",
                "mat_uv",
                "spec_uv",
                "legacy",
                "spec_color",
                "anim",
                "anim_xf",
                "rez",
                "portal_clip",
                "identity",
                "hair"
            ]
        );
    }

    /// The OIT tie-break depends on the object's id and the face's index
    /// only: the same value whenever they are the same, another one when
    /// either differs, nothing else in it (no slot, no offset, no order).
    #[test]
    fn oit_tie_depends_on_the_id_and_the_face_only() {
        let a = [0x11; 16];
        let b = [0x22; 16];
        assert_eq!(oit_tie(a, 3), oit_tie(a, 3));
        assert_ne!(oit_tie(a, 3), oit_tie(a, 4));
        assert_ne!(oit_tie(a, 3), oit_tie(b, 3));
        // the shader keeps 24 bits: distinct there too for these
        let low = |v: u32| v & 0xff_ffff;
        assert_ne!(low(oit_tie(a, 3)), low(oit_tie(a, 4)));
        assert_ne!(low(oit_tie(a, 3)), low(oit_tie(b, 3)));
        // a face of a system avatar part: its own namespace of indices
        assert_ne!(low(oit_tie(a, 0)), low(oit_tie(a, 0x8000)));
    }

    #[test]
    fn portal_clipping_keeps_the_default_record_disabled_and_survives_frame_handoff() {
        let record = DrawRecord::default();
        assert_eq!(record.portal_clip, [0.0; 4]);
        assert_eq!(record.flags[0] & flags::PORTAL_CLIP, 0);
        assert!(crate::common_wgsl().contains(&format!("const FLAG_PORTAL_CLIP: u32 = {}u;", flags::PORTAL_CLIP)));
        let source = DrawLists {
            portal_clipping: true,
            ..Default::default()
        };
        let mut destination = DrawLists::default();
        destination.copy_from(&source);
        assert!(destination.portal_clipping);
        destination.clear();
        assert!(!destination.portal_clipping);
    }

    #[test]
    fn the_exact_order_given_sorted_is_said_to_the_frame() {
        let source = DrawLists {
            blend_exact_held: true,
            ..Default::default()
        };
        let mut destination = DrawLists::default();
        destination.copy_from(&source);
        assert!(destination.blend_exact_held);
        destination.clear();
        assert!(!destination.blend_exact_held);
    }

    /// The order of the blended faces and its precision reach the frame
    /// that draws them; a cleared list is back to the defaults.
    #[test]
    fn the_order_of_the_blended_faces_survives_frame_handoff() {
        let source = DrawLists {
            blend_depth_mode: RiggedBlendDepth::Exact,
            blend_precision: BlendPrecision::Balanced,
            ..Default::default()
        };
        let mut destination = DrawLists::default();
        destination.copy_from(&source);
        assert_eq!(destination.blend_depth_mode, RiggedBlendDepth::Exact);
        assert_eq!(destination.blend_precision, BlendPrecision::Balanced);
        assert_eq!(destination.blend_precision.faint(), 32);
        destination.clear();
        assert_eq!(destination.blend_depth_mode, RiggedBlendDepth::default());
        assert_eq!(destination.blend_precision, BlendPrecision::Full);
        let blocked = DrawLists {
            blend_depth_mode: RiggedBlendDepth::Layers,
            blend_exact_blocked: true,
            ..Default::default()
        };
        destination.copy_from(&blocked);
        assert!(destination.blend_exact_blocked);
        destination.clear();
        assert!(!destination.blend_exact_blocked);
    }

    #[test]
    fn portal_aperture_keeps_geometry_outside_the_oval_for_both_sides_and_rotated_centers() {
        let wgsl = crate::common_wgsl();
        assert!(wgsl.contains(&format!("const PORTAL_HALF_WIDTH: f32 = {PORTAL_HALF_WIDTH:.1};")));
        assert!(wgsl.contains(&format!("const PORTAL_HALF_HEIGHT: f32 = {PORTAL_HALF_HEIGHT:.1};")));
        assert!(wgsl.contains(&format!("const PORTAL_SURFACE_SCALE: f32 = {PORTAL_SURFACE_SCALE:.2};")));
        assert!(wgsl.contains(&format!("const FLAG_PORTAL_EFFECT: u32 = {}u;", flags::PORTAL_EFFECT)));
        for center in [Vec3::ZERO, Vec3::new(214.0, 185.0, 60.0)] {
            for step in 0..32 {
                let angle = step as f32 * std::f32::consts::TAU / 32.0;
                let normal = Vec3::new(angle.cos(), angle.sin(), 0.0);
                let across = Vec3::new(-normal.y, normal.x, 0.0);
                for side in [-1.0, 1.0] {
                    let clip = PortalClip::new(center, normal * side).unwrap();
                    assert!(clip.normal().dot(normal * side) > 0.999999);
                    let front = center + normal * side * 0.2;
                    let back = center - normal * side * 0.2;
                    assert!(clip.keeps_point(front));
                    assert!(!clip.keeps_point(back));
                    assert!(!clip.keeps_point(back + across * (PORTAL_HALF_WIDTH * 0.99)));
                    assert!(clip.keeps_point(back + across * (PORTAL_HALF_WIDTH * 1.01)));
                    assert!(clip.keeps_point(back + Vec3::Z * (PORTAL_HALF_HEIGHT * 1.01)));
                    assert!(!clip.keeps_point(back + across * 0.5 + Vec3::Z * 0.5));
                    // Inside the bounding rectangle, outside the ellipse.
                    assert!(clip.keeps_point(back + across * 0.8 + Vec3::Z * (PORTAL_HALF_HEIGHT * 0.8)));
                }
            }
        }
        assert_eq!(PortalClip::new(Vec3::NAN, Vec3::X), None);
        assert_eq!(PortalClip::new(Vec3::ZERO, Vec3::ZERO), None);
        assert_eq!(PortalClip::new(Vec3::ZERO, Vec3::Z), None);
        assert_eq!(PortalClip::new(Vec3::ZERO, Vec3::X).unwrap().data, [0.0; 4]);
    }

    #[test]
    fn anchored_flag_matches_wgsl_and_spares_skinned_records() {
        let wgsl = crate::common_wgsl();
        assert!(wgsl.contains(&format!("const FLAG_ANCHORED: u32 = {}u;", flags::ANCHORED)));
        assert!(wgsl.contains(&format!("const FLAG_SKINNED: u32 = {}u;", flags::SKINNED)));
        assert!(wgsl.contains(&format!("const FLAG_LIP_SYNC: u32 = {}u;", flags::LIP_SYNC)));
        let mut record = DrawRecord::default();
        assert_eq!(record.anchor(), None);
        record.set_anchor(Some(371));
        assert_eq!(record.anchor(), Some(371));
        record.set_hud_zoom(2.0);
        assert_eq!(record.anchor(), Some(371));
        record.set_anchor(None);
        assert_eq!((record.anchor(), record.flags[1]), (None, 0));
        // a skinned record keeps its palette base: its anchor is its
        // skeleton's
        assert!(wgsl.contains(&format!("const SKELETON_ANCHOR: u32 = {SKELETON_ANCHOR}u;")));
        assert!(wgsl.contains(&format!("const LIVE_MORPH_WEIGHTS: u32 = {LIVE_MORPH_WEIGHTS}u;")));
        // the snow block's place and size, as the shaders read it
        assert!(wgsl.contains(&format!("const AVATAR_SNOW: u32 = {AVATAR_SNOW}u;")));
        assert!(wgsl.contains(&format!("const AVATAR_SNOW_REGIONS: u32 = {AVATAR_SNOW_REGIONS}u;")));
        assert!(wgsl.contains(&format!("const AVATAR_WATER: u32 = {AVATAR_WATER}u;")));
        assert!(wgsl.contains(&format!("const PALETTE_STRIDE: u32 = {PALETTE_STRIDE}u;")));
        for source in [wgsl, include_str!("shaders/rt_common.wgsl")] {
            assert!(source.contains(&format!("const AVATAR_FINGER_CONTACTS: u32 = {AVATAR_FINGER_CONTACTS}u;")));
            assert!(source.contains(&format!("const PALETTE_STRIDE: u32 = {PALETTE_STRIDE}u;")));
        }
        let lower = include_str!("shaders/lower_motion.wgsl");
        assert!(lower.contains(&format!("const LOWER_MOTION_SLOT: u32 = {}u;", AVATAR_SOFT_MATRICES - 1)));
        assert!(crate::common_shader().contains(lower));
        assert!(wgsl.contains(&format!("const AVATAR_SOFT_DEFORM: u32 = {AVATAR_SOFT_DEFORM}u;")));
        assert!(wgsl.contains(&format!("const AVATAR_SOFT_MARK: f32 = {AVATAR_SOFT_MARK:.1};")));
        assert!(wgsl.contains(&format!("const AVATAR_HAIR_PHYSICS: u32 = {AVATAR_HAIR_PHYSICS}u;")));
        assert!(wgsl.contains(&format!("const AVATAR_HAIR_MARK: f32 = {AVATAR_HAIR_MARK:.1};")));
        let rt_common = include_str!("shaders/rt_common.wgsl");
        assert!(rt_common.contains(&format!("const AVATAR_SOFT_DEFORM: u32 = {AVATAR_SOFT_DEFORM}u;")));
        assert!(rt_common.contains(&format!("const AVATAR_SOFT_MARK: f32 = {AVATAR_SOFT_MARK:.1};")));
        assert!(rt_common.contains(&format!("const AVATAR_HAIR_PHYSICS: u32 = {AVATAR_HAIR_PHYSICS}u;")));
        assert!(rt_common.contains(&format!("const AVATAR_HAIR_MARK: f32 = {AVATAR_HAIR_MARK:.1};")));
        assert!(rt_common.contains(&format!("const PALETTE_STRIDE: u32 = {PALETTE_STRIDE}u;")));
        let mut skinned = DrawRecord {
            flags: [flags::SKINNED, 208, 7, 0],
            ..Default::default()
        };
        assert_eq!(skinned.anchor(), None);
        skinned.set_anchor(Some(208 + SKELETON_ANCHOR));
        assert_eq!(skinned.flags, [flags::SKINNED | flags::ANCHORED, 208, 7, 0]);
        assert_eq!(skinned.anchor(), Some(208 + SKELETON_ANCHOR));
        skinned.set_anchor(None);
        assert_eq!(skinned.flags, [flags::SKINNED, 208, 7, 0]);
    }

    #[test]
    fn hud_zoom_keeps_material_skin_and_animation_flags() {
        let mut record = DrawRecord {
            flags: [0x0fff, 42, 128, 0x123456],
            ..Default::default()
        };
        for zoom in [0.1, 0.5, 1.61051, 8.0] {
            record.set_hud_zoom(zoom);
            assert_eq!(record.flags[0] & 0xffff, 0x0fff);
            assert_eq!(&record.flags[1..], &[42, 128, 0x123456]);
            let decoded = (record.flags[0] >> 16) as f32 / 4096.0;
            assert!((decoded - zoom).abs() <= 1.0 / 8192.0);
        }
        record.set_hud_zoom(1.0);
        assert_eq!(record.flags[0], 0x0fff);
    }

    #[test]
    fn world_blend_pick_survives_zoom_packing_without_changing_texture_animation() {
        let animation = 1 | (7 << 8) | (15 << 16);
        let mut record = DrawRecord {
            flags: [flags::PLANAR | flags::TEX_ANIM, 42, 128, animation | flags::OBJECT_MASK_PICK],
            ..Default::default()
        };
        record.set_world_blend_pick(true);
        for zoom in [1.0, 0.1, 2.0, 8.0] {
            record.set_hud_zoom(zoom);
            assert_ne!(record.flags[3] & flags::WORLD_BLEND_PICK, 0);
            assert_ne!(record.flags[3] & flags::OBJECT_MASK_PICK, 0);
            assert_eq!(record.flags[3] & 0x00ff_ffff, animation);
            assert_eq!(record.flags[0] & 0xffff, flags::PLANAR | flags::TEX_ANIM);
        }
        record.set_world_blend_pick(false);
        assert_eq!(record.flags[3], animation | flags::OBJECT_MASK_PICK);
    }

    #[test]
    fn layer_rank_keeps_texture_animation_and_pick_bits() {
        let animation = 1 | (7 << 8) | (15 << 16);
        let mut record = DrawRecord {
            flags: [flags::SKINNED, 42, 128, animation | flags::OBJECT_MASK_PICK],
            ..Default::default()
        };
        record.set_world_blend_pick(true);
        for rank in 0..=flags::LAYER_RANK_MAX {
            record.set_layer_rank(rank);
            assert_eq!((record.flags[3] >> flags::LAYER_RANK_SHIFT) & flags::LAYER_RANK_MAX, rank);
            assert_eq!(record.flags[3] & 0x00ff_ffff, animation);
            assert_ne!(record.flags[3] & flags::OBJECT_MASK_PICK, 0);
            assert_ne!(record.flags[3] & flags::WORLD_BLEND_PICK, 0);
        }
        record.set_layer_rank(99);
        assert_eq!(
            (record.flags[3] >> flags::LAYER_RANK_SHIFT) & flags::LAYER_RANK_MAX,
            flags::LAYER_RANK_MAX
        );
        record.set_layer_rank(0);
        assert_eq!(record.flags[3], animation | flags::OBJECT_MASK_PICK | flags::WORLD_BLEND_PICK);
    }

    /// The shaders read the rank with the same bits, in the same flags word.
    #[test]
    fn layer_rank_bits_match_wgsl() {
        let wgsl = crate::common_wgsl();
        assert!(wgsl.contains(&format!("const LAYER_RANK_SHIFT: u32 = {}u;", flags::LAYER_RANK_SHIFT)));
        assert!(wgsl.contains(&format!("const LAYER_RANK_MAX: u32 = {}u;", flags::LAYER_RANK_MAX)));
        let mask = flags::LAYER_RANK_MAX << flags::LAYER_RANK_SHIFT;
        assert_eq!(mask & 0x00ff_ffff, 0, "clear of the texture animation");
        assert_eq!(
            mask & (flags::OBJECT_MASK_PICK | flags::WORLD_BLEND_PICK),
            0,
            "clear of the pick bits"
        );
        let object = crate::object_wgsl();
        assert!(object.contains("(rec.flags.w >> LAYER_RANK_SHIFT) & LAYER_RANK_MAX"));
        // every eye view of a face goes through eye_clip, or the prepass and
        // the scene pass would disagree on a ranked face's depth (the terrain
        // too: the prepass draws it with vs_depth)
        for src in [object, crate::env_wgsl()] {
            assert!(!src.contains("out.clip = frame.eye_view_proj * ep;"));
        }
    }

    /// The two marks stand apart, and the shader reads the same bit.
    #[test]
    fn a_records_marks_are_kept_apart() {
        let wgsl = crate::common_wgsl();
        assert!(wgsl.contains(&format!("const OWN_NORMALS_MARK: u32 = {}u;", DrawRecord::OWN_NORMALS)));
        let mut record = DrawRecord::default();
        for (foliage, own) in [(true, false), (true, true), (false, true), (false, false)] {
            record.set_foliage(foliage);
            record.set_own_normals(own);
            assert_eq!(record.foliage(), foliage);
            assert_eq!(record.identity[2] & DrawRecord::OWN_NORMALS != 0, own);
            assert_eq!(record.identity[2] & !DrawRecord::MARKS, 0);
        }
    }

    #[test]
    fn draw_record_control_flags_do_not_overlap() {
        assert_eq!(flags::STUDIO_STAGE & flags::OBJECT_MASK_PICK, 0);
        assert_eq!(flags::STUDIO_STAGE & flags::WORLD_BLEND_PICK, 0);
        assert_eq!(flags::OBJECT_MASK_PICK & flags::WORLD_BLEND_PICK, 0);
        assert_eq!(flags::STUDIO_STAGE & (flags::LAYER_RANK_MAX << flags::LAYER_RANK_SHIFT), 0);
        let others = flags::STUDIO_STAGE
            | flags::OBJECT_MASK_PICK
            | flags::WORLD_BLEND_PICK
            | (flags::LAYER_RANK_MAX << flags::LAYER_RANK_SHIFT)
            | 0x00ff_ffff;
        assert_eq!(flags::PICK_IGNORES_ALPHA & others, 0);
        assert_eq!(flags::IGNORE_OBJECT_PICK & (others | flags::PICK_IGNORES_ALPHA), 0);
        let common = crate::common_wgsl();
        assert!(common.contains(&format!("const FLAG_IGNORE_OBJECT_PICK: u32 = {}u;", flags::IGNORE_OBJECT_PICK)));
    }

    /// The visible-surface pick reads the bit with the same value, in the
    /// same flags word, instead of the emissive mask flag.
    #[test]
    fn pick_ignores_alpha_bit_matches_wgsl() {
        let common = crate::common_wgsl();
        assert!(common.contains(&format!("const FLAG_PICK_IGNORES_ALPHA: u32 = {}u;", flags::PICK_IGNORES_ALPHA)));
        let object = crate::object_wgsl();
        let start = object.find("fn fs_pick_visible(").expect("fs_pick_visible");
        let body = &object[start..start + object[start..].find("\n}").expect("end")];
        assert!(body.contains("(rec.flags.w & FLAG_PICK_IGNORES_ALPHA) == 0u"));
        assert!(!body.contains("FLAG_EMISSIVE_MASK"));
    }

    /// A change of level of detail keeps its mode in the two low bits and
    /// its start, to 4 ms, above them; none is 0.
    #[test]
    fn a_lod_fade_value_holds_its_mode_and_start() {
        assert_eq!(lod_fade_value(0, 1234), 0);
        let fade_in = lod_fade_value(DrawRecord::LOD_FADE_IN, 1237);
        assert_eq!((fade_in & 3, fade_in & !3), (DrawRecord::LOD_FADE_IN, 1236));
        let fade_out = lod_fade_value(DrawRecord::LOD_FADE_OUT, u32::MAX);
        assert_eq!((fade_out & 3, fade_out & !3), (DrawRecord::LOD_FADE_OUT, !3));
        // (a start that wraps to 0 still marks the record)
        assert_ne!(lod_fade_value(DrawRecord::LOD_FADE_IN, 0), 0);
        let mut rec = DrawRecord::default();
        assert_eq!(rec.lod_fade(), 0);
        rec.identity[3] = fade_in;
        assert_eq!(rec.lod_fade(), fade_in);
    }

    /// The shader fades for the same time, with the modes of the records,
    /// in every masked pass the GPU lists draw a fading face with, and
    /// reads the temporal anti-aliasing bit the renderer writes.
    #[test]
    fn the_shader_fades_like_the_records() {
        let common = crate::common_wgsl().replace("\r\n", "\n");
        let temporal = crate::renderer::FEATURE_TEMPORAL_AA;
        assert!(common.contains(&format!("const FEATURE_TEMPORAL_AA: u32 = {temporal}u;")));
        let object = crate::object_wgsl().replace("\r\n", "\n");
        assert!(object.contains(&format!("const LOD_FADE_MS: f32 = {LOD_FADE_MS}.0;")));
        assert!(object.contains(&format!("return select((d < t), (d >= t), mode == {}u);", DrawRecord::LOD_FADE_IN)));
        assert_eq!(DrawRecord::LOD_FADE_OUT, 2);
        let body = |name: &str| {
            let start = object.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("{name}"));
            object[start..start + object[start..].find("\n}").expect("end")].to_string()
        };
        for name in ["fs_depth_mask", "fs_depth_mask_normal", "fs_mask", "fs_mask_g", "fs_reflect"] {
            assert!(body(name).contains("lod_fade_clip(rec, in.clip.xy);"), "{name}");
        }
        assert!(body("fs_shadow").contains("lod_fade_hides(rec, in.clip.xy, shadow_params.anim_clock.x, false)"));
        // an opaque face drawn masked for its fade ignores its texture alpha
        assert!(body("mask_color").contains("cutoff <= 0.0 || lod_fade_opaque(rec)"));
        assert!(body("prepass_mask_alpha").contains("if (lod_fade_opaque(rec)) { return 1.0; }"));
        // the glow of both levels, each over its own pixels; a blended face's
        // shows at once, as its colour
        let glow = body("glow_amount");
        let fade = glow
            .find("if ((rec.flags.x & FLAG_ALPHA_BLEND) == 0u) {\n        lod_fade_clip(rec, in.clip.xy);")
            .expect("glow_amount fades a level's glow, blended faces left out");
        assert!(fade < glow.find("let base = sample_tex(").expect("the glow's texel"));
    }

    /// The flags the shaders test in `frame.light_mode.z` (read through
    /// `frame_light_mode_z()`, common.wgsl), by name, with their value. The
    /// low byte is a number, not a flag: left out.
    fn light_mode_flags(sources: &[&str]) -> Vec<(String, u32)> {
        const READ: &str = "light_mode_z() & ";
        let mut names: Vec<&str> = Vec::new();
        for src in sources {
            for (at, _) in src.match_indices(READ) {
                let rest = &src[at + READ.len()..];
                let end = rest
                    .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                    .unwrap_or(rest.len());
                let name = &rest[..end];
                if name.starts_with(|c: char| c.is_ascii_uppercase()) && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
            .into_iter()
            .map(|name| {
                let declared = format!("const {name}: u32 = 0x");
                let value = sources.iter().find_map(|src| {
                    let rest = &src[src.find(&declared)? + declared.len()..];
                    u32::from_str_radix(&rest[..rest.find('u')?], 16).ok()
                });
                (
                    name.to_owned(),
                    value.unwrap_or_else(|| panic!("{name} is declared in hexadecimal")),
                )
            })
            .collect()
    }

    /// The pairs of `flags` that have a bit in common.
    fn sharing_a_bit(flags: &[(String, u32)]) -> Vec<(&str, &str)> {
        let mut pairs = Vec::new();
        for (k, (a, bits)) in flags.iter().enumerate() {
            for (b, other) in &flags[k + 1..] {
                if bits & other != 0 {
                    pairs.push((a.as_str(), b.as_str()));
                }
            }
        }
        pairs
    }

    /// Each flag of `frame.light_mode.z` has a bit of its own. Two changes
    /// that each take the next free one merge without a conflict, and each
    /// option then turns the other on.
    #[test]
    fn the_flags_of_the_light_mode_word_share_no_bit() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shaders");
        let sources: Vec<String> = std::fs::read_dir(&dir)
            .expect("the shaders' folder")
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|e| e == "wgsl"))
            .map(|path| std::fs::read_to_string(&path).expect("a shader's source"))
            .collect();
        let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
        let flags = light_mode_flags(&sources);
        assert!(flags.len() >= 16, "the flags are found: {flags:?}");
        for (name, bits) in &flags {
            assert_eq!(bits.count_ones(), 1, "{name} is one bit");
            assert!(*bits > 0xff, "{name} is clear of the view's number");
        }
        assert_eq!(sharing_a_bit(&flags), []);
        // the traced lights' count, a number in the word's top bits, takes
        // none of theirs either (common.wgsl `light_cast`)
        let common = crate::common_wgsl();
        let number = |name: &str| -> u32 {
            let declared = format!("const {name}: u32 = ");
            let rest = &common[common.find(&declared).expect(name) + declared.len()..];
            let digits = rest[..rest.find('u').expect(name)].trim_start_matches("0x");
            u32::from_str_radix(digits, if rest.starts_with("0x") { 16 } else { 10 }).expect(name)
        };
        let count = number("TRACED_LIGHTS_BITS") << number("TRACED_LIGHTS_SHIFT");
        assert!(number("TRACED_LIGHTS_BITS") + 1 >= 64, "the 64 lamps of High fit");
        for (name, bits) in &flags {
            assert_eq!(bits & count, 0, "{name} is clear of the traced lights' count");
        }

        let clash = "const A: u32 = 0x800000u;\nconst B: u32 = 0x800000u;\nconst C: u32 = 0x400u;\n\
                     if ((frame_light_mode_z() & A) != 0u && (frame_light_mode_z() & 0xffu) == 1u) {}\n\
                     if ((frame_light_mode_z() & B) != 0u || (frame_light_mode_z() & C) != 0u) {}";
        assert_eq!(sharing_a_bit(&light_mode_flags(&[clash])), [("A", "B")]);
    }
}
