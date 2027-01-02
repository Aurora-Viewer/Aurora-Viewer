// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   llcharacter/llhandmotion.cpp, llcharacter/llhandmotion.h,
//   llmath/llvolume.cpp, llmath/llvolume.h, llmath/llvolumemgr.cpp,
//   llmath/v4color.cpp, llprimitive/llmaterial.cpp, llprimitive/llmaterial.h,
//   llprimitive/llprimitive.h, llprimitive/material_codes.h,
//   llrender/llglstates.h,
//   newview/app_settings/shaders/class3/deferred/materialF.glsl,
//   newview/llagent.cpp, newview/llagent.h, newview/lldrawable.cpp,
//   newview/lldrawable.h, newview/lldrawpool.h, newview/lldrawpoolalpha.cpp,
//   newview/lldrawpoolalpha.h, newview/lldrawpoolavatar.cpp,
//   newview/lldrawpoolavatar.h, newview/lldrawpooltree.cpp,
//   newview/lldrawpooltree.h, newview/llface.cpp, newview/llface.h,
//   newview/llhudeffectlookat.cpp, newview/llhudeffectlookat.h,
//   newview/llspatialpartition.cpp, newview/llviewercamera.cpp,
//   newview/llviewercamera.h, newview/llviewerdisplay.cpp,
//   newview/llviewerjointattachment.cpp, newview/llviewerjointattachment.h,
//   newview/llviewermenu.cpp, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llviewerobjectlist.cpp,
//   newview/llviewerobjectlist.h, newview/llviewertexture.cpp,
//   newview/llviewertexturelist.cpp, newview/llviewertexturelist.h,
//   newview/llvlcomposition.cpp, newview/llvoavatar.cpp, newview/llvoavatar.h,
//   newview/llvoavatarself.cpp, newview/llvoavatarself.h,
//   newview/llvosurfacepatch.cpp, newview/llvovolume.cpp,
//   newview/llvovolume.h, newview/llworld.cpp, newview/llworld.h,
//   newview/pipeline.cpp
//     Copyright (C) 2010-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (SL:KB, Catznip texture toggle)
//   newview/character/avatar_lad.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] llappearance/llavatarappearance.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llfetchedgltfmaterial.cpp
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llfetchedgltfmaterial.cpp
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/llfetchedgltfmaterial.cpp
//     Copyright (C) 2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! GPU scene synchronisation: geometry cache, per-face draw records,
//! texture/mesh/material streaming, culling and draw-list building.

pub mod anchors;
pub mod anim;
mod anim_box;
pub mod animesh;
pub mod animesh_report;
pub mod appendage_physics;
mod arrival_share;
mod auto_hover;
pub mod avatar;
mod avatar_collisions;
pub mod avatar_drip;
pub mod avatar_snow;
pub mod avatar_studio;
pub mod avatar_wet;
pub mod banlines;
pub mod blend_order;
mod blender_live;
pub mod body_physics;
mod body_proxy;
mod bokeh_lights;
pub mod build_hologram;
pub mod complexity;
pub mod creation_preview;
pub mod debris_textures;
pub(crate) mod default_motions;
pub mod describe;
pub mod draw_limits;
pub mod drawn;
pub mod edge_fade;
pub mod enhanced_physics;
pub mod face_pattern;
pub mod fetch_priority;
pub(crate) mod flexible;
mod fog_ground;
mod foot_scope;
mod foot_support;
mod geometry_budget;
mod geometry_cache;
pub mod geometry_need;
mod grounding;
mod growth_watch;
mod hair_chest;
mod hair_collar;
mod hair_live;
pub mod hair_physics;
mod hand_ik;
pub mod hover;
pub mod hud;
mod hud_fill;
pub(crate) mod ik;
pub mod impostors;
pub mod inspect;
pub mod jobs;
pub(crate) mod joint_overrides;
pub mod land_map;
pub mod legacy_bump;
pub mod legacy_mat;
mod lens_lights;
mod level_cache;
pub mod light_beam;
pub mod light_pillars;
pub mod lights;
mod list_index;
pub(crate) mod live_morphs;
pub mod loading;
pub(crate) mod loading_logo;
pub mod lod_fade;
mod lod_hold;
mod lod_watch;
pub mod mat_changes;
pub mod mesh_bytes;
pub mod mesh_inspection;
mod mesh_pack;
pub mod meshes;
pub mod morph;
pub mod particles;
pub mod physics_shapes;
pub(crate) mod pick_accel;
pub mod picking;
mod plants;
pub mod portals;
pub mod probes;
mod rain_ground;
pub mod rain_sound;
pub mod render_types;
pub mod replay;
mod rest;
pub mod rez;
mod sculpt_watch;
mod selection_demo;
pub mod settings;
pub mod shape;
mod shelter_hold;
mod shown_bakes;
mod skin_binds;
pub mod snow_detail;
pub mod snow_trail;
mod soft_surface;
pub mod sound_occlusion;
pub mod sound_reverb;
pub mod sounds;
pub mod spinning_cat;
pub mod still_check;
pub mod surface_area;
mod sync_check;
mod sync_plan;
mod sync_slow;
pub mod thunder;
mod tree_detail;
pub mod tumbleweeds;
mod world_overlays;
pub use sync_plan::LodInfo;
mod decode_queue;
pub mod sync_sets;
mod tangent_cache;
pub mod tangents;
mod terrain_surface;
pub mod texture_budget;
mod texture_early;
pub mod texture_importance;
mod texture_level;
mod texture_load;
pub mod texture_loading;
pub(crate) mod texture_pack;
mod texture_places;
mod texture_share;
pub(crate) mod texture_trace;
mod texture_turn;
mod texture_ui;
use terrain_surface::SurfaceGpu;
pub mod textures;
pub mod water;
mod water_bed;
mod water_contacts;
pub mod water_crash;
mod water_effects;
mod water_far;
pub mod water_foam;
mod water_land;
pub mod water_ride;
pub mod water_shelter;
pub mod water_spindrift;
pub mod wind_sound;
mod worn_reach;

use crate::far_terrain::objects as far_objects;
use crate::fast_hash::{FastMap, FastSet};
use crate::frame_par::{self, Grain};
use crate::world::World;
use crate::world::objects::{Object, ObjectStore};
use crate::world::terrain::{self, CHUNK_CELLS, Composition};
use aurora_net::NetClient;
use aurora_prim::te::TextureFace;
use aurora_render::arena::MeshSpace;
use aurora_render::gpu_cull::{CullFace, CullObject, FACE_FIRST, GpuCullView, NO_OBJECT, avatar_state, object_flags};
use aurora_render::textures::ReadAs;
use aurora_render::{DrawCmd, DrawLists, DrawRecord, MeshAlloc, OutlinePrims, Renderer, ShadowCaster, flags};
use avatar::AvatarLibrary;
use glam::{IVec2, Mat4, Quat, Vec2, Vec3, Vec4};
use jobs::{AlphaKind, JobResult, Jobs};
use meshes::{MaterialStreamer, MeshStreamer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;
use sync_plan::{FrameState, MoveSync, Placement, Plan};
use sync_sets::{FullSyncBudget, SyncSets, Xf, XfCache};
pub use textures::Travel;
use textures::{TexSource, TextureStreamer};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GeomKey {
    Prim {
        hash: u64,
        lod: u8,
    },
    Flexible {
        id: Uuid,
        hash: u64,
        lod: u8,
    },
    Sculpt {
        hash: u64,
        lod: u8,
    },
    /// What a sculpt shows while its map is missing or failed: the blurred
    /// shape of what came of it, or the sphere
    /// (`aurora_prim::sculpt_placeholder`); `hash` is its sculpt's, `part` says
    /// what it is made of (`TextureStreamer::sculpt_part_number`).
    SculptPlaceholder {
        hash: u64,
        lod: u8,
        part: u32,
    },
    Mesh {
        id: Uuid,
        lod: u8,
        /// Which geometry of the level (`MeshStreamer::variant_wanted`): 0
        /// the one built first; 1 the other variant of a level that the
        /// repair of poor levels of detail draws differently (as uploaded
        /// when the level was first built generated, generated when it was
        /// first built as uploaded), for the high level its lighter version
        /// drawn the largest; 2 up to `HIGH_BANDS` the coarser lighter
        /// versions of the high level, drawn smaller (`high_band`).
        alt: u8,
    },
    /// A Linden tree of a species (`aurora_prim::tree`), shared by every
    /// tree of it at this detail level (0 the coarsest, like the others).
    Tree {
        species: u8,
        lod: u8,
    },
    /// A Linden grass tuft (`aurora_prim::grass`): its own, standing on the
    /// ground under it; `hash` covers its species, size and position.
    Grass {
        id: Uuid,
        hash: u64,
    },
    AvatarPart(u8),
    /// A system body part morphed by a set of visual parameter weights
    /// (morph.rs), shared by the avatars that have them.
    AvatarMorph {
        part: u8,
        weights: u64,
    },
}

impl GeomKey {
    /// Whether an object is drawn as the box of its geometry says, moved,
    /// turned and scaled: not what bends, sways or follows a skeleton.
    fn keeps_its_shape(&self) -> bool {
        match self {
            GeomKey::Prim { .. } | GeomKey::Sculpt { .. } | GeomKey::SculptPlaceholder { .. } | GeomKey::Mesh { .. } => true,
            GeomKey::Flexible { .. }
            | GeomKey::Tree { .. }
            | GeomKey::Grass { .. }
            | GeomKey::AvatarPart(..)
            | GeomKey::AvatarMorph { .. } => false,
        }
    }
}

impl GeomKey {
    /// Whether two keys are of one shape, whatever their level of detail
    /// and its variant: false for a shape that replaces another (a mesh
    /// changed for another asset, a prim reshaped).
    pub fn same_shape(self, other: GeomKey) -> bool {
        use GeomKey::*;
        match (self, other) {
            (Prim { hash: a, .. }, Prim { hash: b, .. }) => a == b,
            (Flexible { id: a, hash: ha, .. }, Flexible { id: b, hash: hb, .. }) => a == b && ha == hb,
            (Sculpt { hash: a, .. } | SculptPlaceholder { hash: a, .. }, Sculpt { hash: b, .. } | SculptPlaceholder { hash: b, .. }) => {
                a == b
            }
            (Mesh { id: a, .. }, Mesh { id: b, .. }) => a == b,
            (Tree { species: a, .. }, Tree { species: b, .. }) => a == b,
            (a, b) => a == b,
        }
    }

    /// Whether an object drawn with `shown` still waits for the shape it
    /// wants (`Scene::survey`): nothing is drawn yet, the shape shown is
    /// another one's (not another level of the same), or it is the sphere
    /// shown in place of a sculpt (`same_shape` holds the two for one
    /// shape, which they are for the level of detail's fade, not for a
    /// picture).
    pub fn shape_to_come(shown: Option<GeomKey>, wanted: Option<GeomKey>) -> bool {
        match (shown, wanted) {
            (None, _) => true,
            (Some(GeomKey::SculptPlaceholder { .. }), Some(GeomKey::Sculpt { .. })) => true,
            (Some(shown), Some(wanted)) => !shown.same_shape(wanted),
            (Some(_), None) => false,
        }
    }

    /// Its level of detail (0 the coarsest), None for what has none (grass,
    /// avatar body parts).
    pub fn level(self) -> Option<u8> {
        match self {
            GeomKey::Prim { lod, .. }
            | GeomKey::Flexible { lod, .. }
            | GeomKey::Sculpt { lod, .. }
            | GeomKey::SculptPlaceholder { lod, .. }
            | GeomKey::Mesh { lod, .. }
            | GeomKey::Tree { lod, .. } => Some(lod),
            GeomKey::Grass { .. } | GeomKey::AvatarPart(_) | GeomKey::AvatarMorph { .. } => None,
        }
    }
}

/// How a system body part is drawn, whatever the alpha class of its baked
/// texture (LLVOAvatar::renderSkinned and renderTransparent, drawn by
/// LLDrawPoolAvatar with its minimum alpha).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemPart {
    /// Head, upper and lower body, eyes: in the opaque passes, alpha-tested.
    Body,
    /// Hair, eyelashes, skirt: blended, with the same alpha test.
    /// (Firestorm also writes their depth; the blended faces here do not,
    /// they are sorted with the others.)
    Transparent,
}

/// LLDrawPoolAvatar::sMinimumAlpha, and the alpha rejection of the skirt in
/// LLVOAvatar::renderTransparent.
const AVATAR_MINIMUM_ALPHA: f32 = 0.2;
const AVATAR_SKIRT_MINIMUM_ALPHA: f32 = 0.25;

impl SystemPart {
    fn of(part: &str) -> SystemPart {
        match part {
            "hair" | "eyelashes" | "skirt" => SystemPart::Transparent,
            _ => SystemPart::Body,
        }
    }
}

pub struct GpuGeom {
    pub faces: Vec<Option<MeshAlloc>>,
    pub min: Vec3,
    pub max: Vec3,
    pub joint_bounds: Vec<animesh::JointBounds>,
    pub pick_faces: Vec<Option<picking::PickFace>>,
}

impl GpuGeom {
    /// Budget once for all material faces of a worn mesh. Preparing a
    /// single rigid influence pays off only on much denser geometry.
    fn prepared_joints(&self, binds: u32) -> Option<u32> {
        if !(1..=256).contains(&binds) || self.joint_bounds.is_empty() {
            return None;
        }
        let vertices = self.faces.iter().flatten().map(|f| f.vertex_count).sum::<u32>();
        if vertices < 1024 || (self.joint_bounds.len() == 1 && vertices < 65536) {
            return None;
        }
        // A skin can name the full rig but weight just the first few
        // joints. Preserve its indices and omit the unused tail. The
        // shader checks even zero-weight slots and can always go direct.
        let count = u32::from(self.joint_bounds.iter().map(|b| b.joint).max()?) + 1;
        // Charge only the jobs actually dispatched. Naming the whole
        // skeleton costs no more here than a skin ending at this joint.
        (count <= binds && vertices >= count * 48).then_some(count)
    }
}

enum GeomState {
    Pending,
    Ready(Arc<GpuGeom>),
    /// Upload refused by the arena. Keep the loading substitute active
    /// while there is no complete level, until the mesh can be retried.
    Refused,
    Failed,
}

struct GeomEntry {
    state: GeomState,
    refs: u32,
    /// Scene frame its last reference went away (or it was created):
    /// the cache can retire a previously bound level sooner under pressure.
    zero_since: u32,
}

/// Frames an unused geometry is kept (an object may want it back soon).
const GEOM_KEEP_FRAMES: u32 = 600;
/// `AURORA_DEBUG_GEOM_DELAY=<seconds>`: every built geometry reaches the
/// arena that long after its job ended, as on a slow PC in a busy region
/// (a geometry pending longer than `GEOM_KEEP_FRAMES` is collected and
/// built a second time).
fn geom_arrival_delay() -> Option<std::time::Duration> {
    static DELAY: std::sync::OnceLock<Option<std::time::Duration>> = std::sync::OnceLock::new();
    *DELAY.get_or_init(|| {
        std::env::var("AURORA_DEBUG_GEOM_DELAY")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|s| *s > 0.0)
            .map(std::time::Duration::from_secs_f32)
    })
}

/// Unused geometries looked at per frame once their time has come.
const GEOM_FREED_PER_FRAME: usize = 256;
/// So many results of the jobs waiting: what an arrival brings, more than a
/// frame has time for (`Scene::process_results`).
const ARRIVAL: usize = 100;
/// Frames between two looks at what an avatar's attachments show of its
/// bakes when nothing it wears changed: a safety net for a change the
/// store did not report (every 30 frames before, 2 % of the main thread
/// in a busy club).
const BOM_SWEEP_FRAMES: usize = 300;
/// Those bake slots looked at for one avatar: every prim it wears and its
/// faces, tens to hundreds of microseconds. One avatar a chunk.
const MASK_GRAIN: Grain = Grain { chunk: 1, per_helper: 2 };

/// How the frame's loops over objects are shared between the main thread
/// and the pool's workers (frame_par.rs); the costs are those of the dev
/// profile. Placing an object in the sync's planning: 0.3 µs.
const PLAN_GRAIN: Grain = Grain { chunk: 32, per_helper: 8 };

/// The per-object table with room for `n` objects, its memory already
/// written once: the pages of a fresh allocation are only given by the
/// system when first written, which the frame filling the table for a
/// region's objects paid for (0.4 ms for 12 000 objects).
fn prefaulted_table(n: usize) -> Vec<ObjGpu> {
    let mut gpu = Vec::new();
    gpu.resize_with(n, ObjGpu::default);
    gpu.clear();
    gpu
}

/// First syncs of new objects between two readings of the clock.
const ARRIVALS_PER_CLOCK: usize = 8;
/// An object's faces sorted into the draw lists: about as much. With the
/// lists culled on the GPU a frame visits a few hundred objects, on the
/// calling thread alone.
const LISTS_GRAIN: Grain = Grain { chunk: 128, per_helper: 4 };
/// The pose of an avatar: 8 µs.
const POSES_GRAIN: Grain = Grain { chunk: 1, per_helper: 8 };
/// A flexible prim simulated and meshed again: 50 µs or more.
const FLEXIBLE_GRAIN: Grain = Grain { chunk: 1, per_helper: 2 };

/// Seconds between full attachment checks, staggered across owners.
/// A check backs up the change notifications and renews the cached base
/// when the inputs still match. The animation pose has its own cadence.
fn skeleton_max_age(owner: &Uuid) -> f32 {
    // (the id's low bits spread over 0..1, also for ids that follow each other)
    2.0 + ((owner.as_u128() as u32).wrapping_mul(0x9E37_79B9) >> 22) as f32 / 1024.0
}

/// Where the ray `origin + dir * t` (t ≥ 0) enters the upright cylinder of
/// `radius` around `center`, from `center.z + low` to `center.z + high`.
pub(crate) fn ray_capsule(origin: Vec3, dir: Vec3, center: Vec3, radius: f32, low: f32, high: f32) -> Option<f32> {
    let (o, d) = (origin - center, dir);
    // the interval of t inside the infinite cylinder
    let a = d.x * d.x + d.y * d.y;
    let (mut t0, mut t1) = if a < 1e-9 {
        if o.x * o.x + o.y * o.y > radius * radius {
            return None;
        }
        (f32::NEG_INFINITY, f32::INFINITY)
    } else {
        let b = o.x * d.x + o.y * d.y;
        let c = o.x * o.x + o.y * o.y - radius * radius;
        let disc = b * b - a * c;
        if disc < 0.0 {
            return None;
        }
        let s = disc.sqrt();
        ((-b - s) / a, (-b + s) / a)
    };
    // within its height
    if d.z.abs() < 1e-9 {
        if !(low..=high).contains(&o.z) {
            return None;
        }
    } else {
        let (za, zb) = ((low - o.z) / d.z, (high - o.z) / d.z);
        t0 = t0.max(za.min(zb));
        t1 = t1.min(za.max(zb));
    }
    (t1 >= t0.max(0.0)).then_some(t0.max(0.0))
}

/// Pass a face is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pass {
    Opaque,
    OpaqueTwoSided,
    Mask,
    MaskTwoSided,
    Blend,
    #[default]
    Hidden,
}

impl Pass {
    /// Code of the pass in the GPU face table (`gpu_cull::pass`).
    pub fn gpu_code(self) -> u32 {
        use aurora_render::gpu_cull::pass;
        match self {
            Pass::Opaque => pass::OPAQUE,
            Pass::OpaqueTwoSided => pass::OPAQUE_2S,
            Pass::Mask => pass::MASK,
            Pass::MaskTwoSided => pass::MASK_2S,
            Pass::Blend => pass::BLEND,
            Pass::Hidden => pass::HIDDEN,
        }
    }

    /// Alpha mode bits of the face's draw record (shaders, shadows).
    fn record_flags(self) -> u32 {
        match self {
            Pass::Blend => flags::ALPHA_BLEND,
            Pass::Mask | Pass::MaskTwoSided => flags::ALPHA_MASK,
            _ => 0,
        }
    }
}

/// Cached per-face draw info.
#[derive(Debug, Clone, Copy)]
pub struct FaceDraw {
    /// Texture-entry index; omitted transparent geometry leaves holes.
    pub te_index: u8,
    pub record: u32,
    pub cmd: DrawCmd,
    pub base_slot: u32,
    pub tex_id: Uuid,
    /// Normal, specular / metallic-roughness and emissive maps (sized like
    /// the base texture).
    pub aux_tex: [Uuid; 3],
    /// Height asset behind a generated texture-entry normal. Its streaming
    /// size follows this face even though the generated normal is local.
    pub bump_height_source: Uuid,
    pub te_alpha: f32,
    pub pbr_alpha: Option<u8>, // 0 opaque, 1 blend, 2 mask
    /// Still using the temporary white glTF material on this face.
    waiting_pbr: bool,
    /// Legacy material alpha mode (`legacy_mat::alpha_mode`).
    pub legacy_alpha: Option<u8>,
    /// Its legacy material has a glossiness or an environment intensity:
    /// blended, its reflections show even where its texture is transparent
    /// (`legacy_glare` in object.wgsl).
    pub legacy_glare: bool,
    pub two_sided: bool,
    /// The smaller of the texture entry's two scales, or of the frame grid of
    /// its texture animation: every texture of the face is loaded for it
    /// (`texture_importance::per_repeats`).
    pub repeats: f32,
    /// TE glow > 0: also drawn in the glow pass.
    pub glow: bool,
    /// Full bright, or with an emissive material: a light of its own
    /// (lens_lights.rs).
    pub shines: bool,
    /// Pass from the alpha classification (`face_mode`), redone when a
    /// texture changes alpha class (`TextureStreamer::generation`).
    pub pass: Pass,
    /// Glowing face drawn in LL's alpha pool (`glow_alpha`).
    pub glow_pool: bool,
    /// `glow` was set by the rez effect alone (rez.rs), for its line.
    pub rez_glow: bool,
    /// Part of a system avatar body: its pass follows the avatar pool.
    pub system: Option<SystemPart>,
    /// Face of a rigged mesh: its layer rank follows its pass
    /// (`rigged_layer_rank`). None: any other face.
    pub layer: Option<RiggedLayer>,
    pub first_person_hidden: bool,
}

impl FaceDraw {
    /// LLVolumeGeometryManager::genDrawInfo sends opaque alpha-ramp faces
    /// to PASS_INVISIBLE. They affect water only, never scene colour/depth.
    fn water_exclusion(&self) -> bool {
        self.tex_id == aurora_prim::te::WATER_EXCLUSION_TEXTURE && self.pbr_alpha.is_none() && self.te_alpha >= 0.999
    }

    /// Its zero alpha hides the whole face, as LL never draws it: a
    /// Blinn-Phong face, or a blended glTF material. An opaque glTF
    /// material ignores its base color alpha and a masked one leaves it to
    /// the shader's cutoff (LLVolumeGeometryManager::rebuildGeom and
    /// genDrawInfo, indra/newview/llvovolume.cpp, originally LGPL 2.1).
    pub fn fully_transparent(&self) -> bool {
        self.te_alpha < 0.004 && matches!(self.pbr_alpha, None | Some(1))
    }

    /// A legacy material drawn blended (its alpha mode, or a face color
    /// alpha below 1) with a glossiness or an environment: its alpha is
    /// max(texture alpha, glare) in materialF.glsl, so a transparent
    /// texture still shows its reflections.
    fn glares_when_blended(&self) -> bool {
        self.legacy_glare && self.pbr_alpha.is_none() && (self.legacy_alpha == Some(legacy_mat::alpha_mode::BLEND) || self.te_alpha < 0.999)
    }

    /// Alpha mode bits of the face's draw record (shaders, shadows). A
    /// blended system body part is also alpha-tested.
    fn record_flags(&self) -> u32 {
        let test = self.pass == Pass::Blend && self.system.is_some();
        self.pass.record_flags() | if test { flags::ALPHA_MASK } else { 0 }
    }
}

/// How far the middle of an avatar's posed body may stand from its position
/// and count as being there (m): sitting, leaning, an arm raised.
const BODY_SLACK: f32 = 0.3;
/// How far around its body an avatar counts as in view (m): hair, clothes,
/// what it holds. What it wears further out is on its own (worn_reach.rs).
const BODY_VIEW: f32 = 1.6;
/// The furthest a posed body is measured from its avatar's position (m): an
/// animation moves the pelvis by LL_MAX_PELVIS_OFFSET at most on each axis,
/// and the middle of the body stands about a metre around it.
const BODY_REACH: f32 = aurora_assets::anim::LL_MAX_PELVIS_OFFSET * 1.732_051 + 1.5;

/// Per-object GPU data kept by the scene (indexed like the object slab).
#[derive(Default)]
pub struct ObjGpu {
    pub faces: Vec<FaceDraw>,
    pub tex_ids: Vec<Uuid>,
    pub material_ids: Vec<Uuid>,
    pub geom: Option<GeomKey>,
    pub wanted_geom: Option<GeomKey>,
    /// The level as uploaded it shows while the generated geometry it
    /// wants is not made yet (`Scene::stand_in`, lod_hold.rs); `geom` once
    /// bound.
    pub stand_in: Option<GeomKey>,
    pub lod: u8,
    pub center: Vec3,
    pub radius: f32,
    /// They hold every vertex drawn (`Placement::bounded`).
    pub bounded: bool,
    /// An avatar's own body: the first entry of its palette, plus one
    /// (`CullObject::binds`).
    pub body_palette: u32,
    pub tex_generation: u64,
    /// Avatars: bake slots used by worn attachments (bakes on mesh), whose
    /// system body parts are hidden.
    pub bom_mask: u64,
    /// Drawn as a too-complex silhouette (system body in flat grey).
    pub jelly: bool,
    pub rlva_silhouette: bool,
    /// Avatars: the morphed geometries of its body parts it holds
    /// (`GeomKey::AvatarMorph`), and whether one of them is still being
    /// built (the part is drawn unmorphed meanwhile).
    pub morph_geoms: Vec<GeomKey>,
    pub morph_pending: bool,
    /// Rigged mesh (skinned to an avatar skeleton).
    pub rigged: bool,
    /// GPU hair physics classification stamped into `DrawRecord::identity[1]`.
    pub hair_kind: hair_physics::HairKind,
    /// Root-name exception used for the current set of skin bindings.
    pub named_pelvic: bool,
    /// Skeleton bound to the face records (changes on attachment / flag updates).
    pub skeleton_owner: Option<Uuid>,
    /// Rigged: where its blended faces come among those of its skeleton
    /// (`blend_order::RigOrder`).
    pub rig_order: Option<blend_order::RigOrder>,
    pub mat_generation: u64,
    /// Geometry faces the records were built for (fully transparent faces
    /// get no record, so `faces` can be shorter).
    pub built_faces: usize,
    pub is_avatar: bool,
    pub parcel_hidden: bool,
    /// Left out by a hidden rendering type (`render_types`), the avatar
    /// studio or, for an avatar and what it wears, the photo's isolation
    /// (`snapshot::isolate::View::Gone`): kept, only flagged for the GPU
    /// lists (`object_flags::HIDDEN`) and left out of the CPU ones and of
    /// the picking, so that it comes back at once.
    pub hidden: bool,
    /// A linkset the photo's isolation leaves out of the picture only
    /// (`snapshot::isolate::View::Unseen`, `object_flags::UNSEEN`): out of
    /// the main view and of the picking, still casting its shadow and in
    /// the reflections and probes, so that the subject keeps the scene's
    /// light (#2316).
    pub unseen: bool,
    /// What our avatar wears and RLVa's @showself or @showselfhead hide: not
    /// drawn, and not picked either, the ray going on to what is behind
    /// (LLViewerJointAttachment::setAttachmentVisibility clears the bridge's
    /// drawable type, which LLOctreeIntersect::check skips,
    /// llspatialpartition.cpp).
    pub rlva_hidden: bool,
    pub hud: bool,
    pub sculpt_wait: Option<Uuid>,
    /// Avatar wearing this object (attachments), for the avatar limit.
    pub owner_avatar: Option<usize>,
    pub first_person_hidden: bool,
    /// Out of the rain's shelter map (`Scene::moves_for_shelter`): physical
    /// (FLAGS_USE_PHYSICS), moving, or moved a while ago.
    pub physical: bool,
    /// Its own pose at its last sync, and the hold its last move started
    /// (shelter_hold.rs).
    shelter: shelter_hold::ShelterPose,
    /// Reflection probe flagged as a mirror (box); listed in
    /// `Scene::mirror_objects`.
    pub mirror: bool,
    /// Listed in `Scene::light_objects` by its last sync.
    pub is_light: bool,
    /// Has blended or glowing faces: still listed by the CPU when the GPU
    /// culls the other draws (gpu_cull.rs).
    pub special: bool,
    /// Avatars: sphere of the posed body (system mesh skinned by the current
    /// palette), for culling and occlusion; None until posed.
    pub posed_sphere: Option<(Vec3, f32)>,
    /// Avatars: `gpu_cull::avatar_state` of the last lists.
    pub cull_state: u32,
    /// Fading in after its arrival (`CullObject::arrive`).
    pub arrive: u32,
    /// When placed by the GPU, `center` in the space of the anchor kept
    /// by `Anchors::of`. The scene updates `center` from it each frame.
    pub local_center: Vec3,
    /// Anchored rigged mesh: what the GPU poses its bounds from.
    pub posed: Option<anchors::Posed>,
    /// Anchored rigged mesh: sphere of its skeleton this frame, which the
    /// lists built by the CPU test it with (its own bounds are only as
    /// fresh as its last visit).
    pub wide: Option<(Vec3, f32)>,
}

impl ObjGpu {
    /// The level of detail of the geometry it asked for last, else of the
    /// one bound: what the margin of lod_fade.rs keeps.
    pub fn level(&self) -> Option<u8> {
        self.wanted_geom.or(self.geom).and_then(GeomKey::level)
    }

    /// The variant of its high level it asked for last, else of the one
    /// bound (`GeomKey::Mesh::alt`: 0 as uploaded, then its lighter
    /// versions): what the margin of lod_fade.rs keeps of them. None at
    /// another level.
    pub fn high_variant(&self) -> Option<u8> {
        match self.wanted_geom.or(self.geom) {
            Some(GeomKey::Mesh { lod: 3, alt, .. }) => Some(alt),
            _ => None,
        }
    }

    /// Its wanted geometry is bound, or the sphere placeholder stands in
    /// for a sculpt whose map is missing (nothing more is coming), or the
    /// level as uploaded for a generated one made later (`stand_in`: the
    /// object is shown, as with the setting off).
    pub fn geometry_built(&self) -> bool {
        match (self.wanted_geom, self.geom) {
            (Some(GeomKey::Sculpt { hash, lod }), Some(GeomKey::SculptPlaceholder { hash: h, lod: l, .. })) => hash == h && lod == l,
            (wanted, geom) => (wanted.is_none_or(|k| geom == Some(k)) || self.stands_in()) && self.sculpt_wait.is_none(),
        }
    }

    /// It draws the level as uploaded while the generated geometry it
    /// wants is not made yet (`stand_in`): shown, as with the setting off.
    pub fn stands_in(&self) -> bool {
        self.stand_in.is_some() && self.geom == self.stand_in
    }

    /// Culling sphere: the bounds, or for an avatar its posed body (2.5 m
    /// around its position until posed).
    pub fn sphere(&self) -> (Vec3, f32) {
        if self.is_avatar {
            self.posed_sphere.unwrap_or((self.center, 2.5))
        } else {
            self.wide.unwrap_or((self.center, self.radius))
        }
    }

    /// Where an avatar is drawn: its position, or the middle of its posed body
    /// less [`BODY_SLACK`] where an animation takes it further than that (the
    /// seats of a couples dancer, furniture, some dances). A raised arm or a
    /// step moves nothing. The reference viewers use the middle of the
    /// drawn extents (LLVOAvatar::calculateSpatialExtents, mImpostorOffset;
    /// Second Life viewer, indra/newview/llvoavatar.cpp).
    pub fn body_place(&self) -> Vec3 {
        let Some((middle, _)) = self.posed_sphere else {
            return self.center;
        };
        let away = middle - self.center;
        self.center + away * (1.0 - BODY_SLACK / away.length().max(BODY_SLACK))
    }

    /// Whether an avatar's body may be seen in `view`, with what it wears up to
    /// [`BODY_VIEW`] around it: also where `sphere` culls it, so that what the
    /// GPU would draw of it never counts as out of the view.
    pub fn body_in_view(&self, view: &CullView) -> bool {
        view.sphere_visible(self.body_place(), BODY_VIEW) || self.posed_sphere.is_some_and(|(c, r)| view.sphere_visible(c, r))
    }

    fn collect_outline(
        &self,
        anchor: Option<anchors::AnchorRef>,
        root: bool,
        occlude: bool,
        solid: &mut Vec<DrawCmd>,
        prims: &mut OutlinePrims,
        draws: impl Iterator<Item = DrawCmd>,
    ) {
        if !occlude
            || self.faces.iter().any(|f| {
                matches!(f.pass, Pass::Blend | Pass::Hidden) || (matches!(f.pass, Pass::Mask | Pass::MaskTwoSided) && f.te_alpha < 0.004)
            })
        {
            // Posed or shader-deformed geometry can extend beyond its CPU
            // culling sphere. Let such a prim have its own viewport.
            let bounds = if self.rigged
                || self.is_avatar
                || anchor.is_some()
                || matches!(
                    self.geom,
                    Some(GeomKey::Flexible { .. } | GeomKey::Tree { .. } | GeomKey::Grass { .. })
                ) {
                [0.0; 4]
            } else {
                // A rezzed, previously skinned mesh may undo a bind transform
                // that shears the model. sqrt(3) times the longest column is
                // an upper bound on the stretch of any such transform.
                let radius = if matches!(self.geom, Some(GeomKey::Mesh { .. })) {
                    self.radius * 3.0_f32.sqrt()
                } else {
                    self.radius
                };
                self.center.extend(radius).to_array()
            };
            prims.push(root, bounds, draws);
        } else {
            solid.extend(draws);
        }
    }

    /// Rigged mesh the sync places again at each frame with its skeleton
    /// (one the GPU places needs no visit).
    pub fn moves_with_skeleton(&self, anchor: Option<anchors::AnchorRef>) -> bool {
        self.rigged && anchor.is_none()
    }

    /// Avatar whose limits apply: itself, or the wearer of an attachment.
    pub fn avatar(&self, idx: usize) -> Option<usize> {
        if self.is_avatar { Some(idx) } else { self.owner_avatar }
    }

    /// Entry of the GPU object table.
    fn cull_object(&self, idx: usize, anchor: Option<anchors::AnchorRef>) -> CullObject {
        if self.faces.is_empty() {
            // nothing to draw, but an avatar's state still rules its
            // attachments
            return CullObject {
                state: self.cull_state,
                ..CullObject::NONE
            };
        }
        let (c, r) = self.sphere();
        // on the GPU, a worn object's sphere follows its anchor, and a
        // rigged mesh's is posed from its joint boxes (else its skeleton's)
        let (sphere, anchor) = match (anchor, self.posed) {
            (Some(a), Some(p)) => (p.rest, a.matrix + 1),
            (Some(a), None) => (self.local_center.extend(r).to_array(), a.matrix + 1),
            (None, _) => ([c.x, c.y, c.z, r], 0),
        };
        let posed = self.posed.filter(|p| anchor != 0 && p.count > 0);
        let avatar = self.avatar(idx);
        let mut fl = object_flags::ACTIVE;
        for (on, bit) in [
            (self.is_avatar, object_flags::AVATAR),
            (self.rigged, object_flags::RIGGED),
            (self.hud, object_flags::HUD),
            (avatar.is_some() || self.skeleton_owner.is_some(), object_flags::NO_PROBE),
            (posed.is_some(), object_flags::POSED),
            (self.first_person_hidden, object_flags::FIRST_PERSON_HIDDEN),
            (self.hidden, object_flags::HIDDEN),
            (self.unseen, object_flags::UNSEEN),
            (self.physical, object_flags::PHYSICAL),
            (
                posed.is_some() || self.bounded && !self.rigged && !self.is_avatar,
                object_flags::BOUNDED,
            ),
        ] {
            if on {
                fl |= bit;
            }
        }
        CullObject {
            sphere,
            flags: fl,
            avatar: avatar.map_or(NO_OBJECT, |a| a as u32),
            state: self.cull_state,
            anchor,
            boxes: posed.map_or(0, |p| p.boxes),
            box_count: posed.map_or(0, |p| p.count),
            binds: if self.is_avatar {
                self.body_palette
            } else {
                posed.map_or(0, |p| p.binds)
            },
            arrive: self.arrive,
        }
    }
}

/// Aurora Weather: a face whose base texture is in `slot` counts as foliage
/// (the canopy map): its slot's verdict, never an opaque texture (a slot
/// reused for one before its new verdict).
fn leafy_slot(foliage: &[bool], alpha: &[AlphaKind], slot: u32) -> bool {
    foliage.get(slot as usize).copied().unwrap_or(false) && alpha.get(slot as usize).is_some_and(|a| *a != AlphaKind::Opaque)
}

/// Pass of a face and whether its glow goes to LL's alpha pool, from the
/// alpha class and alpha channel of its base texture. `maskable_object`:
/// the face's object is neither rigged nor a HUD attachment
/// (`may_auto_mask`).
fn face_mode(f: &FaceDraw, alpha: &[AlphaKind], channel: &[bool], maskable_object: bool) -> (Pass, bool) {
    let detected = alpha.get(f.base_slot as usize).copied().unwrap_or(AlphaKind::Opaque);
    // a texture whose alpha looks binary is only alpha-tested where LL
    // would; elsewhere it stays blended, soft edges included
    let tex_alpha = match detected {
        AlphaKind::Mask if !may_auto_mask(f, maskable_object) => AlphaKind::Blend,
        kind => kind,
    };
    let pass = classify(f, tex_alpha);
    // LLPipeline::getPoolTypeFromTE + canRenderAsMask: a glowing face whose
    // texture has an alpha channel goes to the alpha pool unless its
    // material says none / mask / emissive
    let has_channel = channel.get(f.base_slot as usize).copied().unwrap_or(false);
    let pool = f.pbr_alpha.is_none() && has_channel && matches!(f.legacy_alpha, None | Some(legacy_mat::alpha_mode::BLEND));
    (pass, pool)
}

/// Whether a face whose texture alpha is close to binary may be drawn
/// alpha-tested instead of blended, LLFace::canRenderAsMask (llface.cpp):
/// never a face of a rigged mesh, nor of a HUD attachment (CoolVL's fix,
/// kept by Firestorm), nor a glowing face. The rez effect's glow is not the
/// face's own. The other conditions of that function are met where this
/// matters: `classify` already blends a face whose color alpha is below 1
/// or whose legacy material blends, and an explicit mask (legacy or glTF)
/// is not a detection. A system avatar part follows the avatar pool.
fn may_auto_mask(f: &FaceDraw, maskable_object: bool) -> bool {
    let glows = f.glow && !f.rez_glow;
    f.system.is_some() || (maskable_object && !glows)
}

/// What the object tests of a frame need (CPU lists).
struct CullCtx<'a> {
    view: &'a CullView,
    draw_distance: f32,
    shadow_distance: f32,
    reflection_distance: f32,
    shadows: bool,
    reflections: bool,
    /// The CPU lists are built: the rain's shelter map takes what stands
    /// still in its square, shadows or not (`DrawLists::shelter_casters`).
    shelter: bool,
}

/// An object that passed the tests: its culling sphere and the views it
/// may be drawn in.
struct ObjVis {
    sphere: (Vec3, f32),
    in_view: bool,
    casts: bool,
    reflects: bool,
    /// In the probe captures' list: they measure from the probe, which the
    /// renderer knows (`ProbeCapture::reach`), so the camera's reach and
    /// small object culling do not apply.
    probes: bool,
    /// In the rain's shelter map (`CullCtx::shelter`).
    shelters: bool,
}

/// Object tests of the CPU lists, the same as `face_mask` in cull.wgsl:
/// avatar limit (impostor), too complex (attachments hidden), still
/// loading, draw distance, view / shadow / reflection reach and small
/// object culling, on the culling sphere (avatars: their posed body).
fn object_visibility(
    g: &ObjGpu,
    idx: usize,
    ctx: &CullCtx,
    avatar_full: impl Fn(usize) -> bool,
    too_complex: impl Fn(usize) -> bool,
    loading: impl Fn(usize) -> bool,
) -> Option<ObjVis> {
    if g.faces.is_empty() || g.hud {
        return None;
    }
    let avatar = g.avatar(idx);
    if avatar.is_some_and(|a| !avatar_full(a)) {
        return None;
    }
    // too complex: only its silhouette, no attachments
    if g.owner_avatar.is_some_and(&too_complex) {
        return None;
    }
    // still loading: a cloud until complete (not half an avatar)
    if avatar.is_some_and(loading) {
        return None;
    }
    let (sc, sr) = g.sphere();
    let d = (sc - ctx.view.eye).length();
    if d - sr > ctx.draw_distance && !g.is_avatar && !second_within(ctx.view, sc, sr, ctx.draw_distance) {
        return None;
    }
    // (left out of the photo's picture only: out of the view, the rest
    // as the entire scene, #2316)
    let in_view = !g.unseen && ctx.view.sphere_visible(sc, sr);
    let casts = ctx.shadows && d - sr < ctx.shadow_distance;
    let reflects = ctx.reflections && d - sr < ctx.reflection_distance;
    let probes = ctx.reflections;
    // the shelter map's square (renderer.rs `rain_shelter_matrix`: 40 m
    // each way, 60 m up and down), what stands still (cull.wgsl `moves`)
    let half = Vec3::new(40.0, 40.0, 60.0) + Vec3::splat(sr);
    let shelters = ctx.shelter
        && !g.is_avatar
        && !g.rigged
        && !g.physical
        && g.owner_avatar.is_none()
        && avatar.is_none()
        && (sc - ctx.view.eye).abs().cmple(half).all();
    if !in_view && !casts && !reflects && !probes && !shelters {
        return None;
    }
    // tiny objects far away are culled (LL-like small object culling)
    let large = ctx.view.pixel_size(sc, sr) >= 1.5 || g.is_avatar;
    if !large && !probes {
        return None;
    }
    Some(ObjVis {
        sphere: (sc, sr),
        in_view: in_view && large,
        casts: casts && large,
        reflects: reflects && large,
        probes,
        shelters: shelters && large,
    })
}

/// The second camera sees the sphere within the draw distance of its own
/// eye. What it sees stays listed when the main camera has flown past the
/// draw distance: our avatar's blended faces (a hair's soft layers, the fur
/// of ears) are drawn from these lists alone and its textures are sized
/// here; cut by the main camera's distance, they left the second camera's
/// picture and its textures fell to their coarsest (#6890).
fn second_within(view: &CullView, c: Vec3, r: f32, draw_distance: f32) -> bool {
    view.second_sees(c, r).is_some_and(|s| c.distance(s.eye) - r <= draw_distance)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FaceOwner {
    Scenery,
    Own,
    Resident,
}

/// Texture usage of a face of an object whose textures are sized `px`
/// (`texture_importance::texture_pixels`): its base texture and those of
/// its material, all of the same size, lowered by the face's repeats as the
/// Legacy Viewer does (id, pixels, in view).
fn note_face_usage(usage: &mut Vec<(Uuid, f32, bool, FaceOwner)>, f: &FaceDraw, px: f32, in_view: bool, owner: FaceOwner) {
    let px = texture_importance::per_repeats(px, f.repeats);
    usage.push((f.tex_id, px, in_view, owner));
    for t in f.aux_tex.iter().filter(|t| !t.is_nil()) {
        usage.push((*t, px, in_view, owner));
    }
    if !f.bump_height_source.is_nil() {
        usage.push((f.bump_height_source, px, in_view, owner));
    }
}

/// GPU face table entry of a face of object `idx`.
fn cull_face(f: &FaceDraw, idx: usize, first: bool) -> CullFace {
    CullFace {
        index_count: f.cmd.index_count,
        first_index: f.cmd.first_index,
        base_vertex: f.cmd.base_vertex,
        object: idx as u32,
        bits: if f.water_exclusion() {
            aurora_render::gpu_cull::pass::WATER_EXCLUSION
        } else {
            f.pass.gpu_code()
        } | if first { FACE_FIRST } else { 0 }
            | if f.first_person_hidden {
                aurora_render::gpu_cull::FACE_FIRST_PERSON_HIDDEN
            } else {
                0
            },
        _pad: [0; 3],
    }
}

/// Faces listed by the CPU even with the GPU lists: blended (sorted back
/// to front) and glowing ones.
fn is_special(faces: &[FaceDraw]) -> bool {
    faces.iter().any(|f| f.pass == Pass::Blend || (f.glow && f.pass != Pass::Hidden))
}

struct TerrainChunk {
    alloc: MeshAlloc,
    record: u32,
    /// Region-local, like the mesh vertices; the current region offset is
    /// applied for every visibility, shadow and reflection bound.
    center: Vec3,
    radius: f32,
}

impl TerrainChunk {
    fn world_center(&self, offset: Vec3) -> Vec3 {
        self.center + offset
    }
}

/// What `Scene::follow_land` last worked from: the map, our region, the
/// water's tiles, the camera's 16 m cell, the chunks of terrain there are.
#[derive(PartialEq)]
struct BuriedFor {
    land: u64,
    main: (u32, u32),
    tiles: u64,
    eye: IVec2,
    chunks: u64,
}

struct RegionGpu {
    chunks: HashMap<u32, TerrainChunk>,
    surface: SurfaceGpu,
    offset: Vec3,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SceneStats {
    pub objects: usize,
    pub visible_objects: usize,
    pub geometries: usize,
    pub geom_pending: usize,
    pub jobs: usize,
    pub cull_ms: f32,
    pub avatars_hidden: usize,
    pub sync_ms: f32,
    /// Objects updated by the last sync, and those whose faces were rebuilt.
    pub synced: usize,
    pub rebuilt: usize,
    /// Objects whose full sync waits for a frame with time left.
    pub sync_backlog: usize,
    /// Skeleton owners posed this frame.
    pub posed: usize,
    /// Worn objects placed by the GPU (anchors.rs): not visited by the sync.
    pub anchored: usize,
    /// Flexible prims whose mesh was swept again this frame, and those
    /// simulated with their mesh held because no view shows them
    /// (flexible.rs).
    pub flexies: usize,
    pub flexies_held: usize,
    /// Objects that move by themselves placed from a mover (anchors.rs).
    pub movers: usize,
    /// Rest skeletons actually built this frame, excluding checks that reuse the base.
    pub skeletons_rebuilt: usize,
    /// How the avatars of the last lists are drawn.
    pub avatars: AvatarCounts,
    /// Avatars, ours included, within the draw distance (Autotune).
    pub avatars_in_range: usize,
    /// Avatars, ours included, nearer than `Scene::avatar_count_radius`, and
    /// than it less `autotune::DISTANCE_MARGIN`, within the draw distance
    /// (Autotune's distance mode); 0 when it is 0. `avatars_within_radius`
    /// is the radius they were counted with.
    pub avatars_within: usize,
    pub avatars_well_within: usize,
    pub avatars_within_radius: f32,
}

/// How the avatars of a frame's lists are drawn (`avatar summary`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AvatarCounts {
    /// Every avatar of the scene.
    pub total: usize,
    /// The nearest ones drawn in full (RenderAvatarMaxNonImpostors), and
    /// those of them in the view.
    pub full: usize,
    pub full_in_view: usize,
    /// The farther ones drawn as impostors within the draw distance, those
    /// in the view, and those whose picture was taken this frame.
    pub impostors: usize,
    pub impostors_in_view: usize,
    pub pictured: usize,
    /// Over the complexity limit (grey silhouettes), and hidden while they
    /// load.
    pub silhouettes: usize,
    pub loading: usize,
}

/// What the worn objects of the avatars cost (`avatar summary`), read
/// every 10 s with AURORA_PROFILE by walking the objects.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AvatarSample {
    /// Objects with at least one prepared face, even when culled. Counted
    /// on the same pass as attachments, including non-worn objects.
    pub prepared: usize,
    /// Objects waiting for geometry, including those showing a fallback.
    pub geometry_wait: usize,
    /// Objects worn by avatars (HUDs left out), and those of the avatars
    /// drawn in full.
    pub attachments: usize,
    pub attachments_full: usize,
    /// Rigged meshes worn, and their triangles at the level of detail
    /// built, for every avatar and for those drawn in full.
    pub rigged: usize,
    pub rigged_triangles: u64,
    pub rigged_triangles_full: u64,
    /// Triangles of every worn object of the avatars drawn in full.
    pub worn_triangles_full: u64,
    /// Camera target, without identifying it. Count the requested and
    /// bound source levels separately so a fallback is visible in profiles.
    pub focus_full: bool,
    pub focus_meshes: usize,
    pub focus_high_requested: usize,
    pub focus_high_bound: usize,
    /// Rendering complexity: the sum over the avatars, the largest, and
    /// the avatars it is known for.
    pub complexity_total: u64,
    pub complexity_max: u32,
    pub complexity_known: usize,
    /// Animations playing on the posed skeletons, and the most on one.
    pub animations: usize,
    pub animations_max: usize,
}

pub struct Scene {
    /// Aurora Weather: the lying snow's detail texture.
    pub snow_detail: snow_detail::SnowDetail,
    /// Enhanced water's foam texture (water_foam.rs).
    pub water_foam: water_foam::WaterFoam,
    /// The round beam of the photo mode's spots and softboxes (light_beam.rs).
    pub light_beam: light_beam::LightBeam,
    /// Aurora Weather: the snow gathered on the avatars near the camera.
    pub avatar_snow: avatar_snow::AvatarSnow,
    /// Enhanced water: the avatars near the camera wet where they were in
    /// the water.
    pub avatar_wet: avatar_wet::AvatarWet,
    /// Aurora Weather: the feet watched for footprints in the snow.
    pub snow_trails: snow_trail::SnowTrails,
    auto_hover: auto_hover::AutoHover,
    remote_soles: auto_hover::RemoteSoles,
    foot_scope: foot_scope::Scope,
    foot_support: foot_support::FootSupport,
    sculpt_watch: Option<sculpt_watch::SculptWatch>,
    /// Optional local-only diagnostic toggle, exposed in Hover Height by
    /// AURORA_TEST_NEUTRAL_POSE, initially off. Keep evaluating the real motion controller
    /// while displaying the exact shaped rest skeleton used by auto hover.
    pub neutral_pose_test: Option<bool>,
    pub jobs: Jobs,
    job_rx: crossbeam_channel::Receiver<JobResult>,
    geoms: FastMap<GeomKey, GeomEntry>,
    flexibles: FastMap<usize, flexible::State>,
    /// The plane (point, normal) of the mirror the last frame drew, for the
    /// flexible prims only it shows (flexible.rs).
    pub mirror_plane: Option<(Vec3, Vec3)>,
    /// The enhanced water's settings and clock this frame, for the flexible
    /// prims the water moves (flexible.rs `FlexiWater`).
    pub flexi_water: Option<(aurora_render::WaterEffects, f32)>,
    /// Grass tufts drawn, and the terrain they were placed on (plants.rs).
    grass: HashMap<usize, plants::GrassBuilt>,
    pub textures: TextureStreamer,
    pub meshes: MeshStreamer,
    pub materials: MaterialStreamer,
    /// Legacy materials (normal / specular maps, alpha mode) by material id.
    pub legacy_mats: legacy_mat::LegacyMaterials,
    pub avatar_lib: Arc<AvatarLibrary>,
    pub gpu: Vec<ObjGpu>,
    regions: HashMap<u64, RegionGpu>,
    water: water::WaterGpu,
    water_effects: water_effects::Effects,
    /// The land round the camera, coarse, for the far sea and the water
    /// under it, and what the water was last left out for, with the
    /// cells whose land was drawn.
    land_map: land_map::LandMap,
    /// (with the far land drawn, and the cells of the map that were)
    buried_for: Option<(BuriedFor, Option<land_map::FarDrawn>, Vec<bool>)>,
    /// Ban lines of the parcel we may not enter.
    pub banlines: banlines::BanLines,
    /// The easter egg's cat and its circle (`crate::oiia`).
    pub spinning_cat: spinning_cat::SpinningCat,
    pub portals: portals::Portals,
    pub particles: particles::ParticleManager,
    /// Bundled swimming fallback for our own rendering only. Its private ID
    /// is never sent in AgentAnimation; remote viewers receive a real asset.
    pub movement_preview: Option<crate::world::PlayingAnimation>,
    /// Skeletons whose animations are paused while something they carry is
    /// selected (build/anim_pause.rs), set by the app each frame.
    pub paused_skeletons: HashSet<Uuid>,
    /// Every skeleton holds its pose: the photo mode's frozen world.
    pub pause_all_skeletons: bool,
    pub ik_edit: ik::EditRequest,
    /// The animation editor's requests on other avatars than ours: Person B
    /// of its couple mode.
    pub ik_edit_others: HashMap<Uuid, ik::EditRequest>,
    pub poser: HashMap<Uuid, Arc<crate::ik_edit::poser::SubjectPose>>,
    /// Follow receipt clocks instead of the Legacy Viewer's activation / pause clock.
    pub synchronize_animations: bool,
    /// LiveMesh's elbow and knee bend of our avatar (`anim::PreviewBend`).
    pub preview_bend: anim::PreviewBend,
    /// Session-only keyframe animation rate for every avatar and animesh.
    pub animation_speed: f32,
    /// Session-only slow motion on our avatar (the Legacy Viewer's 0.2 factor).
    pub slow_motion_animations: bool,
    pub ground_avatar_feet: bool,
    pub ground_feet_while_moving: bool,
    pub ground_feet_max_height: f32,
    /// Dynamic ground sit (anim/ground_sit.rs), with or without Aurora feet.
    pub ground_sit_height: bool,
    pub ground_sit_max_height: f32,
    /// Dynamic ground sit's experimental hand, knee and back fits.
    pub ground_sit_experimental_limbs: bool,
    /// Verified native Movelock standing pose, not a manually requested seat.
    pub(crate) ground_feet_native_stand: bool,
    /// Current movement input/AO semantics, before simulator velocity arrives.
    pub(crate) ground_feet_own_moving: bool,
    /// Avatar rendering complexity by avatar id (complexity.rs).
    pub avatar_complexity: HashMap<Uuid, u32>,
    /// Avatars over RenderAvatarMaxComplexity: grey silhouettes, no attachments.
    pub too_complex: std::collections::HashSet<usize>,
    parcel_visibility_version: u64,
    photo_isolation_version: u64,
    /// The moment of a strobe's recording the frame shows (replay.rs), and the
    /// avatars flagged as gone for it.
    replay: Option<replay::Replay>,
    replay_flagged: Arc<[Uuid]>,
    /// Which avatars were drawn in full in the picture without them.
    replay_full: Vec<(usize, Uuid, bool)>,
    /// The avatars of the frame, by their place among the objects, while a strobe's
    /// picture is made.
    replay_crowd: Vec<(usize, Uuid)>,
    /// The avatars recorded, or whose recording shows: always posed, and drawn
    /// in full.
    pub strobe_subjects: Arc<[Uuid]>,
    /// Their places among the objects, as of the last sync.
    strobe_slots: Vec<usize>,
    studio_visible: bool,
    /// The frame's water clock (FrameParams::time), for the camera's
    /// waterline the blended faces are split at (`build_lists`).
    pub water_clock: f32,
    studio_roots: Vec<Uuid>,
    pub studio_stage: avatar_studio::Stage,
    /// Aurora Weather's tumbleweeds (their own meshes and records).
    pub tumbleweeds: tumbleweeds::Tumbleweeds,
    /// Aurora Weather's light pillars: the lamps that have one.
    pub light_pillars: light_pillars::LightPillars,
    /// Aurora Weather's wind at the camera (m/s, as sheltered as we are),
    /// None without it: the flexis feel it instead of the region's.
    pub weather_wind: Option<Vec3>,
    /// Aurora Weather's debris pictures (the user's image files).
    pub debris_textures: debris_textures::DebrisTextures,
    pub studio_pose: crate::avatar_studio::Pose,
    pub studio_floor_offset: f32,
    pub studio_hover_height: f32,
    /// The kinds of objects not drawn (Advanced › Rendering types), set by
    /// the app at each frame, and those the objects were last flagged for.
    pub hidden_types: render_types::Hidden,
    /// Planet curvature's radius (m), None for the flat regions: the void
    /// water reaches the horizon and is drawn finely enough to bend.
    pub planet_radius: Option<f32>,
    hidden_types_applied: render_types::Hidden,
    /// `hidden_types.unloaded` the objects were last synced for: a change
    /// syncs every object again, to drop or load what it covers.
    objects_unloaded: bool,
    /// The instant a photo drawn in several frames shows
    /// (`snapshot::Hold`): the sync places and moves what it visits at it,
    /// not at the clock's.
    pub held_at: Option<Instant>,
    /// The instant the arriving objects fade at (`edge_fade::arrivals_at`).
    pub arrivals_at: Option<Instant>,
    /// The avatars and linksets chosen for the photo, every prim and
    /// attachment, outlined while choosing (`snapshot::isolate`).
    pub photo_marks: std::collections::HashSet<usize>,
    /// The avatar whose part the poser shows (its object index): its body
    /// and what it wears go to `part_faces`, the part kept on its skinned
    /// faces by the frame's `part_joints`.
    pub poser_part: Option<usize>,
    /// LiveMesh's Fit lab clipping map: the avatars it is drawn on (object
    /// indices) and the garments' objects; their faces go to `fit_garment`
    /// and the other skinned faces of those avatars to `fit_body`.
    pub fit_clip: Option<(HashSet<usize>, HashSet<usize>)>,
    /// Whether the last lists drew any of that avatar's skinned faces (its
    /// body or a rigged mesh): without, the poser keeps the bone outline.
    pub poser_part_skinned: bool,
    /// The avatar an inventory drag would give to, and what it wears,
    /// outlined like the photo's (`mark_give_target`, #991).
    give_marks: (Option<usize>, std::collections::HashSet<usize>),
    rlva_silhouettes: std::collections::HashSet<usize>,
    /// Objects the sync visits: moving, changed, pending (sync_sets.rs).
    sets: SyncSets,
    /// Transforms placed this frame (parents of the next levels).
    xf_cache: XfCache,
    /// Anchors of what the GPU places (worn objects, rigged meshes), and
    /// the joint boxes of the rigged geometries it poses.
    anchors: anchors::Anchors,
    joint_boxes: anchors::JointBoxes,
    /// Palettes posed by this frame's `update_poses`, uploaded with their
    /// anchors once the sync has placed their owners.
    posed_slots: Vec<usize>,
    /// Objects whose GPU hair-physics tag (`DrawRecord::identity[1]`) changed
    /// once mesh bounds or alpha textures finished streaming.
    hair_record_sync: Vec<(usize, hair_physics::HairKind)>,
    /// Late inventory or root names may change the palette of every link.
    attachment_rebind: Vec<(usize, Uuid)>,
    /// Earliest retry for worn roots whose name has not arrived.
    hair_name_requests: FastMap<Uuid, Instant>,
    next_hair_name_batch: Instant,
    /// Cached outdoor wind exposure (`0.06` indoors under cover, `1.0` outdoors) per avatar,
    /// refreshed at most every 500 ms so region wind gently moves outdoor hair at ~0 CPU cost.
    hair_wind_exposure: FastMap<Uuid, (f32, Instant)>,
    /// Reusable scratch list of active Enhanced avatar roots for `update_avatar_colliders`.
    enhanced_roots_tmp: Vec<(Uuid, Vec3)>,
    touched_tmp: Vec<usize>,
    /// When each material last changed: only its own users are rebuilt.
    pub(crate) mat_changes: mat_changes::MatChanges,
    mat_changed_tmp: Vec<Uuid>,
    /// New requests and ordinary releases, oldest first (key, frame).
    geom_zero: VecDeque<(GeomKey, u32)>,
    /// Already drawn and now unbound, on cards with a smaller cache.
    idle_geometry: geometry_cache::IdleGeometry,
    /// Geometries still being built or downloaded.
    geom_pending: usize,
    retired_preview_meshes: HashSet<Uuid>,
    preview_appearances: HashMap<Uuid, blender_live::Appearance>,
    preview_images: HashMap<Uuid, blender_live::ImageSlot>,
    /// Objects by base texture slot of their faces, as (slot, object):
    /// faces are classified when built, and when a slot changes alpha
    /// class only the faces using it are classified again.
    slot_users: std::collections::BTreeSet<(u32, u32)>,
    alpha_changes_tmp: Vec<u32>,
    /// `rebuild_reslotted`'s list, kept for its room.
    reslotted_tmp: Vec<Uuid>,
    /// Main-thread time a frame gives to the full syncs that can wait
    /// (new objects, geometry bound, faces rebuilt; the others wait in the
    /// backlog, sync_sets.rs) and to what the jobs have finished. Set for each
    /// frame by `share_frame`.
    share: arrival_share::ArrivalShare,
    /// Geometries freed this frame: their picking triangles are released
    /// off the main thread.
    geom_trash: jobs::Trash<Arc<GpuGeom>>,
    /// Bounds of the objects for the hover search, and its kept answer
    /// (hover.rs).
    pick: hover::PickIndex,
    /// Drawn world volumes with the Ignore Object click action.
    ignored_draws: FastSet<usize>,
    pub hover: hover::HoverCache,
    /// Our own HUD objects with a geometry, in index order, as
    /// `build_huds` found them for the HUD view of the frame: what a HUD
    /// pick looks at.
    hud_own: Vec<usize>,
    /// Exact picking tests done since the hover search last took them
    /// (profile).
    exact_tests: hover::ExactTests,
    /// Depth of `AURORA_HOVER_CHECK` reference searches (hover.rs, picking.rs):
    /// while above 0 their exact tests stay linear, every triangle in turn,
    /// never through a hierarchy and never asking for one to be built.
    linear_depth: std::sync::atomic::AtomicU32,
    /// A demo benchmark asked for its pick build admission pause to end
    /// when the current build release completes
    /// (`request_restore_pick_slots`, picking.rs): whether one is
    /// pending, and how many already-queued build releases complete
    /// before the one it is tied to.
    restore_pick_slots_pending: std::sync::atomic::AtomicBool,
    restore_pick_slots_skip: std::sync::atomic::AtomicU32,
    /// Slots of removed objects whose GPU state is still to be released,
    /// oldest first, and whether a slot is among them.
    removals: VecDeque<usize>,
    removal_pending: Vec<bool>,
    /// Joint boxes of the system avatar meshes, all parts merged (posed
    /// avatar spheres).
    system_bounds: Vec<animesh::JointBounds>,
    /// Objects visited by the CPU lists this frame (reused).
    visit_tmp: Vec<(usize, bool)>,
    /// Objects whose faces were built since the lists were last made, or
    /// that have just grown on screen (`growth_watch`): the size of their
    /// textures on screen is noted at once.
    fresh_usage: FastSet<usize>,
    growth_watch: growth_watch::GrowthWatch,
    /// Avatars whose bake slots shown by their attachments (`bom_mask`)
    /// may have changed: something they wear changed, arrived or left.
    bom_stale: FastSet<usize>,
    /// Those bake slots, found for the avatars the apply step of this
    /// frame's sync gives a full sync (`bom_masks_due`); empty outside it.
    bom_ready: FastMap<usize, u64>,
    /// What the lists look for in each object slot (list_index.rs).
    list_index: list_index::ListIndex,
    /// Worn objects that reach far from their wearer's body (worn_reach.rs).
    worn_reach: sync_sets::IndexSet,
    /// Objects with light parameters (kept by `sync_object`, which sees every
    /// object when it arrives and on each update): the light list reads
    /// these instead of every object each frame. May hold removed indices;
    /// readers check the object again.
    pub light_objects: std::collections::BTreeSet<usize>,
    /// Texture each projector of the frame's light list holds (object
    /// index: texture, slot), see `lights.rs`.
    light_textures: HashMap<usize, (Uuid, u32)>,
    /// The lights of the reflection probes' captures (`lights.rs`).
    probe_lights: lights::ProbeLights,
    /// The light list's working buffers, empty between frames: the list is
    /// built in their room instead of new ones each frame (`lights.rs`).
    light_scratch: lights::Scratch,
    /// The projectors that cast shadows (`lights.rs`).
    spot_shadows: lights::SpotShadowSlots,
    /// The world's `light_textures` and `spot_shadows` while the Avatar Studio
    /// is on screen (`light_stage`).
    world_lights: Option<lights::WorldLights>,
    /// Rain prototype: the terrain's heights around the camera
    /// (`rain_ground.rs`).
    rain_ground: rain_ground::RainGroundCache,
    /// Aurora Weather's fog: the ground it pools on (`fog_ground.rs`).
    fog_ground: fog_ground::FogGroundCache,
    /// Objects flagged as mirrors by their last sync, for `find_mirror`: as
    /// for the lights, it may hold removed indices and readers check `mirror`.
    mirror_objects: std::collections::BTreeSet<usize>,
    /// When the objects a move of their own holds out of the rain's shelter
    /// map come back into it (shelter_hold.rs).
    shelter_holds: shelter_hold::Holds,
    /// Detailed Build selection: draw each prim's mesh as a wireframe
    /// (object index -> root colour).
    pub selection_wire: HashMap<usize, bool>,
    /// Apply world or HUD scene depth to Build's object highlights.
    selection_occlusion: bool,
    /// Outlined prims, including invisible faces (object index -> root color).
    pub selection_contours: HashMap<usize, bool>,
    /// Four cached levels held only for the mesh currently being inspected.
    inspected_mesh: Option<Uuid>,
    /// Temporary build-tool overrides, never saved or sent to the simulator.
    mesh_lod_overrides: HashMap<crate::world::objects::ObjKey, u8>,
    mesh_lod_resets: HashMap<crate::world::objects::ObjKey, mesh_inspection::LodReset>,
    /// Selected texture-entry bits for each prim; all 45 TE slots must fit.
    pub selection_faces: HashMap<usize, u64>,
    /// The faces of `selection_faces` picked in the build tool's Select face
    /// mode, which also get the face-select pattern (`face_pattern.rs`).
    pub pattern_faces: HashMap<usize, u64>,
    /// The face-select pattern's texture, held once a face showed it.
    face_pattern: face_pattern::Texture,
    selection_changed: Option<Instant>,
    /// Far avatars drawn as pictures (RenderAvatarMaxNonImpostors).
    impostors: impostors::Impostors,
    /// The avatars the last lists drew as impostors, by object index.
    far_avatars: FastMap<usize, impostors::Far>,
    /// When each skeleton was last posed (an impostor keeps its pose
    /// between pictures).
    posed_at: FastMap<Uuid, Instant>,
    /// Skeletons another view shows moving (Inspect's 3D): posed every frame,
    /// however far they are.
    pub watched: HashSet<Uuid>,
    /// The 3D drawing is paused this frame (gaming mode, busy_pause.rs,
    /// `App::scene_paused`): nobody's skeleton is shown, so only ours and
    /// the watched ones are posed, as the avatars past the draw distance.
    pub drawing_paused: bool,
    /// The skeletons posed in this frame, by object index.
    posed_now: FastSet<usize>,
    /// AURORA_SYNC_CHECK: impostor pictures taken, and those taken with a
    /// pose of an earlier frame (must stay 0), logged every 10 s.
    picture_check: (u64, u64, Option<Instant>),
    /// Avatars still loading (clouds).
    loading: loading::Loading,
    loading_logos: loading_logo::LoadingLogos,
    /// The points of the studio's bokeh lights.
    bokeh_lights: bokeh_lights::BokehLights,
    /// The rez effect of objects and avatars appearing (rez.rs).
    pub rez: rez::Rez,
    /// The objects whose level of detail is fading (lod_fade.rs).
    pub lod_fade: lod_fade::LodFades,
    /// Holds the generated levels of detail back while the scene loads.
    lod_hold: lod_hold::LodHold,
    /// The bakes drawn: the last good one while a new one loads.
    shown_bakes: shown_bakes::ShownBakes,
    /// Hide loading avatars (shown as clouds) until they are complete.
    pub hide_loading: bool,
    /// Progress bars under the names of loading avatars.
    pub loading_bars: bool,
    /// Lights worn by avatars light the scene (LLPipeline::
    /// sRenderAttachedLights; off by the photo's light).
    pub attached_lights: bool,
    /// Surface area of the generated sculpts (attachment area limit).
    pub sculpt_area: HashMap<GeomKey, f32>,
    /// The swept grid's area of generated prims and sculpts, and the large
    /// surface protection that reads it (surface_area.rs).
    grid_area: HashMap<GeomKey, f32>,
    pub surface_protection: surface_area::Protection,
    /// The rigged meshes a left click acts on (drawn.rs; none by default).
    pub rigged_clicks: drawn::RiggedClicks,
    surface_measured: HashMap<usize, surface_area::Measure>,
    surface_hidden: std::collections::HashSet<usize>,
    /// How many geometries were measured at the last look for objects not
    /// measured yet (surface_area.rs).
    surface_scanned: usize,
    /// LOD triangle counts by prim shape (complexity.rs).
    prim_triangles: std::sync::RwLock<complexity::PrimTriangles>,
    /// Attachment surface area of each avatar (m², RenderAutoMuteSurfaceAreaLimit).
    pub avatar_area: HashMap<Uuid, f32>,
    complexity_rules: u64,
    /// Debug "Show transparency": Some(rigged faces too).
    debug_alpha: Option<bool>,
    /// Build is open with Select invisible objects on: every pick takes
    /// every face, invisible ones and texture holes included (`picking.rs`,
    /// `set_pick_transparent`).
    build_transparent: bool,
    /// Build is open with the Grab tool, whose own click always takes every
    /// face (`set_pick_transparent`).
    grab_transparent: bool,
    /// The lens draws discs this frame: the lights are listed for it
    /// (`DrawLists::lens_lights`, lens_lights.rs).
    pub lens_lights: bool,
    beacon_highlights: HashSet<usize>,
    pub beacon_markers: Vec<(Vec3, crate::world::beacons::Kind)>,
    /// The lights' boxes while Beacons > Bounding boxes for lights is on.
    pub light_boxes: Vec<crate::world::beacons::LightBox>,
    land_overlays: world_overlays::LandOverlays,
    /// Dev Toolbox R3: every face tinted by the pass it is drawn in.
    pass_view: bool,
    /// Culling view of the last lists (debug overlay).
    pub last_cull: Option<CullView>,
    complexity_at: Option<Instant>,
    complexity_max: u32,
    /// Avatars (slot, id) still to refresh in this complexity round, and
    /// how many per frame (complexity.rs).
    complexity_round: Vec<(usize, Uuid)>,
    complexity_slice: usize,
    /// Full avatars, including our own. Adaptive rendering favours those in view.
    pub max_avatars: usize,
    /// While Autotune limits the crowd: the avatars (slots) the user
    /// keeps in full, set to always render fully or friends when friends
    /// are always shown fully, drawn in full anyway among the nearest
    /// `avatar_keep_full_within` (the user's own limit). The Legacy Viewer's
    /// Autotune spares them too (LLVOAvatar::updateTooSlow). Empty, and 0,
    /// otherwise.
    pub avatar_keep_full: std::collections::HashSet<usize>,
    pub avatar_keep_full_within: usize,
    /// The distance within which `stats.avatars_within` counts the avatars
    /// (m, 0 for none).
    pub avatar_count_radius: f32,
    /// Build reflection draw lists (planar reflections enabled).
    pub reflections: bool,
    /// Camera vertical field of view (LOD scaling).
    pub fov_y: f32,
    /// Sky / water textures: (id, slot).
    env_tex: [(Uuid, u32); 6],
    /// Index of the agent avatar (always drawn).
    pub agent_idx: Option<usize>,
    /// FirstPersonAvatarVisible while in mouselook; None otherwise.
    pub first_person: Option<bool>,
    rlva_render_state: (Option<Uuid>, bool, bool),
    /// The glTF materials `@setcam_textures` covers (`rlva_pbr_snapshot`).
    rlva_pbr_covered: HashSet<Uuid>,
    pub lists: DrawLists,
    pub creation_preview: creation_preview::CreationPreview,
    pub build_hologram: build_hologram::BuildHologram,
    pub physics_shapes: physics_shapes::PhysicsShapes,
    pub stats: SceneStats,
    /// AURORA_STILL_CHECK: what changes while the picture should stand still.
    pub still: Option<still_check::StillCheck>,
    /// AURORA_SYNC_CHECK: what the sync visits, and what comes of it.
    sync_check: Option<sync_check::SyncCheck>,
    /// AURORA_SYNC_SLOW: the limit above which a frame's sync is detailed.
    sync_slow: Option<f32>,
    /// HUD attachments of our avatar and what places them besides their
    /// own updates (screen aspect, local zoom and offset): they are placed
    /// again when it changes, not at each frame.
    hud_roots: FastMap<usize, (Uuid, [f32; 5])>,
    hud_roots_tmp: Vec<(usize, Uuid, [f32; 5])>,
    /// When the last sync ran (the rounds of the detail level checks).
    last_sync: Option<Instant>,
    frame: u32,
    /// Once a session has ended, until the next world: from when on the login
    /// screen gives the card its meshes back (rest.rs).
    meshes_leave: Option<Instant>,
    pub lod_factor: f32,
    /// 0 for ordinary detail, 1 for modest hardware, 2 under VRAM pressure.
    pub(crate) geometry_pressure: u8,
    detail_return: geometry_budget::DetailReturn,
    geometry_watch_distance: f32,
    /// Keep glTF colour and coverage when its lighting and extra maps are off.
    pub pbr_enabled: bool,
    /// The poor levels of detail of meshes are replaced by generated ones
    /// (the "Repair poor levels of detail" setting, `meshes.rs`), within
    /// an error sized for a screen of `screen_height` pixels. Changed with
    /// `set_lod_options`, which has what is drawn follow.
    pub lod_repair: bool,
    /// A dense high level is drawn from lighter generated versions while
    /// the object is small enough on screen (`high_band`; the "Lighten dense
    /// meshes seen from a distance" setting). Changed with
    /// `set_lod_options`.
    pub lod_lighten: bool,
    /// What an avatar wears is drawn as uploaded while the avatar stands
    /// closer than this, in metres at a field of view of 60° (`worn_far`;
    /// the "Keep what avatars wear as uploaded up close" setting and its
    /// distance). None: from its lighter version at any distance. Changed
    /// with `set_lod_options`.
    pub worn_near: Option<f32>,
    pub screen_height: f32,
    /// RenderTreeLODFactor (`tree_detail.rs`).
    pub tree_lod_factor: f32,
    pub draw_distance: f32,
    /// Objects fade there (edge_fade.rs).
    pub edge_fade: edge_fade::EdgeFade,
    /// And fade in when they arrive.
    arrivals: edge_fade::Arrivals,
    last_origin: Option<(u32, u32)>,
    blend_tmp: Vec<blend_order::BlendEntry>,
    pub anims: anim::AnimStreamer,
    object_signals: FastMap<Uuid, animesh::Signals>,
    /// World and interface sounds.
    pub sounds: sounds::SoundManager,
    /// How muffled each world sound is behind walls (sound_occlusion.rs).
    sound_occlusion: sound_occlusion::SoundOcclusion,
    /// The reverb of the surroundings (sound_reverb.rs).
    pub sound_reverb: sound_reverb::SoundReverb,
    /// Environment settings assets (the EEP default day).
    pub settings: settings::SettingsStreamer,
    /// Landmark asset fetches done, for `World::landmarks` (the app passes
    /// them on).
    pub landmark_results: Vec<aurora_net::FetchResult>,
    pub(crate) export_originals: textures::ExportOriginals,
    palette_slots: FastMap<Uuid, u32>,
    palette_free: Vec<u32>,
    /// Once after a skeleton leaves, clear its weather marks if the
    /// slot has not already been taken by a new owner or mover.
    palette_retired: bool,
    /// Seed history on allocation and on the first animated pose. Movers
    /// wait until `palettes` holds them (anchors.rs).
    palette_fresh: Vec<usize>,
    palette_count: u32,
    palettes: Vec<[[f32; 4]; 4]>,
    pub live_morphs: live_morphs::LiveMorphs,
    /// Avatar body physics: which avatars move, and their motions.
    pub body_physics: body_physics::Config,
    physics_rig: Option<Arc<body_physics::PhysicsRig>>,
    physics: FastMap<Uuid, body_physics::BodyPhysics>,
    avatar_colliders: FastMap<Uuid, avatar_collisions::AvatarCollider>,
    last_palette_gc: Instant,
    /// Periodic streaming summary in the log.
    last_diag: Instant,
    /// The renderer's staging memory, given to the geometry jobs.
    staging: Option<Arc<aurora_render::StagingPool>>,
    /// Geometry whose staged data is not copyable yet (next frame).
    geom_waiting: Vec<(GeomKey, jobs::PreparedGeom, f32)>,
    /// The other buffer of `geom_waiting`, empty: each frame the list is
    /// rebuilt into it, so neither grows again from nothing (with the
    /// system allocator, that growth queued the main thread behind the
    /// jobs during bursts of results).
    geom_waiting_spare: Vec<(GeomKey, jobs::PreparedGeom, f32)>,
    /// Geometry held back by `AURORA_DEBUG_GEOM_DELAY` until its time.
    geom_delayed: VecDeque<(Instant, GeomKey, jobs::PreparedGeom, f32)>,
    /// Arena ranges of the shapes let go without the renderer at hand
    /// (`change_store`: the frame holds it while the login button is
    /// clicked), given back by the next `process_results`.
    left_faces: Vec<MeshAlloc>,
    /// Times the assets came from another store (`change_store`): the number
    /// a sculpt's job carries as its build, so that a shape made from a map
    /// of the grid left is not taken.
    store_changes: u64,
    /// Streaming time of the frame by part (AURORA_PROFILE `s_*`), taken by
    /// the frame profile at the end of the frame.
    pub parts: crate::frame_profile::Parts,
    /// Rest skeleton (shape + joint offsets of worn meshes) per skeleton owner.
    skeletons: FastMap<Uuid, AvatarSkeleton>,
    /// Background-decoded strided chest mesh vertices for hair chest fitting.
    chest_decode_cache: ChestDecodeCache,
    /// Scratch for comparing the current mesh IDs and skin revisions.
    skeleton_bindings: Vec<(Uuid, u64)>,
    /// Rigged extents per joint of each animated object (anim_box.rs).
    rig_extents: FastMap<Uuid, anim_box::RigExtents>,
    /// This frame's animated box of each animated object, which the
    /// detail level of its rigged meshes is judged by (anim_box.rs).
    anim_boxes: FastMap<Uuid, anim_box::AnimBox>,
    /// Skeleton owner of each object listed in a cached skeleton's members.
    skeleton_member_of: FastMap<usize, Uuid>,
    /// Playing motions and held pose per skeleton owner. Box the controller
    /// once so handing it to a pose worker and back moves only a pointer.
    motions: FastMap<Uuid, Box<anim::Controller>>,
    /// Retain the allocation between frames. Each job also carries
    /// its physics inputs by value.
    pose_work: Vec<PoseWork>,
    /// Next rest-to-pose matrices by job. The previous frame's matrices
    /// stay readable by all support traces until the workers finish.
    attachment_poses: Vec<Vec<Mat4>>,
    /// The skeleton owners visited by `update_poses`, same.
    pose_owners: Vec<(Uuid, u32)>,
    /// Skin bindings uploaded to the GPU: the default skeleton first (system
    /// avatar), then each rigged mesh (by asset id).
    skin_binds: skin_binds::SkinBinds,
}

/// What an object asks of its mesh's download (`MeshStreamer::need`).
#[derive(Clone, Copy)]
struct MeshNeed {
    /// Rank in pixels, discounted for scenery outside both views.
    px: f32,
    /// Worn by our avatar, or a HUD.
    own: bool,
    high: meshes::HighView,
}

/// Camera data used for culling and LOD.
#[derive(Clone, Copy)]
pub struct CullView {
    pub planes: [Vec4; 6],
    /// The second camera (app/second_camera.rs), when its window shows our
    /// avatar: what either view sees is in view, and what it sees is as
    /// detailed as its own camera needs (`detail_distance`, `pixel_size`).
    pub second: Option<SecondView>,
    pub eye: Vec3,
    pub screen_height: f32,
    pub tan_half_fov: f32,
    /// Pixels per radian (LLDrawable::sCurPixelAngle), for the textures'
    /// sizes (`texture_importance`).
    pub pixel_angle: f32,
    /// What `texture_importance` reads of the camera: its view direction,
    /// the cosine of half its widest field (LLViewerCamera's
    /// mCosHalfCameraFOV) and whether it moves too fast for the boost.
    /// Without `with_texture_camera` nothing is important to the camera.
    pub forward: Vec3,
    pub cos_half_fov: f32,
    pub camera_fast: bool,
}

impl CullView {
    pub fn new(view_proj: Mat4, eye: Vec3, screen_height: f32, fov_y: f32) -> CullView {
        CullView {
            planes: Self::frustum_planes(view_proj),
            second: None,
            eye,
            screen_height,
            tan_half_fov: (fov_y * 0.5).tan(),
            pixel_angle: screen_height / fov_y.max(1e-3),
            forward: Vec3::ZERO,
            cos_half_fov: 1.0,
            camera_fast: true,
        }
    }

    /// The camera as `texture_importance` reads it: view direction, window
    /// aspect (the widest half field, cos(0.5 x fov x max(1, aspect)) as
    /// LLViewerCamera::updateCameraLocation) and whether it moves fast.
    pub fn with_texture_camera(mut self, forward: Vec3, aspect: f32, fast: bool) -> CullView {
        let half = (self.tan_half_fov.atan() * aspect.max(1.0)).min(std::f32::consts::PI);
        self.forward = forward.normalize_or_zero();
        self.cos_half_fov = half.cos();
        self.camera_fast = fast;
        self
    }

    /// The second camera of this frame (`second`): its view and projection,
    /// its eye and vertical field of view, and its picture's height.
    pub fn with_second(mut self, view: Mat4, proj: Mat4, eye: Vec3, fov_y: f32, size: [u32; 2]) -> CullView {
        self.second = Some(SecondView::new(&self, view, proj, eye, fov_y, size));
        self
    }

    /// The side and near planes of a view (reverse-Z infinite: the near
    /// plane is r3 - r2, no far plane, the sixth accepts all).
    pub fn frustum_planes(view_proj: Mat4) -> [Vec4; 6] {
        let m = view_proj.transpose();
        let r0 = m.x_axis;
        let r1 = m.y_axis;
        let r2 = m.z_axis;
        let r3 = m.w_axis;
        let norm = |p: Vec4| p / p.truncate().length().max(1e-6);
        [
            norm(r3 + r0),
            norm(r3 - r0),
            norm(r3 + r1),
            norm(r3 - r1),
            norm(r3 - r2),
            Vec4::new(0.0, 0.0, 0.0, 1.0),
        ]
    }

    /// The same seen from anywhere on a lens of `radius` metres around the eye, focused
    /// `focus` metres away: what one of its points sees beside the view is in it too.
    pub fn through_lens(mut self, radius: f32, focus: f32) -> CullView {
        // A point aside by `d` sees at the depth z what the middle does, aside by
        // d (1 - z / focus): each side is as much farther out, the more the farther.
        let ahead = self.planes[4].truncate();
        let turn = radius / focus.max(1e-3);
        for side in &mut self.planes[..4] {
            let out = side.truncate() + ahead * turn;
            let out = out.extend(side.w + radius - turn * ahead.dot(self.eye));
            *side = out / out.truncate().length().max(1e-6);
        }
        self
    }

    #[inline]
    pub fn sphere_visible(&self, c: Vec3, r: f32) -> bool {
        sphere_inside(&self.planes, c, r) || self.second_sees(c, r).is_some()
    }

    /// The second camera, when the sphere is in its view.
    #[inline]
    pub fn second_sees(&self, c: Vec3, r: f32) -> Option<&SecondView> {
        self.second.as_ref().filter(|s| sphere_inside(&s.planes, c, r))
    }

    /// `pixel_size` in the main camera's view alone; None out of it.
    pub fn main_pixel_size(&self, c: Vec3, r: f32) -> Option<f32> {
        sphere_inside(&self.planes, c, r).then(|| projected_size(c.distance(self.eye), r, self.tan_half_fov, self.screen_height))
    }

    /// `sphere_visible` of an upright box: outside once its corner farthest
    /// along a plane's normal is.
    #[inline]
    pub fn box_visible(&self, min: Vec3, max: Vec3) -> bool {
        let inside = |planes: &[Vec4; 6]| {
            planes.iter().all(|p| {
                let n = p.truncate();
                (n * min).max(n * max).element_sum() + p.w >= 0.0
            })
        };
        inside(&self.planes) || self.second.as_ref().is_some_and(|s| inside(&s.planes))
    }

    /// Approximate projected diameter in pixels: the larger of the two
    /// views when the second camera sees the sphere (in its picture's
    /// pixels).
    #[inline]
    pub fn pixel_size(&self, c: Vec3, r: f32) -> f32 {
        let px = projected_size(c.distance(self.eye), r, self.tan_half_fov, self.screen_height);
        self.second_sees(c, r).map_or(px, |s| {
            px.max(projected_size(c.distance(s.eye), r, s.tan_half_fov, s.screen_height))
        })
    }
}

/// The distance from `eye` at which a sphere would need the detail it
/// needs now (`lod_for`, `high_band`): its distance from the eye, or less
/// when the second camera sees it closer (its distance there, times
/// `SecondView::lod_scale`). The main camera flown far off left our avatar
/// at its lowest level in the second camera's close-up (#6890).
#[inline]
pub(super) fn detail_distance(eye: Vec3, second: Option<&SecondView>, c: Vec3, r: f32) -> f32 {
    let d = c.distance(eye);
    match second {
        Some(s) if sphere_inside(&s.planes, c, r) => d.min(c.distance(s.eye) * s.lod_scale),
        _ => d,
    }
}

/// `detail_distance` of what an avatar at `at` wears. The second camera
/// also counts when it sees the body as posed (`ObjGpu::posed_sphere`):
/// a mesh's joint positions can carry the head out of the sphere around the
/// avatar's root (#6900). The distance stays the root's, as for the main
/// camera (LLVOVolume::calcLOD).
fn worn_distance(eye: Vec3, second: Option<&SecondView>, at: Vec3, posed: Option<(Vec3, f32)>) -> f32 {
    let d = detail_distance(eye, second, at, sync_plan::AVATAR_LOD_RADIUS);
    match (second, posed) {
        (Some(s), Some((c, r))) if sphere_inside(&s.planes, c, r) => d.min(at.distance(s.eye) * s.lod_scale),
        _ => d,
    }
}

/// The sphere is on the inner side of every plane.
#[inline]
fn sphere_inside(planes: &[Vec4; 6], c: Vec3, r: f32) -> bool {
    planes.iter().all(|p| p.truncate().dot(c) + p.w >= -r)
}

/// Diameter in pixels of a sphere of radius `r` at distance `d`.
#[inline]
fn projected_size(d: f32, r: f32, tan_half_fov: f32, screen_height: f32) -> f32 {
    (r * 2.0 / (d.max(0.1) * tan_half_fov * 2.0)) * screen_height
}

/// The second camera as the culling, the detail levels and the textures
/// read it (`CullView::second`). Aurora's own: the Second Life viewer has a
/// single camera, and its detail levels (LLVOVolume::calcLOD) and texture
/// sizes (LLFace::calcPixelArea) come from it alone.
#[derive(Clone, Copy, Debug)]
pub struct SecondView {
    pub planes: [Vec4; 6],
    pub eye: Vec3,
    /// What `texture_importance` reads of it, as `CullView`'s own.
    pub forward: Vec3,
    pub screen_height: f32,
    pub tan_half_fov: f32,
    pub pixel_angle: f32,
    pub cos_half_fov: f32,
    /// A distance from this eye times this is the distance from the main
    /// eye that needs the same detail level: the ratio of the fields of
    /// view (`lod_tan` scales by the angle, `worn_seen` by its tangent:
    /// the smaller, so neither is short of detail). The close-up's narrow
    /// lens wants more detail than its distance alone. At most 1: under a
    /// main lens zoomed narrower than the second's, a scaled distance would
    /// cross the near ramp of `lod_tan` (it squares the distance) where the
    /// second camera's own does not, and give it a coarser level than its
    /// own distance asks for. The picture's size does not count, as the
    /// window's does not for `lod_for`.
    pub lod_scale: f32,
    /// The projection's shape: the tangent of its half vertical field and
    /// its aspect, as `LodWatch` compares them from frame to frame. The
    /// cone of `cos_half_fov` does not do: it keeps the vertical field of a
    /// portrait picture, which a resize widens without changing it (#6900).
    pub lens: [f32; 2],
}

impl SecondView {
    fn new(main: &CullView, view: Mat4, proj: Mat4, eye: Vec3, fov_y: f32, size: [u32; 2]) -> SecondView {
        let fov_y = fov_y.max(1e-3);
        let main_half = main.tan_half_fov.atan();
        let tan_half_fov = (fov_y * 0.5).tan();
        let lod_scale = (fov_y / (2.0 * main_half).max(1e-3)).min(tan_half_fov / main.tan_half_fov.max(1e-6));
        let height = size[1].max(1) as f32;
        let aspect = size[0].max(1) as f32 / height;
        let half = ((fov_y * 0.5) * aspect.max(1.0)).min(std::f32::consts::PI);
        SecondView {
            planes: CullView::frustum_planes(proj * view),
            eye,
            forward: view.inverse().transform_vector3(Vec3::NEG_Z).normalize_or_zero(),
            screen_height: height,
            tan_half_fov,
            pixel_angle: height / fov_y,
            cos_half_fov: half.cos(),
            lod_scale: if lod_scale.is_finite() { lod_scale.clamp(0.0, 1.0) } else { 1.0 },
            lens: [tan_half_fov, aspect],
        }
    }
}

/// Detail level like LLVOVolume::calcLOD + computeLODDetail: distance
/// factor, near ramp, FOV scaling and LLVolumeLODGroup::getDetailFromTan.
pub fn lod_for(radius: f32, distance: f32, lod_factor: f32, fov_y: f32) -> u8 {
    let Some(tan) = lod_tan(radius, distance, lod_factor, fov_y) else {
        return 3;
    };
    if tan > 0.24 {
        3
    } else if tan > 0.06 {
        2
    } else if tan > 0.03 {
        1
    } else {
        0
    }
}

/// How far over the bound of the high level (`lod_for`'s 0.24) an object
/// is still drawn from the lighter version of a dense high level
/// (`repair::plan`): up to this many times larger on screen than where the
/// medium level leaves, one version for each doubling (`object_band`). At a
/// level of detail factor of 2 on a screen 1080 high, that is an object
/// under about 1,500 pixels. Larger, a version within the error would keep
/// nearly all the triangles of any mesh (`lod_bench --model`: 70 % of
/// dense harpoons at half the error of 750 pixels, 88 % of rigged boots).
pub const HIGH_LIGHT_BAND: f32 = (1u32 << HIGH_BANDS) as f32;

/// How many of the lighter versions an object draws, the coarsest from the
/// medium level's bound up (`AURORA_LOD_OBJECT_BANDS`, 1 to `HIGH_BANDS`):
/// 2 is the layout of before the largest objects had one, to compare.
/// Read once.
fn object_bands() -> u8 {
    static BANDS: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *BANDS.get_or_init(|| {
        std::env::var("AURORA_LOD_OBJECT_BANDS")
            .ok()
            .and_then(|v| v.trim().parse::<u8>().ok())
            .map_or(HIGH_BANDS, |n| n.clamp(1, HIGH_BANDS))
    })
}

/// The largest tangent of `lod_for` an object draws a lighter version of
/// its high level at, for `bands` versions.
fn largest_light_tan(bands: u8) -> f32 {
    0.24 * HIGH_LIGHT_BAND / f32::from(1u8 << (HIGH_BANDS - bands.clamp(1, HIGH_BANDS)))
}

/// The object is drawn at its high level, and small enough on screen for
/// the lighter version of a dense high level: within `HIGH_LIGHT_BAND` of
/// the distance the medium level starts at. Closer, the level is drawn as
/// uploaded. Aurora's own: the Legacy Viewer has one high level.
#[cfg(test)]
pub fn high_far(radius: f32, distance: f32, lod_factor: f32, fov_y: f32) -> bool {
    object_band(radius, distance, lod_factor, fov_y) > 0
}

/// The lighter versions a dense high level may have, each drawn over a
/// range of sizes on screen and made within the error of the largest
/// size of its range (`lod_error_budgets`, `worn_error_budgets`): the
/// smaller an object is drawn, the lighter its version. A single version
/// sized for the largest of them all kept, 20 m away, the triangles of a
/// worn mesh seen at 2.5 m (`lod_bench --model`: 88 % of a dense animal at
/// 5 m, 59 % at 10 m, where one version kept 99 %). Aurora's own.
pub const HIGH_BANDS: u8 = 3;

/// How many of the lighter versions of a dense high level are drawn: all
/// of them, or the first ones only (`AURORA_LOD_HIGH_BANDS`, 0 to
/// `HIGH_BANDS`; 0 draws the high levels as uploaded, 1 the single
/// version of before, for an A/B measurement). Read once.
pub fn high_bands_drawn() -> u8 {
    static DRAWN: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *DRAWN.get_or_init(|| {
        std::env::var("AURORA_LOD_HIGH_BANDS")
            .ok()
            .and_then(|v| v.trim().parse::<u8>().ok())
            .map_or(HIGH_BANDS, |n| n.min(HIGH_BANDS))
    })
}

/// The lighter version of the high level an object of `radius` at
/// `distance` draws: 0 none (as uploaded), 1 from the largest size
/// `HIGH_LIGHT_BAND` allows down to half of it, 2 down to half again, and so
/// on until the medium level takes over (`object_bands` of them).
fn object_band(radius: f32, distance: f32, lod_factor: f32, fov_y: f32) -> u8 {
    band_of_tan(lod_tan(radius, distance, lod_factor, fov_y), object_bands())
}

/// The tangents of `lod_for` at which `object_band` changes, but for the
/// high level's own bound.
fn object_band_tans() -> impl Iterator<Item = f32> {
    let bands = object_bands();
    let largest = largest_light_tan(bands);
    (0..bands).map(move |band| largest / f32::from(1u8 << band))
}

/// `object_band` from the tangent of `lod_for`, for `bands` versions.
fn band_of_tan(tan: Option<f32>, bands: u8) -> u8 {
    let largest = largest_light_tan(bands);
    match tan {
        Some(tan) if tan > 0.24 && tan <= largest => {
            // (the halvings from the largest size; the last band reaches
            // down to the medium level's bound)
            let mut band = 1;
            while band < bands && tan <= largest / f32::from(1u8 << band) {
                band += 1;
            }
            band
        }
        _ => 0,
    }
}

/// The distance an avatar is seen at, at a field of view of 60°.
fn worn_seen(distance: f32, fov_y: f32) -> f32 {
    distance * (fov_y * 0.5).tan() / 30f32.to_radians().tan()
}

/// The lighter version of the high level a rigged mesh worn by an avatar
/// draws at `distance` (`worn_far`): 1 from `near`, 2 from twice
/// `WORN_NEAR`, 3 from four times; 0 closer than `near`.
fn worn_band(distance: f32, fov_y: f32, near: Option<f32>) -> u8 {
    if !worn_far(distance, fov_y, near) {
        return 0;
    }
    let seen = worn_seen(distance, fov_y);
    (2..=HIGH_BANDS)
        .rev()
        .find(|&band| seen >= WORN_NEAR * f32::from(1u8 << (band - 1)))
        .unwrap_or(1)
}

/// The tangent `lod_for` compares to its bounds; None without a size or a
/// distance (the high level).
fn lod_tan(radius: f32, distance: f32, lod_factor: f32, fov_y: f32) -> Option<f32> {
    let mut d = distance * (1.0 - lod_factor * 0.1).max(0.01);
    let ramp = lod_factor * 2.0;
    if d < ramp && ramp > 0.0 {
        d = (d / ramp) * (d / ramp) * ramp;
    }
    d *= std::f32::consts::PI / 3.0;
    let lod_factor = lod_factor * (60f32.to_radians() / fov_y.max(0.1));
    let round = |v: f32| (v * 100.0).round() / 100.0;
    let (d, radius) = (round(d), round(radius));
    if d <= 0.0 || radius <= 0.0 {
        return None;
    }
    Some(round((lod_factor * radius) / d))
}

/// Pixels a generated level of detail may be off by, where it is drawn the
/// largest. The simplifier's error is a mean over what each vertex stands
/// for: the worst point of a level is two to three times it (measured,
/// `lod_bench`), about a pixel here.
const LOD_REPAIR_PIXELS: f32 = 0.4;

/// The generated geometries of a mesh with an error of their own: lowest,
/// low, medium, then the `HIGH_BANDS` lighter versions of the high level
/// (`MeshStreamer::budgets`).
pub const BUDGETS: usize = 3 + HIGH_BANDS as usize;

/// Pixels across of an object where `lod_for` starts to draw each of its
/// levels (lowest, low, medium, then the largest size each lighter version
/// of the high level is drawn at: `object_band`), and the pixels a metre
/// takes at a metre. At a field of view of 60°: a zoom moves the distance
/// of a level and the size on screen together.
fn lod_start_pixels(lod_factor: f32, screen_height: f32) -> ([f32; BUDGETS], f32) {
    // `lod_for` backwards: the radius over the distance at each of its bounds
    let near = (1.0 - lod_factor * 0.1).max(0.01) * std::f32::consts::PI / 3.0;
    let focal = screen_height.max(1.0) / (2.0 * 30f32.to_radians().tan());
    let largest = largest_light_tan(object_bands());
    let tans: [f32; BUDGETS] = std::array::from_fn(|i| match i {
        0 => 0.03,
        1 => 0.06,
        2 => 0.24,
        // (a band objects do not draw keeps the error of the one before)
        _ => (largest / f32::from(1u8 << (i - 3))).max(0.24 * 2.0),
    });
    let pixels = tans.map(|tan| (2.0 * tan / lod_factor.max(0.01) * near * focal).max(1.0));
    (pixels, focal)
}

/// The smallest error a generated level is given, as a fraction of the
/// mesh's size: 0.4 pixel of an object some 4,000 pixels across, for the
/// largest lighter version on a screen 2,160 high. Above that, a taller
/// screen gave its versions more than `LOD_REPAIR_PIXELS` (0.8 pixel at
/// 2,160 under the former floor of 0.0005).
const MIN_LOD_ERROR: f32 = 0.0001;

/// The error the generated levels of a mesh may carry (lowest, low,
/// medium, and the lighter versions of a dense high level:
/// `MeshStreamer::budgets`), as a fraction of the mesh's size: what
/// `LOD_REPAIR_PIXELS` is of the mesh on screen at the distance `lod_for`
/// starts to draw the level from (`object_band` for the lighter versions).
pub fn lod_error_budgets(lod_factor: f32, screen_height: f32) -> [f32; BUDGETS] {
    lod_start_pixels(lod_factor, screen_height)
        .0
        .map(|diameter| (LOD_REPAIR_PIXELS / diameter).clamp(MIN_LOD_ERROR, 0.05))
}

/// A rigged mesh worn by an avatar is drawn from the lighter version of
/// its high level from this far from the avatar, in metres at a field of
/// view of 60° (`worn_far`), unless the settings give another distance
/// (`Scene::worn_near`). Closer, it is drawn as uploaded: nothing changes
/// in a close-up. Aurora's own, as `high_band`: the level of what an avatar
/// wears comes from the size of the avatar, so that a worn mesh stays at
/// its high level up to some 20 m, with all its triangles.
pub const WORN_NEAR: f32 = 2.5;
/// The bounds of that distance in the settings
/// (`Settings::lod_worn_distance`).
pub const WORN_NEAR_BOUNDS: std::ops::RangeInclusive<f32> = 0.5..=20.0;
/// How far from the centre of its avatar a worn mesh may stand: its
/// lighter version is sized for an eye this much closer than `WORN_NEAR`.
const WORN_REACH: f32 = 1.0;

/// The avatar stands far enough for the lighter version of the high level
/// of what it wears: `near` or more, as a zoom shows it. Without a `near`
/// (the close-up is not kept as uploaded) any distance is.
pub fn worn_far(distance: f32, fov_y: f32, near: Option<f32>) -> bool {
    near.is_none_or(|near| worn_seen(distance, fov_y) >= near)
}

/// The lighter version of its high level an object draws (0: as
/// uploaded): `object_band`, or `worn_band` for a rigged mesh worn by an
/// avatar (`worn`), from the distance `worn_near`.
pub fn high_band(radius: f32, distance: f32, lod_factor: f32, fov_y: f32, worn: bool, worn_near: Option<f32>) -> u8 {
    if worn {
        worn_band(distance, fov_y, worn_near)
    } else {
        object_band(radius, distance, lod_factor, fov_y)
    }
}

/// The error the generated levels of a mesh worn by an avatar may carry
/// (as `lod_error_budgets`: `MeshStreamer::worn_budgets`), in metres. The
/// level of a worn mesh comes from the size of its avatar
/// (`sync_plan::AVATAR_LOD_RADIUS`), whatever its own: `LOD_REPAIR_PIXELS`
/// is this much of the avatar where each level starts, and for the lighter
/// versions of the high level at the distance each starts at
/// (`worn_band`: `WORN_NEAR`, twice, four times) less `WORN_REACH`,
/// whatever the distance the settings draw the first one from
/// (`Scene::worn_near`): a version is made once. A fraction of the mesh's
/// own size leaves a small dense piece (a jewel, a shoe, a lock of hair)
/// nearly whole.
pub fn worn_error_budgets(lod_factor: f32, screen_height: f32) -> [f32; BUDGETS] {
    let (pixels, focal) = lod_start_pixels(lod_factor, screen_height);
    let avatar = 2.0 * sync_plan::AVATAR_LOD_RADIUS;
    std::array::from_fn::<f32, BUDGETS, _>(|i| match i {
        0..3 => LOD_REPAIR_PIXELS / pixels[i] * avatar,
        _ => LOD_REPAIR_PIXELS * (WORN_NEAR * f32::from(1u8 << (i - 3)) - WORN_REACH) / focal,
    })
    .map(|metres| metres.clamp(0.0001, 0.1))
}

/// The detail level of object `o`: a plant's (`plants::plant_lod`), else
/// a volume's (`lod_for`), which keeps the finer level `shown` within the
/// margin of lod_fade.rs (`keep_finer`; None: no margin).
pub(super) fn object_lod(o: &Object, radius: f32, distance: f32, lod_factor: f32, tree_factor: f32, fov_y: f32, shown: Option<u8>) -> u8 {
    plants::plant_lod(o, distance, tree_factor, lod_factor).unwrap_or_else(|| {
        lod_fade::keep_finer(lod_for(radius, distance, lod_factor, fov_y), shown, || {
            lod_for(radius, distance / (1.0 + lod_fade::MARGIN), lod_factor, fov_y)
        })
    })
}

/// Prim material code of light sources (material_codes.h LL_MCODE_LIGHT).
const LL_MCODE_LIGHT: u8 = 7;

/// Alpha cut-off of an alpha-tested face without a material,
/// LLVolumeGeometryManager::registerFace (llvovolume.cpp). A material
/// brings its own.
const NO_MATERIAL_MASK_CUTOFF: f32 = 0.33;

/// Alpha cut-off of the Linden plants: grass (PASS_GRASS in
/// LLVolumeGeometryManager::registerFace) and trees (LLDrawPoolTree,
/// lldrawpooltree.cpp).
const PLANT_MASK_CUTOFF: f32 = 0.5;

/// The record face `te_index` of an object had, taken out of `had` (its
/// faces' (face, record) before they are built again): a face keeps its
/// record through a change of its material or of its geometry. The records
/// are handed out again last freed first, so freed and allocated anew the
/// faces of an object swapped theirs at each change: a script recolouring a
/// prim several times a second then made the ray tracer, which follows a
/// still face by its record, shade each face with another's material every
/// other change (the reflections of such an object flashed).
fn kept_record(had: &mut Vec<(u8, u32)>, te_index: u8) -> Option<u32> {
    had.iter().position(|(te, _)| *te == te_index).map(|at| had.swap_remove(at).1)
}

fn te_record_base(model: Mat4, f: &TextureFace) -> DrawRecord {
    let shiny = f.shiny();
    let roughness = match shiny {
        1 => 0.45,
        2 => 0.3,
        3 => 0.15,
        _ => 0.85,
    };
    let mut fl = 0;
    if f.fullbright() {
        fl |= flags::FULLBRIGHT;
    }
    if f.planar() {
        fl |= flags::PLANAR;
    }
    // a shiny face without material is lit like a legacy material whose
    // specular color, glossiness and environment are its shininess
    // (LLFace: vertex alpha = 0, .25, .5, .75)
    let s = [0.0f32, 0.25, 0.5, 0.75][shiny as usize & 3];
    if shiny > 0 || matches!(f.bump(), 1..=17) {
        fl |= flags::LEGACY_MAT;
    }
    let sl = s.powf(2.2);
    DrawRecord {
        model: model.to_cols_array_2d(),
        base_color: f.color,
        emissive: [0.0, 0.0, 0.0, f.glow],
        uv_st: [f.scale_s, f.scale_t, f.offset_s, f.offset_t],
        params: [f.rotation, 0.0, roughness, NO_MATERIAL_MASK_CUTOFF],
        tex: [
            aurora_render::textures::WHITE,
            aurora_render::textures::FLAT_NORMAL,
            aurora_render::textures::WHITE,
            aurora_render::textures::WHITE,
        ],
        flags: [fl, 0, 0, 0],
        legacy: [0.0, 0.0, s, s],
        spec_color: [sl, sl, sl, 1.0],
        ..Default::default()
    }
}

/// The glTF materials of one object that `@setcam_textures` covers when it
/// comes (`Scene::rlva_pbr_snapshot`): none on a worn object or one that is
/// not a volume, and of the others the loaded materials of the faces
/// without an override (setAllObjectPBRDefaultTextures: a face whose render
/// material is not its plain material is left).
fn rlva_pbr_covered_faces<'a>(
    worn: bool,
    faces: &'a [(u8, Uuid)],
    overridden: impl Fn(u8) -> bool + 'a,
    loaded: impl Fn(&Uuid) -> bool + 'a,
) -> impl Iterator<Item = Uuid> + 'a {
    faces
        .iter()
        .filter(move |(face, id)| !worn && !id.is_nil() && !overridden(*face) && loaded(id))
        .map(|(_, id)| *id)
}

/// Texture animation fields of face `fi` of `o`, if it is animated.
///
/// Face selection as LLVolumeGeometryManager::rebuildGeom
/// (indra/newview/llvovolume.cpp): only faces in the TEXTURE_ANIM state use
/// the animation matrix, and that state goes to every face for ALL_SIDES
/// (-1), else to the animation's face alone. A face the object does not have
/// animates nothing, so its other faces stay still. The animation combines
/// with the texture entry's transform (`tf`).
fn tex_anim_record(
    o: &Object,
    fi: usize,
    tf: &TextureFace,
    clock: aurora_render::tex_anim::AnimClock,
) -> Option<aurora_render::tex_anim::RecordAnim> {
    use aurora_render::tex_anim::{TexXform, record_anim};
    let ta = o.tex_anim?;
    // At rate 0 the frame is in the texture entry already
    // (`Object::bake_still_frame`), which PBR faces ignore: they show no
    // animation.
    if !tex_anim_targets(ta.face, fi) || crate::world::objects::is_still_frame(&ta) {
        return None;
    }
    let params = crate::world::objects::tex_anim_params(&ta);
    let te = TexXform {
        rot: tf.rotation,
        scale: [tf.scale_s, tf.scale_t],
        offset: [tf.offset_s, tf.offset_t],
    };
    record_anim(&params, clock.ms(o.tex_anim_clock.start), o.tex_anim_clock.phase, &te)
}

/// Layer rank of a rigged face (`DrawRecord::set_layer_rank`).
///
/// Worn layers are often made from the body's own mesh, so their faces lie
/// exactly on the body's. Equal depths are then won by the draw record drawn
/// first (cull.wgsl keeps the record order), and records are recycled from a
/// free list whenever an object is rebuilt: the winner changed face by face,
/// showing bands of the body through a layer, bands that moved with every
/// rebuild (the transparency overlay's Ctrl+Alt+T rebuilds them all).
///
/// The Legacy Viewer draws the opaque faces first, then the masked ones,
/// then the blended ones (the pool order of indra/newview/lldrawpool.h), each
/// at the depth of what is already there (LLGLDepthTest's GL_LEQUAL,
/// indra/llrender/llglstates.h; the rigged blended faces in
/// LLDrawPoolAlpha::forwardRender(true), indra/newview/lldrawpoolalpha.cpp):
/// a masked face lying on an opaque one shows over it, a blended face over
/// both, whether it shows a bake or not. Inside a pass it draws a layer
/// whole and in a lasting order, sorted by skin, material and texture
/// (CompareBatchBreakerRigged, indra/newview/llvovolume.cpp).
///
/// The rank follows the passes: 0 the skin (a face showing a bake) drawn
/// opaque or masked, 1..=2 the opaque layers, 3..=4 the masked ones, 5 the
/// skin drawn blended, 6..=7 the blended layers. An aux or universal channel
/// of an add-on (#3461), blended over the add-on's own opaque skin, comes
/// over it; so does a masked or blended pattern over an opaque coat (#3654).
/// Inside a pass, the object's id picks the rank (`RiggedLayer::tie`): two
/// layers that lie on each other keep the same winner everywhere.
///
/// An aux channel drawn opaque or masked (a universal layer that fills the
/// whole channel leaves the bake with no alpha) comes over the add-on's own
/// opaque face it lies on, which would otherwise hide it: rank 3 opaque, 4
/// masked. At rank 3 a masked face lying on it still shows over it, as in
/// the Legacy Viewer's later pass: masked faces are drawn after the opaque
/// ones and pass equal depths.
///
/// One difference is kept: a masked skin stays under an opaque layer lying
/// on it (#3054), where the Legacy Viewer's later masked pass would show the
/// skin through the layer.
fn rigged_layer_rank(layer: RiggedLayer, pass: Pass) -> u32 {
    let tie = u32::from(layer.tie);
    match pass {
        Pass::Blend if layer.bake.is_some() => 5,
        Pass::Blend => 6 + tie,
        // An add-on's aux channel drawn opaque or masked, lying on the
        // add-on's own opaque face: over every opaque layer. Opaque, it
        // stays under the masked ones (rank 3, drawn later, passes an equal
        // depth), as in the Second Life viewer's order of the passes.
        Pass::Mask | Pass::MaskTwoSided if layer.overlay => 4,
        _ if layer.overlay => 3,
        _ if layer.bake.is_some() => 0,
        Pass::Mask | Pass::MaskTwoSided => 3 + tie,
        Pass::Opaque | Pass::OpaqueTwoSided | Pass::Hidden => 1 + tie,
    }
}

/// What the rank of a rigged face is made of (`rigged_layer_rank`), kept on
/// the face: its pass is only known once its texture's alpha is
/// (`finish_faces`, `reclassify_slots`), and changes when it arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RiggedLayer {
    /// Effective legacy or PBR bake before texture redirection. Any bake
    /// affects draw order, but only body bakes supply hair contacts.
    pub bake: Option<u8>,
    /// The bake is an aux channel (aux 1 to 3), which add-ons lay over
    /// their own skin. The left arm and left leg channels are not: they are
    /// the skin of an asymmetric body's own limbs, and stay under the worn
    /// layers like the rest of the body's (#3054).
    pub overlay: bool,
    /// 0 or 1, from the object's id: which of the two ranks of its pass.
    pub tie: u8,
}

impl RiggedLayer {
    pub fn new(bake: Option<usize>, object: &Uuid) -> Self {
        Self {
            bake: bake.map(|slot| slot as u8),
            overlay: false,
            tie: (object.as_u128() % 2) as u8,
        }
    }

    /// The layer of a face showing a texture: its bake slot, and an overlay
    /// when that bake is an aux channel.
    pub fn for_texture(tex: &Uuid, object: &Uuid) -> Self {
        let slot = avatar::bake_slot_for(tex).map(|(i, _)| i);
        Self {
            overlay: slot.is_some_and(is_overlay_bake_slot),
            ..Self::new(slot, object)
        }
    }
}

/// The texture-entry slots of the aux bakes (aux1 to aux3 42..=44,
/// `avatar::BAKES`; leftarm 40 and leftleg 41 are limbs).
fn is_overlay_bake_slot(slot: usize) -> bool {
    (42..=44).contains(&slot)
}

/// Layer rank to write on a face's record once its pass is known: a rigged
/// face's (`rigged_layer_rank`), or a blended face's of an object that is
/// neither rigged nor a HUD (`stacked_layer_rank`); `None` leaves the record
/// as it is (a HUD, a rigged object's face without a layer).
fn face_layer_rank(f: &FaceDraw, neither_rigged_nor_hud: bool) -> Option<u32> {
    match f.layer {
        Some(layer) => Some(rigged_layer_rank(layer, f.pass)),
        None => neither_rigged_nor_hud.then(|| stacked_layer_rank(f.pass, f.te_index)),
    }
}

/// Layer rank of a face of an object that is neither rigged nor a HUD
/// (`DrawRecord::set_layer_rank`).
///
/// The layers of mesh eyes, jewels and decals are often one set of triangles
/// given to several faces: they lie exactly on one another. The Legacy Viewer
/// sorts the blended faces of such an object by the distance of their bounds
/// (LLFace::CompareDistanceGreater in LLVolumeGeometryManager::genDrawInfo,
/// indra/newview/llvovolume.cpp), the same for all of these, and so draws
/// them in the order of the faces, each over those before it; the sorted
/// order does the same (`blend_order::sort`). The exact and the stochastic
/// orders compose the fragments of a pixel by their depth, where such layers
/// have none between them and came out mixed, each for a share: a pupil
/// through which its iris showed. A blended face takes the rank of its
/// number, so the later face lies over the earlier ones there too. The other
/// passes keep rank 0: a blended face still passes the depth of an opaque or
/// masked face it lies on. `AURORA_BLEND_FACE_RANK=0`: no rank, as before, to
/// compare.
fn stacked_layer_rank(pass: Pass, te_index: u8) -> u32 {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let off = *OFF.get_or_init(|| std::env::var("AURORA_BLEND_FACE_RANK").is_ok_and(|v| v.trim() == "0"));
    if pass == Pass::Blend && !off {
        u32::from(te_index).min(flags::LAYER_RANK_MAX)
    } else {
        0
    }
}

/// Transform (repeats and offsets, rotation) of a legacy normal or specular
/// map on a face whose texture animation is a still frame: the diffuse
/// map's, unless its own is the identity, which moves nothing
/// (LLFace::getGeometryVolume, `tex_anim` and XFORM_BLINNPHONG_NORMAL /
/// _SPECULAR, indra/newview/llface.cpp).
fn still_frame_map(own: ([f32; 4], f32), diffuse: ([f32; 4], f32)) -> ([f32; 4], f32) {
    let identity = own.0 == [1.0, 1.0, 0.0, 0.0] && own.1.sin_cos() == (0.0, 1.0);
    if identity { own } else { diffuse }
}

/// Whether a texture animation set on `anim_face` (-1 = ALL_SIDES) moves
/// face `fi`: see [`tex_anim_record`].
fn tex_anim_targets(anim_face: i8, fi: usize) -> bool {
    match usize::try_from(anim_face) {
        Ok(face) => face == fi,
        Err(_) => true,
    }
}

#[derive(Clone, Copy)]
struct AttachmentRoot<'a> {
    idx: usize,
    object: &'a Object,
    hair: Option<bool>,
    pelvic: bool,
}

/// Move a displayed skeleton and its worn attachment anchors by `local`
/// (skeleton space): the couple partner the animation editor placed.
fn shift_display_pose(local: Mat4, out: &mut [[[f32; 4]; 4]]) {
    for matrix in out.iter_mut().take(anim::ANCHOR_BASE) {
        *matrix = (local * Mat4::from_cols_array_2d(matrix)).to_cols_array_2d();
    }
}

/// Where a region gives its Blinn-Phong materials.
pub fn materials_cap<'a>(world: &'a World, region: &aurora_net::RegionHandle) -> Option<legacy_mat::RegionCap<'a>> {
    let region = world.regions.get(region)?;
    region.caps.get("RenderMaterials").map(|url| legacy_mat::RegionCap {
        url,
        limits: region.materials_limits,
    })
}

impl Scene {
    /// At exit, as `ObjectStore::leak_at_exit`: lets go of what a long
    /// session gathers without freeing it block by block on the main thread
    /// (during the session these go to the trash thread, #3081). The
    /// geometries (`GpuGeom`: arena offsets, bounds and the picking copies of
    /// every resident mesh) and the per-object draw lists are plain memory,
    /// and the mesh and texture streamers' byte caches too. What holds a GPU
    /// staging chunk is left to drop normally (the geometries waiting for
    /// their copy, the uploads, the staging pool): forgetting one would keep
    /// the device alive while the process ends.
    pub(crate) fn leak_at_exit(&mut self) {
        std::mem::forget(std::mem::take(&mut self.geoms));
        std::mem::forget(std::mem::take(&mut self.gpu));
        self.meshes.leak_at_exit();
        self.textures.leak_at_exit();
    }

    /// Change the local rendering only. Rebuilding the records releases
    /// old map references through the normal streamer. Re-evaluate the
    /// system bodies too, since an attachment can use a bake in a map.
    pub fn set_pbr_enabled(&mut self, world: &mut World, enabled: bool) {
        if self.pbr_enabled == enabled {
            return;
        }
        self.pbr_enabled = enabled;
        for (idx, g) in self.gpu.iter_mut().enumerate() {
            if let Some(o) = world.objects.get_mut_untracked(idx)
                && (o.is_avatar() || !g.material_ids.is_empty())
            {
                if o.is_avatar() {
                    self.bom_stale.insert(idx);
                    g.tex_generation = u64::MAX;
                }
                o.render.needs_records = true;
                o.material_dirty = true;
                self.sets.dirty.insert(idx);
            }
        }
    }

    /// As in the depth-only path of LLFetchedGLTFMaterial::bind in the
    /// Second Life viewer, Firestorm and Alchemy (newview/llfetchedgltfmaterial.cpp), keep the base map and
    /// all its coverage data. Aurora also draws it with diffuse lighting.
    /// Only the resolved copy is simplified, after overrides and previews.
    fn display_material(&self, m: &mut aurora_assets::PbrMaterial) {
        if !self.pbr_enabled {
            m.normal_texture = None;
            m.metallic_roughness_texture = None;
            m.emissive_texture = None;
            m.metallic_factor = 0.0;
            m.roughness_factor = 1.0;
            m.emissive_factor = [0.0; 3];
        }
    }

    /// LLViewHighlightTransparent / LLPipeline::rebuildDrawInfo: invisible
    /// faces need temporary records while the transparency overlay is on.
    /// See indra/newview/llviewermenu.cpp and pipeline.cpp (LGPL 2.1).
    pub fn set_debug_alpha(&mut self, world: &mut World, debug_alpha: Option<bool>) {
        if self.debug_alpha.is_some() != debug_alpha.is_some() {
            for (idx, slot) in world.objects.slots.iter_mut().enumerate() {
                let Some(object) = slot else { continue };
                if object.is_avatar() || !(0..aurora_prim::te::MAX_TES).any(|face| te_invisible(object, face)) {
                    continue;
                }
                object.material_dirty = true;
                object.render.needs_records = true;
                self.sets.dirty.insert(idx);
            }
        }
        self.debug_alpha = debug_alpha;
    }

    /// Dev Toolbox P4 "What changes when still" (AURORA_STILL_CHECK).
    pub fn set_still_check(&mut self, on: bool) {
        if on != self.still.is_some() {
            self.still = on.then(still_check::StillCheck::start);
        }
    }

    /// Dev Toolbox P5 "What the sync visits" (AURORA_SYNC_CHECK).
    pub fn set_sync_check(&mut self, on: bool) {
        if on != self.sync_check.is_some() {
            self.sync_check = on.then(sync_check::SyncCheck::start);
        }
    }

    pub fn sync_check_on(&self) -> bool {
        self.sync_check.is_some()
    }

    /// Dev Toolbox P3 "Slow frames" (AURORA_SYNC_SLOW): the limit in ms.
    pub fn set_slow_sync(&mut self, limit_ms: Option<f32>) {
        self.sync_slow = limit_ms;
    }

    pub fn slow_sync(&self) -> Option<f32> {
        self.sync_slow
    }

    /// Dev Toolbox O9 "Follow sculpts" (AURORA_SCULPT_WATCH) of an avatar.
    pub fn set_sculpt_watch(&mut self, target: Option<Uuid>) {
        if target != self.sculpt_watch.as_ref().map(|w| w.target()) {
            self.sculpt_watch = target.map(sculpt_watch::SculptWatch::new);
        }
    }

    pub fn sculpt_watch_target(&self) -> Option<Uuid> {
        self.sculpt_watch.as_ref().map(|w| w.target())
    }

    /// Dev Toolbox R3 "Pass and alpha per face": opaque faces in green,
    /// masked in blue, blended in red, fully transparent ones (built for it,
    /// like the transparency overlay builds them) in yellow.
    pub fn set_pass_view(&mut self, world: &mut World, on: bool) {
        if self.pass_view == on {
            return;
        }
        let invisible_built = self.debug_alpha.is_some() || self.pass_view;
        self.pass_view = on;
        if invisible_built != (self.debug_alpha.is_some() || on) {
            for (idx, slot) in world.objects.slots.iter_mut().enumerate() {
                let Some(object) = slot else { continue };
                if object.is_avatar() || !(0..aurora_prim::te::MAX_TES).any(|face| te_invisible(object, face)) {
                    continue;
                }
                object.material_dirty = true;
                object.render.needs_records = true;
                self.sets.dirty.insert(idx);
            }
        }
    }

    /// Either object highlight needs records even for fully transparent faces.
    /// Switching styles reuses those records, still hidden in ordinary passes.
    pub fn set_object_selection(&mut self, world: &mut World, wire: HashMap<usize, bool>, contours: HashMap<usize, bool>, occlude: bool) {
        self.selection_occlusion = occlude;
        if self.selection_wire == wire && self.selection_contours == contours {
            return;
        }
        let removed = self
            .selection_wire
            .keys()
            .chain(self.selection_contours.keys())
            .filter(|&idx| !wire.contains_key(idx) && !contours.contains_key(idx));
        let added = wire
            .keys()
            .chain(contours.keys())
            .filter(|&idx| !self.selection_wire.contains_key(idx) && !self.selection_contours.contains_key(idx));
        for &idx in removed.chain(added) {
            if world
                .objects
                .get(idx)
                .is_some_and(|o| (0..aurora_prim::te::MAX_TES).any(|face| te_invisible(o, face)))
                && let Some(object) = world.objects.get_mut(idx)
            {
                object.material_dirty = true;
                object.render.needs_records = true;
            }
        }
        self.selection_wire = wire;
        self.selection_contours = contours;
    }

    /// Invisible selected faces get temporary records for their overlay only.
    /// Ordinary transparent faces keep their zero-record path. Changing an
    /// opaque face selection never rebuilds its geometry or material records.
    pub fn set_face_selection(&mut self, world: &mut World, selected: HashMap<usize, u64>) {
        if self.selection_faces == selected {
            return;
        }
        self.selection_changed = Some(Instant::now());
        Self::rebuild_invisible_picks(world, &self.selection_faces, &selected);
        self.selection_faces = selected;
    }

    /// Marks for a rebuild the objects whose set of picked faces changed on
    /// a fully transparent face: its record exists only while a pick holds
    /// it, so a placement update alone cannot restore or drop it. Shared by
    /// the halo's faces and the face-select pattern's.
    pub(super) fn rebuild_invisible_picks(world: &mut World, old: &HashMap<usize, u64>, new: &HashMap<usize, u64>) {
        for &idx in old.keys().chain(new.keys()) {
            let changed = old.get(&idx).copied().unwrap_or(0) ^ new.get(&idx).copied().unwrap_or(0);
            let invisible = changed != 0
                && world.objects.get(idx).is_some_and(|object| {
                    (0..aurora_prim::te::MAX_TES)
                        .any(|face| changed & 1u64.checked_shl(face as u32).unwrap_or(0) != 0 && te_invisible(object, face))
                });
            if invisible && let Some(object) = world.objects.get_mut(idx) {
                // Face allocations changed: a placement update alone cannot
                // restore a previously omitted transparent face's record.
                object.material_dirty = true;
                object.render.needs_records = true;
            }
        }
    }

    /// Whether object `idx` holds a picked face, for the halo or for the
    /// face-select pattern (the pattern shows with "Show highlight" off).
    pub(super) fn has_picks(&self, idx: usize) -> bool {
        self.selection_faces.contains_key(&idx) || self.pattern_faces.contains_key(&idx)
    }

    /// The faces of object `idx` that need a record even when fully
    /// transparent: the halo's and the pattern's.
    pub(super) fn picked_faces(&self, idx: usize) -> u64 {
        self.selection_faces.get(&idx).copied().unwrap_or(0) | self.pattern_faces.get(&idx).copied().unwrap_or(0)
    }

    pub fn reveal_selected_faces(&mut self) {
        if !self.selection_faces.is_empty() {
            self.selection_changed = Some(Instant::now());
        }
    }

    pub fn selection_pulse(&self, now: Instant, repeat: bool) -> f32 {
        if self.selection_faces.is_empty() {
            return 0.0;
        }
        self.selection_changed.map_or(0.0, |at| {
            let period = std::time::Duration::from_millis(700);
            let elapsed = now.saturating_duration_since(at);
            // Drag feedback repeats the ordinary selection flash without
            // changing its mask or rebuilding invisible-face records.
            let elapsed = if repeat {
                std::time::Duration::from_nanos((elapsed.as_nanos() % period.as_nanos()) as u64)
            } else {
                elapsed
            };
            let remaining = (1.0 - elapsed.as_secs_f32() / period.as_secs_f32()).clamp(0.0, 1.0);
            0.18 * remaining * remaining
        })
    }

    pub fn new(cache_dir: std::path::PathBuf, avatar_lib: Arc<AvatarLibrary>) -> Scene {
        let (jobs, job_rx) = Jobs::new();
        let cache_dir_anim = cache_dir.clone();
        let live: Vec<i32> = body_physics::driven_ids()
            .chain(default_motions::emote_params())
            .chain(default_motions::HAND_PARAMS[1..].iter().copied())
            .collect();
        let lips = live_morphs::LiveMorphs::new(&avatar_lib, &live);
        let mut anims = anim::AnimStreamer::new(cache_dir_anim.clone());
        default_motions::register(&mut anims, &avatar_lib.rig);
        let physics_rig = body_physics::PhysicsRig::new(&avatar_lib.shape_params, &avatar_lib.rig).map(Arc::new);
        Scene {
            snow_detail: Default::default(),
            water_foam: Default::default(),
            light_beam: Default::default(),
            avatar_snow: Default::default(),
            avatar_wet: Default::default(),
            snow_trails: Default::default(),
            jobs,
            job_rx,
            sculpt_watch: sculpt_watch::SculptWatch::from_env(),
            geoms: Default::default(),
            flexibles: Default::default(),
            mirror_plane: None,
            flexi_water: None,
            grass: HashMap::new(),
            textures: TextureStreamer::new(cache_dir.clone()),
            meshes: MeshStreamer::new(cache_dir.clone()),
            materials: MaterialStreamer::new(cache_dir),
            legacy_mats: Default::default(),
            avatar_lib,
            // (room for a busy region: the first doublings of a growing
            // `Vec` would copy megabytes in the middle of an arrival)
            gpu: prefaulted_table(32_768),
            regions: HashMap::new(),
            water: water::WaterGpu::default(),
            water_effects: Default::default(),
            land_map: Default::default(),
            buried_for: None,
            banlines: banlines::BanLines::default(),
            spinning_cat: Default::default(),
            portals: portals::Portals::default(),
            particles: particles::ParticleManager::default(),
            movement_preview: None,
            paused_skeletons: HashSet::new(),
            pause_all_skeletons: false,
            ik_edit: ik::EditRequest::default(),
            ik_edit_others: HashMap::new(),
            poser: HashMap::new(),
            synchronize_animations: false,
            preview_bend: anim::PreviewBend::default(),
            animation_speed: 1.0,
            slow_motion_animations: false,
            ground_avatar_feet: false,
            ground_feet_while_moving: false,
            ground_feet_max_height: crate::settings::DEFAULT_GROUND_FEET_HEIGHT,
            ground_sit_height: false,
            ground_sit_max_height: crate::settings::DEFAULT_GROUND_SIT_HEIGHT,
            ground_sit_experimental_limbs: false,
            ground_feet_native_stand: false,
            ground_feet_own_moving: false,
            avatar_complexity: HashMap::new(),
            too_complex: Default::default(),
            parcel_visibility_version: 0,
            photo_isolation_version: 0,
            replay: None,
            replay_flagged: Arc::from([]),
            replay_full: Vec::new(),
            replay_crowd: Vec::new(),
            strobe_subjects: Arc::from([]),
            strobe_slots: Vec::new(),
            studio_visible: false,
            water_clock: 0.0,
            studio_roots: Vec::new(),
            studio_stage: Default::default(),
            tumbleweeds: Default::default(),
            light_pillars: Default::default(),
            weather_wind: None,
            debris_textures: Default::default(),
            studio_pose: Default::default(),
            studio_floor_offset: 0.0,
            studio_hover_height: 0.0,
            hidden_types: Default::default(),
            planet_radius: None,
            hidden_types_applied: Default::default(),
            objects_unloaded: false,
            held_at: None,
            arrivals_at: None,
            photo_marks: Default::default(),
            poser_part: None,
            fit_clip: None,
            poser_part_skinned: false,
            give_marks: Default::default(),
            rlva_silhouettes: Default::default(),
            sets: SyncSets::default(),
            xf_cache: XfCache::default(),
            anchors: Default::default(),
            joint_boxes: Default::default(),
            posed_slots: Vec::new(),
            hair_record_sync: Vec::new(),
            attachment_rebind: Vec::new(),
            hair_name_requests: Default::default(),
            next_hair_name_batch: Instant::now(),
            hair_wind_exposure: Default::default(),
            touched_tmp: Vec::new(),
            mat_changes: mat_changes::MatChanges::default(),
            mat_changed_tmp: Vec::new(),
            geom_zero: VecDeque::new(),
            idle_geometry: geometry_cache::IdleGeometry::new(),
            geom_pending: 0,
            retired_preview_meshes: HashSet::new(),
            preview_appearances: HashMap::new(),
            preview_images: HashMap::new(),
            slot_users: Default::default(),
            alpha_changes_tmp: Vec::new(),
            reslotted_tmp: Vec::new(),
            share: Default::default(),
            geom_trash: Default::default(),
            pick: Default::default(),
            ignored_draws: Default::default(),
            hover: Default::default(),
            hud_own: Vec::new(),
            exact_tests: Default::default(),
            linear_depth: std::sync::atomic::AtomicU32::new(0),
            restore_pick_slots_pending: std::sync::atomic::AtomicBool::new(false),
            restore_pick_slots_skip: std::sync::atomic::AtomicU32::new(0),
            removals: VecDeque::new(),
            removal_pending: Vec::new(),
            system_bounds: Vec::new(),
            visit_tmp: Vec::new(),
            fresh_usage: Default::default(),
            growth_watch: Default::default(),
            bom_stale: Default::default(),
            bom_ready: Default::default(),
            list_index: Default::default(),
            worn_reach: Default::default(),
            light_objects: Default::default(),
            light_textures: HashMap::new(),
            probe_lights: Default::default(),
            light_scratch: Default::default(),
            spot_shadows: Default::default(),
            world_lights: None,
            rain_ground: Default::default(),
            fog_ground: Default::default(),
            mirror_objects: Default::default(),
            shelter_holds: Default::default(),
            selection_wire: Default::default(),
            selection_occlusion: false,
            selection_contours: Default::default(),
            inspected_mesh: None,
            mesh_lod_overrides: HashMap::new(),
            mesh_lod_resets: HashMap::new(),
            selection_faces: Default::default(),
            pattern_faces: Default::default(),
            face_pattern: Default::default(),
            selection_changed: None,
            debug_alpha: None,
            build_transparent: false,
            grab_transparent: false,
            lens_lights: false,
            beacon_highlights: Default::default(),
            beacon_markers: Vec::new(),
            light_boxes: Vec::new(),
            land_overlays: Default::default(),
            pass_view: false,
            last_cull: None,
            impostors: Default::default(),
            far_avatars: Default::default(),
            posed_at: Default::default(),
            watched: HashSet::new(),
            drawing_paused: false,
            posed_now: Default::default(),
            picture_check: (0, 0, None),
            loading: Default::default(),
            loading_logos: Default::default(),
            bokeh_lights: Default::default(),
            rez: Default::default(),
            lod_fade: Default::default(),
            lod_hold: lod_hold::LodHold::new(),
            shown_bakes: Default::default(),
            hide_loading: true,
            loading_bars: true,
            attached_lights: true,
            sculpt_area: HashMap::new(),
            grid_area: HashMap::new(),
            surface_protection: Default::default(),
            rigged_clicks: Default::default(),
            surface_measured: HashMap::new(),
            surface_hidden: Default::default(),
            surface_scanned: 0,
            prim_triangles: Default::default(),
            avatar_area: HashMap::new(),
            complexity_rules: 0,
            complexity_at: None,
            complexity_max: 0,
            complexity_round: Vec::new(),
            complexity_slice: 0,
            max_avatars: 16,
            avatar_keep_full: Default::default(),
            avatar_keep_full_within: 0,
            avatar_count_radius: 0.0,
            reflections: true,
            fov_y: 1.0,
            env_tex: [(Uuid::nil(), 0); 6],
            agent_idx: None,
            first_person: None,
            rlva_render_state: (None, false, false),
            rlva_pbr_covered: HashSet::new(),
            lists: DrawLists::default(),
            creation_preview: creation_preview::CreationPreview::default(),
            build_hologram: build_hologram::BuildHologram::default(),
            physics_shapes: physics_shapes::PhysicsShapes::default(),
            stats: SceneStats::default(),
            still: still_check::StillCheck::from_env(),
            sync_check: sync_check::SyncCheck::from_env(),
            sync_slow: sync_slow::SlowSync::limit_from_env(),
            hud_roots: Default::default(),
            hud_roots_tmp: Vec::new(),
            last_sync: None,
            frame: 0,
            meshes_leave: None,
            lod_factor: 2.0,
            geometry_pressure: 0,
            detail_return: Default::default(),
            geometry_watch_distance: 0.0,
            pbr_enabled: true,
            lod_repair: true,
            lod_lighten: true,
            worn_near: Some(WORN_NEAR),
            screen_height: 1080.0,
            tree_lod_factor: 0.5,
            draw_distance: 96.0,
            edge_fade: Default::default(),
            arrivals: Default::default(),
            last_origin: None,
            blend_tmp: Vec::new(),
            sounds: sounds::SoundManager::new(crate::cache::sound_store(&cache_dir_anim)),
            sound_occlusion: Default::default(),
            sound_reverb: Default::default(),
            settings: settings::SettingsStreamer::new(cache_dir_anim.clone()),
            landmark_results: Vec::new(),
            export_originals: textures::ExportOriginals::default(),
            anims,
            object_signals: Default::default(),
            palette_slots: Default::default(),
            palette_free: Vec::new(),
            palette_retired: false,
            palette_fresh: Vec::new(),
            palette_count: lips.slots,
            palettes: lips.matrices.clone(),
            live_morphs: lips,
            body_physics: body_physics::Config::default(),
            physics_rig,
            physics: Default::default(),
            avatar_colliders: Default::default(),
            enhanced_roots_tmp: Vec::new(),
            last_palette_gc: Instant::now(),
            last_diag: Instant::now(),
            staging: None,
            geom_waiting: Vec::new(),
            geom_waiting_spare: Vec::new(),
            geom_delayed: VecDeque::new(),
            left_faces: Vec::new(),
            store_changes: 0,
            parts: Default::default(),
            skeletons: Default::default(),
            chest_decode_cache: Default::default(),
            skeleton_bindings: Vec::new(),
            rig_extents: Default::default(),
            anim_boxes: Default::default(),
            skeleton_member_of: Default::default(),
            motions: Default::default(),
            pose_work: Vec::new(),
            attachment_poses: Vec::new(),
            pose_owners: Vec::new(),
            skin_binds: Default::default(),
            auto_hover: Default::default(),
            remote_soles: Default::default(),
            foot_scope: foot_scope::Scope::from_environment(),
            foot_support: Default::default(),
            neutral_pose_test: (std::env::var("AURORA_TEST_NEUTRAL_POSE").as_deref() == Ok("1")).then_some(false),
        }
    }

    // ------------------------------------------------------------ geometry

    fn geom_ready(&self, key: &GeomKey) -> Option<Arc<GpuGeom>> {
        match self.geoms.get(key).map(|e| &e.state) {
            Some(GeomState::Ready(g)) => Some(g.clone()),
            _ => None,
        }
    }

    fn geom_failed(&self, key: &GeomKey) -> bool {
        matches!(self.geoms.get(key).map(|e| &e.state), Some(GeomState::Failed))
    }

    /// A sculpt's shape made from a map of the grid left (`change_store`).
    fn sculpt_of_grid_left(&self, key: &GeomKey, build: u64) -> bool {
        matches!(key, GeomKey::Sculpt { .. }) && build != self.store_changes
    }

    /// A second job can fail after the first one was uploaded (geom_drawn).
    /// Keep its live arena ranges and the corresponding picking geometry.
    fn geometry_failed(&mut self, key: GeomKey, build: u64) {
        if self.sculpt_of_grid_left(&key, build) {
            return;
        }
        if let GeomKey::Mesh { id, lod, alt } = key
            && !self.meshes.on_geometry_done(&id, lod, alt, build)
        {
            return;
        }
        if let Some(e) = self.geoms.get_mut(&key)
            && matches!(e.state, GeomState::Pending)
        {
            e.state = GeomState::Failed;
            self.geom_pending = self.geom_pending.saturating_sub(1);
            // An object waiting for this fallback may already have a
            // different level available. Reconsider it on the next round.
            self.sets.geometry_changed(sync_plan::wait_token(&key));
        }
    }

    fn geom_ref(&mut self, key: GeomKey) {
        if let Some(e) = self.geoms.get_mut(&key) {
            if e.refs == 0 && self.idle_geometry.reuse(&key) && e.zero_since != self.frame {
                // A reference changing hands in this frame is not a
                // return across a detail boundary. Keep the queue class
                // stable for identical (key, zero_since) stamps.
                self.meshes.note_reuse(key);
            }
            e.refs += 1;
        }
    }

    fn geom_unref(&mut self, key: GeomKey) {
        if let Some(e) = self.geoms.get_mut(&key)
            && e.refs > 0
        {
            e.refs -= 1;
            if e.refs == 0 && !matches!(e.state, GeomState::Refused) {
                e.zero_since = self.frame;
                if self.geometry_pressure > 0
                    && let GeomState::Ready(g) = &e.state
                {
                    self.idle_geometry.keep(key, self.frame, g, self.meshes.level_history(&key));
                } else {
                    self.geom_zero.push_back((key, self.frame));
                }
            }
        }
    }

    /// A new geometry entry, unreferenced until an object binds it.
    fn geom_insert(&mut self, key: GeomKey, state: GeomState) {
        if matches!(state, GeomState::Pending) {
            self.geom_pending += 1;
        }
        if let GeomKey::Mesh { id, .. } = key {
            self.meshes.enter_scene(&id);
        }
        let old = self.geoms.insert(
            key,
            GeomEntry {
                state,
                refs: 0,
                zero_since: self.frame,
            },
        );
        if old.is_some_and(|e| matches!(e.state, GeomState::Pending)) {
            self.geom_pending = self.geom_pending.saturating_sub(1);
        }
        self.geom_zero.push_back((key, self.frame));
    }

    fn geom_gc(&mut self, renderer: &mut Renderer) {
        self.cancel_superseded_meshes();
        self.collect_preview_meshes(renderer);
        let now = Instant::now();
        let room = renderer.geometry.retry_room(now);
        let grant = if room.is_some() {
            None
        } else if self.idle_geometry.waiting_for_block() {
            // A timed-out face can only use its own block, even just
            // after a reservation made room for other uploads.
            renderer.geometry.late_mesh_grant().map(geometry_cache::Retry::Late)
        } else {
            renderer
                .upload_retry_window(now)
                .map(|(from, until)| geometry_cache::Retry::Returned(from, until))
        };
        self.collect_geometry(now, room, grant, |face| renderer.free_mesh(face));
    }

    #[cfg(test)]
    fn collect_unused_geometry(&mut self, free: impl FnMut(MeshAlloc)) {
        self.collect_geometry(Instant::now(), None, None, free);
    }

    fn remove_unused_geometry(&mut self, key: GeomKey, mut free: impl FnMut(MeshAlloc)) {
        self.skin_binds.release_hair_cards(&key);
        match self.geoms.remove(&key).map(|e| e.state) {
            Some(GeomState::Ready(g)) => {
                self.idle_geometry.retire(&key);
                for f in g.faces.iter().flatten() {
                    free(*f);
                }
                self.joint_boxes.release(&key);
                self.geom_trash.push(g);
            }
            Some(GeomState::Pending) => self.geom_pending = self.geom_pending.saturating_sub(1),
            _ => {}
        }
        // (what waited for it asks for it again)
        self.sets.geometry_changed(sync_plan::wait_token(&key));
        self.release_mesh_if_unused(key);
    }

    /// Both queues share the work limit. A teleport can release the
    /// previous region's geometries in a single frame.
    fn collect_geometry(
        &mut self,
        now: Instant,
        mut room: Option<MeshSpace>,
        grant: Option<geometry_cache::Retry>,
        mut free: impl FnMut(MeshAlloc),
    ) {
        let mut grant = grant;
        for _ in 0..self.idle_geometry.remaining_checks() {
            let retry = (self.idle_geometry).retry_in_room(now, &mut room, self.geometry_pressure, &self.geoms, grant);
            // Cleaning up unused geometry cannot add a ticket to this
            // release window. Avoid searching it again for every removal.
            if retry.is_none() {
                grant = None;
            }
            let Some((key, since)) = retry
                .or_else(|| {
                    self.geom_zero
                        .pop_front_if(|(_, since)| self.frame.wrapping_sub(*since) > GEOM_KEEP_FRAMES)
                })
                .or_else(|| self.idle_geometry.pop_due(self.frame, self.geometry_pressure))
            else {
                break;
            };
            // referenced again since (or released again later: a later entry)
            if retry.is_some()
                && let GeomKey::Mesh { id, lod, alt } = key
                && let Some(e) = self.geoms.get_mut(&key)
                && e.zero_since == since
                && e.refs > 0
                && matches!(e.state, GeomState::Refused)
            {
                // An inspector or a foot support still holds this level.
                // Resubmit in place so those references stay balanced.
                e.state = GeomState::Pending;
                self.geom_pending += 1;
                self.meshes.want_variant(id, lod, alt);
                continue;
            }
            if retry.is_some() && self.let_go_of_refused_body(key, since) {
                self.remove_unused_geometry(key, &mut free);
                continue;
            }
            if !self
                .geoms
                .get(&key)
                .is_some_and(|e| e.refs == 0 && e.zero_since == since && matches!(e.state, GeomState::Refused) == retry.is_some())
            {
                continue;
            }
            // A cold download or a queued build can outlast the grace
            // period. No draw reference exists until the first bind.
            if self.idle_geometry.wanted(&key)
                && let Some(e) = self.geoms.get_mut(&key)
                && matches!(e.state, GeomState::Pending)
                && self.meshes.level_pending(&key)
            {
                e.zero_since = self.frame;
                self.geom_zero.push_back((key, self.frame));
                continue;
            }
            self.remove_unused_geometry(key, &mut free);
        }
        self.idle_geometry.report(self.geometry_pressure);
        self.geom_trash.empty(&self.jobs);
        debug_assert!(
            !self.frame.is_multiple_of(600)
                || self.geom_pending == self.geoms.values().filter(|e| matches!(e.state, GeomState::Pending)).count(),
            "pending geometry count out of step"
        );
    }

    // Skin bindings belong to the whole mesh, shared by every level.
    fn release_mesh_if_unused(&mut self, key: GeomKey) {
        if let GeomKey::Mesh { id, .. } = key
            && !(0..4 * (HIGH_BANDS + 1)).any(|i| {
                self.geoms.contains_key(&GeomKey::Mesh {
                    id,
                    lod: i & 3,
                    alt: i >> 2,
                })
            })
        {
            self.skin_binds.release(&id);
            self.meshes.leave_scene(&id);
        }
    }

    fn update_mesh_demand(&mut self, idx: usize, wanted: Option<GeomKey>, stand_in: Option<GeomKey>) {
        let g = &mut self.gpu[idx];
        // A refused level becomes pending again on retry. Its previous
        // complete fallback still counts as shown until the new bind.
        let stand_in = stand_in.or_else(|| {
            if g.wanted_geom == wanted
                && g.stands_in()
                && let (Some(key @ GeomKey::Mesh { id, .. }), Some(shown @ GeomKey::Mesh { id: other, .. })) = (wanted, g.geom)
                && id == other
                && matches!(self.geoms.get(&key).map(|e| &e.state), Some(GeomState::Pending))
                && matches!(self.geoms.get(&shown).map(|e| &e.state), Some(GeomState::Ready(_)))
            {
                return Some(shown);
            }
            None
        });
        let previous = std::mem::replace(&mut g.wanted_geom, wanted);
        let fallback = std::mem::replace(&mut g.stand_in, stand_in);
        self.mesh_demand_changed(previous, wanted);
        self.mesh_demand_changed(fallback, stand_in);
    }

    /// Ensure a geometry is (being) built. Returns true when ready.
    fn request_geom(&mut self, key: GeomKey, obj: &Object, need: impl FnOnce() -> MeshNeed) -> bool {
        if let Some(e) = self.geoms.get(&key) {
            if let (GeomKey::Mesh { id, lod, alt }, GeomState::Pending) = (key, &e.state) {
                // (another user of a mesh still downloading: it may be nearer)
                let need = need();
                self.meshes.need_for_view(id, lod, alt, need);
            }
            return matches!(e.state, GeomState::Ready(_));
        }
        // (a failed build is a geometry that failed: drawn without it)
        let failed = move || JobResult::GeometryFailed { key, build: 0 };
        match key {
            GeomKey::Prim { lod, .. } => {
                let params = obj.volume;
                let detail = aurora_prim::volume::DETAIL_SCALES[lod as usize % 4];
                let pool = self.staging.clone();
                self.jobs.spawn_or(
                    move || {
                        let mesh = aurora_prim::generate_volume(&params, detail);
                        JobResult::geometry(key, jobs::volume_to_faces(&mesh), (1.0, mesh.grid_area), pool.as_deref())
                    },
                    failed,
                );
            }
            GeomKey::Flexible { lod, .. } => {
                let params = obj.volume;
                let detail = aurora_prim::volume::DETAIL_SCALES[lod as usize % 4];
                let pool = self.staging.clone();
                self.jobs.spawn_or(
                    move || {
                        let sim = aurora_prim::flexible::Flexible::new(0, 1.0, Vec3::ZERO, Quat::IDENTITY);
                        let mesh = aurora_prim::volume::generate_flexible_volume(
                            &params,
                            detail,
                            &sim.path(Vec3::ZERO, Quat::IDENTITY),
                            Vec3::ONE,
                        );
                        JobResult::geometry(key, jobs::volume_to_faces(&mesh), (1.0, 0.0), pool.as_deref())
                    },
                    failed,
                );
            }
            GeomKey::Sculpt { lod, .. } => {
                let params = obj.volume;
                let detail = aurora_prim::volume::DETAIL_SCALES[lod as usize % 4];
                let Some(tex) = params.sculpt.map(|s| s.texture) else {
                    return false;
                };
                let Some(map) = self.textures.sculpt_map(&tex) else {
                    return false; // wait for the sculpt texture
                };
                let pool = self.staging.clone();
                let build = self.store_changes;
                self.jobs.spawn_or(
                    move || {
                        let mesh = aurora_prim::generate_sculpt(&params, detail, map.width, map.height, map.components, &map.pixels);
                        let mut result = JobResult::geometry(
                            key,
                            jobs::volume_to_faces(&mesh),
                            (mesh.surface_area, mesh.grid_area),
                            pool.as_deref(),
                        );
                        if let JobResult::Geometry { geom, .. } = &mut result {
                            geom.mesh_build = build;
                        }
                        result
                    },
                    move || JobResult::GeometryFailed { key, build },
                );
            }
            GeomKey::SculptPlaceholder { lod, .. } => {
                let params = obj.volume;
                let detail = aurora_prim::volume::DETAIL_SCALES[lod as usize % 4];
                let part = params.sculpt.and_then(|s| self.textures.sculpt_part(&s.texture));
                let pool = self.staging.clone();
                self.jobs.spawn_or(
                    move || {
                        let mesh = match part {
                            Some(map) => aurora_prim::generate_sculpt(&params, detail, map.width, map.height, map.components, &map.pixels),
                            None => aurora_prim::sculpt_placeholder(&params, detail),
                        };
                        JobResult::geometry(
                            key,
                            jobs::volume_to_faces(&mesh),
                            (mesh.surface_area, mesh.grid_area),
                            pool.as_deref(),
                        )
                    },
                    failed,
                );
            }
            GeomKey::Mesh { id, lod, alt } => {
                self.meshes.want_variant(id, lod, alt);
                let need = need();
                self.meshes.need_for_view(id, lod, alt, need);
            }
            GeomKey::Tree { species, lod } => {
                let pool = self.staging.clone();
                self.jobs.spawn_or(
                    move || {
                        let s = aurora_prim::tree::tree_species(Some(species));
                        let mesh = aurora_prim::tree::generate_tree(s, plants::tree_lod(lod));
                        JobResult::geometry(key, jobs::volume_to_faces(&mesh), (1.0, 0.0), pool.as_deref())
                    },
                    failed,
                );
            }
            // (built at once by `request_grass`, which needs the ground)
            GeomKey::Grass { .. } => return false,
            // (uploaded by `ensure_avatar_parts`, built by `avatar_morph`)
            GeomKey::AvatarPart(_) | GeomKey::AvatarMorph { .. } => {}
        }
        self.geom_insert(key, GeomState::Pending);
        false
    }

    /// The geometry of a system body part morphed by an avatar's shape
    /// (`weights`: the effective weight of every visual parameter), built by
    /// a job when no avatar had these weights yet. None when no morph
    /// applies to the part.
    fn avatar_morph(&mut self, part: u8, weights: &HashMap<i32, f32>) -> Option<GeomKey> {
        let lib = self.avatar_lib.clone();
        let (w, hash) = morph::part_weights(lib.parts.get(part as usize)?, weights)?;
        let key = GeomKey::AvatarMorph { part, weights: hash };
        if !self.geoms.contains_key(&key) {
            let pool = self.staging.clone();
            self.jobs.spawn_or(
                move || match lib.parts.get(part as usize) {
                    Some(p) => {
                        let (face, min, max) = morph::morphed(p, &w);
                        JobResult::geometry(key, (vec![Some(face)], min, max), (1.0, 0.0), pool.as_deref())
                    }
                    None => JobResult::GeometryFailed { key, build: 0 },
                },
                move || JobResult::GeometryFailed { key, build: 0 },
            );
            self.geom_insert(key, GeomState::Pending);
        }
        Some(key)
    }

    /// A body part that had no room, still worn: the avatars that wait for it
    /// let go of it, so that their sync asks for it again (`morph_pending`
    /// stays true), in the next frame or once no other part of theirs is still
    /// to come. They keep the part as its file has it meanwhile. False when it
    /// is not one, or nobody waits any more.
    fn let_go_of_refused_body(&mut self, key: GeomKey, since: u32) -> bool {
        let waited = |e: &GeomEntry| e.refs > 0 && e.zero_since == since && matches!(e.state, GeomState::Refused);
        if !matches!(key, GeomKey::AvatarMorph { .. }) || !self.geoms.get(&key).is_some_and(waited) {
            return false;
        }
        for (idx, _) in self.list_index.with(list_index::AVATAR) {
            if let Some(g) = self.gpu.get_mut(idx) {
                g.morph_geoms.retain(|held| *held != key);
            }
        }
        true
    }

    /// Put a prepared geometry in the arena: staged faces are copied by the
    /// GPU (their regions must be ready), the others written from here.
    fn upload_geom(&mut self, renderer: &mut Renderer, key: GeomKey, geom: jobs::PreparedGeom) {
        if self.geom_drawn(&key) {
            log::debug!("{key:?} built twice: the copy is dropped, the geometry drawn stays");
            return;
        }
        let pending = self.geoms.get(&key).is_some_and(|e| matches!(e.state, GeomState::Pending));
        let streamed = pending && self.geometry_pressure > 0 && matches!(key, GeomKey::Mesh { .. });
        let mut gfaces = Vec::with_capacity(geom.faces.len());
        // Only these meshes can give back a partial upload and resubmit
        // it. One-shot geometry still needs the exact-size fallback.
        renderer.geometry.set_retryable(streamed);
        let mut refused = false;
        for face in &geom.faces {
            let Some(face) = face else {
                gfaces.push(None);
                continue;
            };
            if streamed && self.idle_geometry.can_reclaim() {
                let (vertices, indices) = face.counts();
                if let Some(need) = renderer.geometry.missing_for_face(vertices, indices) {
                    self.reclaim_geometry(need, |f| renderer.free_mesh(f));
                }
            }
            let allocation = match face {
                jobs::FaceUpload::Staged(staged) => renderer.upload_mesh_staged(staged),
                jobs::FaceUpload::Memory(g) if g.vertices.is_empty() || g.indices.is_empty() => {
                    gfaces.push(None);
                    continue;
                }
                jobs::FaceUpload::Memory(g) => match &g.skin {
                    Some(sk) => renderer.upload_skinned_mesh(&g.vertices, sk, &g.indices),
                    None => renderer.upload_mesh(&g.vertices, &g.indices),
                },
            };
            // Whatever was asked for comes back, and even with no pressure:
            // the driver may refuse before its budget says that it is short.
            // It was kept without its faces, invisible as long as it was in
            // use.
            if pending && allocation.is_none() {
                refused = true;
                break;
            }
            gfaces.push(allocation);
        }
        renderer.geometry.set_retryable(false);
        if refused {
            // Never replace a complete level with half a garment. Keep
            // its previous level, return the ranges acquired so far and
            // retry from the mesh cache without pinning a staging chunk.
            let space = MeshSpace::from_faces(geom.faces.iter().flatten().map(jobs::FaceUpload::counts));
            let wait = if streamed && renderer.info.small_discrete() {
                renderer.geometry.take_missed_mesh_wait()
            } else {
                None
            };
            self.refuse_mesh(key, gfaces, space, wait, |face| renderer.cancel_mesh_upload(face));
            return;
        }
        // A refused level contributes neither tables nor counts. A job that ran
        // before device selection still has the final streams in CPU memory.
        if matches!(key, GeomKey::Mesh { .. }) && renderer.geometry.skin_slots_enabled() {
            let deferred = geom.skin_slots.is_none();
            let mut ready = geom.skin_slots.unwrap_or_default().into_vec().into_iter().peekable();
            for (i, (face, allocation)) in geom.faces.iter().zip(&gfaces).enumerate() {
                let table = ready.next_if(|(at, _)| *at == i).map(|(_, t)| t);
                let Some(mesh) = *allocation else { continue };
                let input = match face {
                    Some(jobs::FaceUpload::Staged(s)) if s.skinned => None,
                    Some(jobs::FaceUpload::Memory(g)) => {
                        let Some(skin) = g.skin.as_deref().filter(|s| s.len() == g.vertices.len()) else {
                            continue;
                        };
                        deferred.then_some((skin, g.indices.as_slice()))
                    }
                    _ => continue,
                };
                renderer.geometry.remember_skin_slots(mesh, table, input);
            }
        }
        let g = Arc::new(GpuGeom {
            faces: gfaces,
            min: geom.min,
            max: geom.max,
            joint_bounds: geom.joint_bounds,
            pick_faces: geom.pick_faces,
        });
        self.install_uploaded_geometry(key, g);
    }

    fn install_uploaded_geometry(&mut self, key: GeomKey, g: Arc<GpuGeom>) {
        match self.geoms.get_mut(&key) {
            Some(e) => {
                if matches!(std::mem::replace(&mut e.state, GeomState::Ready(g)), GeomState::Pending) {
                    self.geom_pending = self.geom_pending.saturating_sub(1);
                    // A long download can finish just before collection.
                    // Give the sync backlog a chance to bind this result
                    // once, without pinning unused ready levels forever.
                    if e.refs == 0 && self.frame.wrapping_sub(e.zero_since) >= GEOM_KEEP_FRAMES - 120 && self.idle_geometry.wanted(&key) {
                        e.zero_since = self.frame;
                        self.geom_zero.push_back((key, self.frame));
                    }
                }
            }
            None => self.geom_insert(key, GeomState::Ready(g)),
        }
        self.sets.geometry_changed(sync_plan::wait_token(&key));
    }

    /// A geometry arriving for `key` while the one there is already drawn
    /// comes from a second job for the same key: the entry, pending longer
    /// than `GEOM_KEEP_FRAMES` with no object bound to it yet, was collected
    /// by `geom_gc` and asked for again while the first job still ran. The
    /// objects drawing the first one keep the draw commands written when
    /// they bound it, which point into its arena ranges: replacing it freed
    /// those ranges under them, the next uploads took them, and these
    /// objects drew another mesh's vertices (long stretched triangles
    /// across the scene, on rigged and static objects alike). The copy is
    /// dropped instead, the geometry drawn stays.
    fn geom_drawn(&self, key: &GeomKey) -> bool {
        matches!(self.geoms.get(key).map(|e| &e.state), Some(GeomState::Ready(_)))
    }

    fn ensure_avatar_parts(&mut self, renderer: &mut Renderer) {
        let lib = self.avatar_lib.clone();
        for (i, part) in lib.parts.iter().enumerate() {
            let key = GeomKey::AvatarPart(i as u8);
            if self.geoms.contains_key(&key) {
                continue;
            }
            let mut min = Vec3::splat(f32::MAX);
            let mut max = Vec3::splat(f32::MIN);
            for v in &part.vertices {
                let p = Vec3::from_array(v.pos);
                min = min.min(p);
                max = max.max(p);
            }
            let skin = (part.skin.len() == part.vertices.len()).then(|| part.skin.clone());
            let faces = vec![Some(jobs::FaceGeom {
                vertices: part.vertices.clone(),
                indices: part.indices.clone(),
                skin,
            })];
            self.upload_geom(renderer, key, jobs::PreparedGeom::new(faces, min, max, false, None));
            if let Some(e) = self.geoms.get_mut(&key) {
                e.refs = u32::MAX / 2; // permanent
            }
        }
    }

    // ------------------------------------------------------------ results

    /// Textures, or meshes, wait for their staging memory to be given to the
    /// GPU, and none of them can be copied meanwhile.
    fn uploads_starved(&self) -> bool {
        let meshes = &self.geom_waiting;
        self.textures.uploads_starved() || !meshes.is_empty() && !meshes.iter().any(|(_, geom, _)| geom.ready())
    }

    /// A teleport reaches `step`.
    pub fn travels(&mut self, step: Travel) {
        texture_trace::note(texture_trace::Step::Travel, step.number());
        let now = Instant::now();
        match step {
            Travel::Granted(_) => self.detail_return.leaves(now),
            Travel::Arrived(_) => self.share.arrives(now),
            _ => {}
        }
        self.textures.travels(step, &self.jobs, now);
    }

    /// A frame begins: what it gives to what has just come. `usual`: its
    /// share when little comes; `hidden`: a screen hides the world; `screen`:
    /// the rate of the screen, if the frames wait for it.
    pub fn share_frame(&mut self, renderer: &Renderer, usual: std::time::Duration, hidden: bool, screen: Option<f32>) {
        self.lod_hold.end_frame();
        let frame = arrival_share::Frame {
            usual,
            waiting: self.stats.sync_backlog + self.job_rx.len() + self.geom_waiting.len() + self.removals.len(),
            hidden,
            screen,
            headset: renderer.vr_engaged(),
            now: Instant::now(),
        };
        self.share.begin(&frame, |longest, apart| renderer.spare_time(longest, apart));
    }

    /// Main-thread time given to what had just come, since the start.
    pub fn given_to_arrivals(&self) -> std::time::Duration {
        self.share.given_in_all
    }

    /// A session begins on `grid` (`TextureStreamer::enter_grid`).
    pub fn enter_grid(&mut self, grid: &str, demo: bool) {
        self.textures.enter_grid(grid, demo);
    }

    /// The session ends, or the viewer (`TextureStreamer::leave_places`).
    pub fn leave_places(&mut self) {
        self.textures.leave_places(&self.jobs);
    }

    pub fn process_results(&mut self, renderer: &mut Renderer, net: &NetClient) {
        use crate::frame_profile::Part;
        let t0 = Instant::now();
        texture_trace::frame(self.frame.into());
        // what the jobs staged so far becomes copyable (once a frame, before
        // the geometry here and the textures in `stream`)
        renderer.prepare_uploads(false, self.uploads_starved());
        self.take_staging(renderer);
        for face in self.left_faces.drain(..) {
            renderer.free_mesh(face);
        }
        self.textures.clear_grid_left(renderer);
        let began = Instant::now();
        // Three kinds of results share the budget, each with a part of it so
        // that none starves the others, and each at least one a frame: the
        // objects (the first half: their geometry whose staging chunk became
        // copyable, then what the jobs finished), downloads (up to three
        // quarters), finished textures; the jobs again have the rest. (They
        // came last once: at a return to a known place, where thousands of
        // textures finish at once, one geometry a frame was left, and those
        // that waited held the staging memory of the next ones.)
        // An arrival has them by the thousand, some twenty microseconds each:
        // frames a millisecond longer bring them all half a second sooner.
        let budget = self.share.for_results(self.job_rx.len() > ARRIVAL);
        let mut placed = 0;
        let now = Instant::now();
        while self.geom_delayed.front().is_some_and(|d| d.0 <= now) {
            if let Some((_, key, geom, area)) = self.geom_delayed.pop_front() {
                self.geom_waiting.push((key, geom, area));
            }
        }
        let mut waiting = std::mem::replace(&mut self.geom_waiting, std::mem::take(&mut self.geom_waiting_spare));
        for (key, geom, area) in waiting.drain(..) {
            if geom.ready() && (placed == 0 || t0.elapsed() < budget / 2) {
                placed += 1;
                self.place_geometry(renderer, key, geom, area);
            } else {
                self.geom_waiting.push((key, geom, area));
            }
        }
        self.geom_waiting_spare = waiting;
        let t = self.parts.lap(Part::Geometry, t0);
        let t = self.take_jobs(renderer, t, &|taken| taken == 0 || t0.elapsed() < budget / 2);
        let mut fetched = 0;
        while fetched == 0 || t0.elapsed() < budget * 3 / 4 {
            let Ok(r) = net.fetch_results.try_recv() else {
                break;
            };
            fetched += 1;
            let kind = r.key & (0xF << 60);
            if kind == textures::FETCH_KIND_TEXTURE {
                self.textures.on_fetch(r);
            } else if kind == meshes::FETCH_KIND_MESH {
                self.meshes.on_mesh_reply(r, &self.jobs, &self.avatar_lib.rig);
            } else if kind == meshes::FETCH_KIND_MATERIAL {
                self.materials.on_fetch(r, &self.jobs);
            } else if kind == anim::FETCH_KIND_ANIM {
                let rig = self.avatar_lib.rig.clone();
                self.anims.on_fetch(r, &self.jobs, &rig);
            } else if kind == sounds::FETCH_KIND_SOUND {
                self.sounds.on_fetch(r, &self.jobs);
            } else if kind == settings::FETCH_KIND_SETTINGS {
                self.settings.on_fetch(r, &self.jobs);
            } else if kind == crate::world::landmarks::FETCH_KIND_LANDMARK {
                self.landmark_results.push(r);
            } else if kind == textures::FETCH_KIND_EXPORT
                && let Some(unused) = self.export_originals.on_fetch(r)
            {
                self.jobs.discard(unused);
            }
        }
        let t = self.parts.lap(Part::Fetched, t);
        self.textures.take_finished((budget * 7 / 8).saturating_sub(t0.elapsed()));
        let t = self.parts.lap(Part::Decoded, t);
        self.take_jobs(renderer, t, &|_| t0.elapsed() < budget);
        if !self.job_rx.is_empty() {
            texture_trace::note(texture_trace::Step::Behind, self.job_rx.len() as u64);
        }
        self.share.gives(began.elapsed());
        self.geom_trash.empty(&self.jobs);
    }

    /// Takes what the jobs finished, in the order they did (the levels of a
    /// mesh come before any geometry of it), as long as `more` allows it of
    /// as many as were taken. `t`: when the time that they take begins; the
    /// time it ends is returned.
    fn take_jobs(&mut self, renderer: &mut Renderer, mut t: Instant, more: &dyn Fn(usize) -> bool) -> Instant {
        use crate::frame_profile::Part;
        let mut taken = 0;
        while more(taken) {
            let Ok(r) = self.job_rx.try_recv() else {
                break;
            };
            taken += 1;
            let part = if matches!(r, JobResult::Geometry { .. }) {
                Part::Geometry
            } else {
                Part::Decoded
            };
            match r {
                // staged in the pool of a GPU device lost since (`forget_gpu`):
                // dropped, the next sync asks for it again
                JobResult::Geometry { geom, .. } if !geom.staged_in(self.staging.as_deref()) => {}
                JobResult::Geometry {
                    key,
                    geom,
                    area,
                    grid_area,
                } => {
                    if grid_area > 0.0 && !self.sculpt_of_grid_left(&key, geom.mesh_build) {
                        self.grid_area.insert(key, grid_area);
                    }
                    self.finish_geometry(renderer, key, geom, area)
                }
                JobResult::GeometryFailed { key, build } => self.geometry_failed(key, build),
                JobResult::GeometrySame { key, build } => self.geometry_same(key, build),
                JobResult::GeometryDeferred { key, build } => self.geometry_deferred(key, build),
                JobResult::GeometryNotKept { key, build } => self.geometry_not_kept(key, build),
                JobResult::MeshCache { id, grid, arrival } => self.meshes.on_cache(id, grid, arrival.map(|a| *a)),
                JobResult::MeshPart { id, arrival } => self.meshes.on_part(id, *arrival, &self.jobs),
                JobResult::Material { id, grid, material } => self.materials.on_job(id, grid, material),
                bump @ JobResult::LegacyBump { .. } => {
                    self.textures.on_legacy_bump_job(bump);
                }
                JobResult::Done => {}
                other => self.textures.on_job(other),
            }
            t = self.parts.lap(part, t);
        }
        t
    }

    /// A geometry built by a job goes to the GPU, or waits for a coming
    /// frame while another job still writes in its staging chunk.
    fn finish_geometry(&mut self, renderer: &mut Renderer, key: GeomKey, geom: jobs::PreparedGeom, area: f32) {
        if let Some(delay) = geom_arrival_delay() {
            self.geom_delayed.push_back((Instant::now() + delay, key, geom, area));
            return;
        }
        if geom.ready() {
            self.place_geometry(renderer, key, geom, area);
        } else {
            self.geom_waiting.push((key, geom, area));
        }
    }

    /// Put a geometry whose staged data is copyable in the arena.
    fn place_geometry(&mut self, renderer: &mut Renderer, key: GeomKey, geom: jobs::PreparedGeom, area: f32) {
        if self.sculpt_of_grid_left(&key, geom.mesh_build) {
            return;
        }
        texture_trace::note(texture_trace::Step::Placed, 0);
        let mut key = key;
        if let GeomKey::Mesh { id, lod, alt } = key {
            if geom.first_high != 0 {
                let Some(light) = self.accept_cached_high(id, geom.first_high, geom.mesh_build) else {
                    return;
                };
                key = light;
            } else if !self.meshes.on_level_prepared(&id, lod, alt, geom.mesh_build) {
                return;
            }
            if self.geometry_pressure > 0 && !self.geoms.get(&key).is_some_and(|e| matches!(e.state, GeomState::Pending)) {
                // Expired or duplicate result. In particular do not grow the
                // arena again for a request which was collected in transit.
                return;
            }
        }
        if matches!(key, GeomKey::Sculpt { .. }) {
            self.sculpt_area.insert(key, area);
        }
        self.upload_geom(renderer, key, geom);
    }

    // ------------------------------------------------------------ objects

    /// Changing a click action leaves geometry, textures and draw lists intact.
    fn update_click_records(&mut self, records: &mut aurora_render::arena::RecordStore, idx: usize, action: u8) {
        let g = &self.gpu[idx];
        if g.hud || g.is_avatar || g.faces.is_empty() {
            return;
        }
        let ignored = action == crate::interaction::code::IGNORE;
        let changed = if ignored {
            self.ignored_draws.insert(idx)
        } else {
            self.ignored_draws.remove(&idx)
        };
        if changed {
            for face in &g.faces {
                if let Some(mut rec) = records.get(face.record).copied() {
                    rec.set_ignore_object_pick(ignored);
                    records.set(face.record, rec);
                }
            }
        }
    }

    /// Free the draw records of an object's faces.
    fn drop_faces(&mut self, renderer: &mut Renderer, idx: usize, g: &mut ObjGpu) {
        self.ignored_draws.remove(&idx);
        for f in g.faces.drain(..) {
            renderer.records.free(f.record);
            self.slot_users.remove(&(f.base_slot, idx as u32));
        }
    }

    /// Takes an object's drawing away while it stays in the world (a
    /// stopped plant, a hidden large surface).
    fn stop_drawing(&mut self, renderer: &mut Renderer, world: &mut World, idx: usize) {
        if let Some(mut g) = self.gpu.get_mut(idx).map(std::mem::take) {
            self.release_obj(renderer, idx, &mut g);
        }
        self.anchors.forget(idx);
        self.pick.remove(idx);
        self.list_index.remove(idx);
        if let Some(object) = world.objects.get_mut_untracked(idx) {
            object.render.needs_records = false;
            object.shape_dirty = false;
            object.material_dirty = false;
        }
    }

    fn release_obj(&mut self, renderer: &mut Renderer, idx: usize, g: &mut ObjGpu) {
        self.flexibles.remove(&idx);
        self.rez.forget(idx);
        if let Some(fade) = self.lod_fade.take(idx) {
            self.end_lod_fade(renderer, idx, fade, false);
        }
        self.arrivals.forget(idx);
        self.drop_faces(renderer, idx, g);
        for t in g.tex_ids.drain(..) {
            self.textures.release(&t);
        }
        if let Some(k) = g.geom.take() {
            self.geom_unref(k);
        }
        for k in g.morph_geoms.drain(..) {
            self.geom_unref(k);
        }
        g.morph_pending = false;
        self.mesh_demand_changed(g.wanted_geom.take(), None);
        self.mesh_demand_changed(g.stand_in.take(), None);
        g.material_ids.clear();
    }

    /// Object `idx` is about to take geometry `new` in place of `old`: when
    /// that is a change of level that fades (lod_fade.rs), its faces become
    /// the old level, kept drawn with `old` and their textures until the fade
    /// is over, and the faces built next fade in (`finish_faces`). Whether
    /// it does: `old` stays referenced, by the fade.
    fn start_lod_fade(&mut self, renderer: &mut Renderer, idx: usize, (old, new): (GeomKey, GeomKey), hud: bool, now: Instant) -> bool {
        let Some(g) = self.gpu.get_mut(idx) else {
            return false;
        };
        // (rigged and avatars: their records follow a skeleton's palette; the
        // CPU lists draw only the current faces)
        if !self.lod_fade.enabled
            || hud
            || g.rigged
            || g.is_avatar
            || g.faces.is_empty()
            || !lod_fade::level_change(old, new)
            || !renderer.gpu_culling()
        {
            return false;
        }
        let start_ms = renderer.anim_clock().ms(now);
        let old_faces = std::mem::take(&mut g.faces);
        let old_tex = std::mem::take(&mut g.tex_ids);
        let out = aurora_render::lod_fade_value(DrawRecord::LOD_FADE_OUT, start_ms);
        for f in &old_faces {
            // (the faces built next note themselves as the slot's users)
            self.slot_users.remove(&(f.base_slot, idx as u32));
            renderer.records.set_lod_fade(f.record, out);
            renderer.records.set_face(f.record, lod_fade::leaving(cull_face(f, idx, false)));
        }
        let fade = lod_fade::Fade {
            old_geom: old,
            old_faces,
            old_tex,
            start_ms,
            end: now + lod_fade::duration(),
        };
        // a change while one fades: the level before goes at once, the one
        // that was fading in fades out from here
        if let Some(before) = self.lod_fade.start(idx, fade) {
            self.end_lod_fade(renderer, idx, before, false);
        }
        true
    }

    /// The fade of object `idx` is over, or cut short: its old level goes
    /// (records, geometry, textures) and, when `restore`, its faces are drawn
    /// in their own passes again.
    fn end_lod_fade(&mut self, renderer: &mut Renderer, idx: usize, fade: lod_fade::Fade, restore: bool) {
        for f in &fade.old_faces {
            renderer.records.free(f.record);
        }
        self.geom_unref(fade.old_geom);
        for t in &fade.old_tex {
            self.textures.release(t);
        }
        if restore && let Some(g) = self.gpu.get(idx) {
            for (fi, f) in g.faces.iter().enumerate() {
                renderer.records.set_lod_fade(f.record, 0);
                renderer.records.set_face(f.record, cull_face(f, idx, fi == 0));
            }
        }
    }

    /// Ends the fades of level of detail that are over (lod_fade.rs); every
    /// one when the setting was turned off.
    pub fn update_lod_fades(&mut self, renderer: &mut Renderer, now: Instant) {
        for (idx, fade) in self.lod_fade.take_over(now, !self.lod_fade.enabled) {
            self.end_lod_fade(renderer, idx, fade, true);
        }
    }

    /// Free GPU state for removed objects.
    ///
    /// Within `budget`: a region going away removes thousands of objects in
    /// one frame (2.7 ms for 6,000). The rest waits its turn, still drawn
    /// for a few frames; a slot taken again by a new object is released
    /// before that object is synced (`release_slot`).
    pub fn collect_garbage(&mut self, renderer: &mut Renderer, store: &mut ObjectStore, budget: std::time::Duration) {
        store.graveyard.clear();
        let now = Instant::now();
        // (`sync` gave the derez its kills already; no derez without the world)
        store.killed.clear();
        for i in std::mem::take(&mut store.removed_slots) {
            if self.removal_pending.len() <= i {
                self.removal_pending.resize(i + 1, false);
            }
            // (removed, taken again and removed again before its turn: once)
            if !std::mem::replace(&mut self.removal_pending[i], true) {
                self.removals.push_back(i);
            }
        }
        if self.removals.is_empty() {
            return;
        }
        let deadline = Instant::now() + budget;
        let mut done = 0u32;
        // (what a derez still draws waits for its end: rez.rs)
        let mut held = Vec::new();
        while let Some(i) = self.removals.pop_front() {
            if self.rez.holds(i, now) {
                held.push(i);
                continue;
            }
            self.release_slot(renderer, i);
            done += 1;
            // (the clock read every few objects: each costs under a microsecond)
            if done.is_multiple_of(16) && Instant::now() >= deadline {
                break;
            }
        }
        self.removals.extend(held);
    }

    /// Release the GPU state left in slot `i` by a removed object, if it
    /// still waits for it: a slot reused since holds the old object's
    /// state, and the new object is built from scratch.
    fn release_slot(&mut self, renderer: &mut Renderer, i: usize) {
        if !self.removal_pending.get(i).copied().unwrap_or(false) {
            return;
        }
        self.removal_pending[i] = false;
        self.sets.forget(i);
        self.anchors.forget(i);
        self.pick.remove(i);
        self.list_index.remove(i);
        self.worn_reach.remove(i);
        self.bom_stale.remove(&i);
        if let Some(mut g) = self.gpu.get_mut(i).map(std::mem::take) {
            if g.is_avatar {
                self.impostors.forget(i);
                self.avatar_keep_full.remove(&i);
                self.far_avatars.remove(&i);
            }
            // (something worn left: its wearer's bake slots)
            if let Some(wearer) = g.owner_avatar {
                self.bom_stale.insert(wearer);
            }
            self.release_obj(renderer, i, &mut g);
        }
        renderer.cull.objects.set(i, CullObject::NONE);
    }

    /// Slots whose texels the renderer could not stage (app/lost_textures.rs):
    /// the streamer's textures and the scene's own are sent again. Returns
    /// the slots none of them holds. Slots refused a layer on retry go
    /// to `refused`.
    pub fn send_lost_textures(&mut self, slots: &[u32], renderer: &mut Renderer, refused: &mut Vec<u32>) -> Vec<u32> {
        let mut left = self.textures.send_again(slots, renderer, refused, &mut 0);
        // (each of these holds two slots, lost together or not)
        self.banlines.texture_lost(&mut left, renderer);
        self.snow_detail.texture_lost(&mut left, renderer, refused);
        self.water_foam.texture_lost(&mut left, renderer, refused);
        self.light_beam.texture_lost(&mut left, renderer, refused);
        self.spinning_cat.texture_lost(&mut left, renderer);
        self.loading_logos
            .texture_lost(&mut left, refused, |slot, levels| renderer.replace_texture(slot, levels));
        left.retain(|&slot| !self.land_overlays.texture_lost(slot));
        left
    }

    /// Release everything (logout, or the graphics card is lost).
    pub fn clear(&mut self, renderer: &mut Renderer) {
        self.detail_return = Default::default();
        self.remote_soles = Default::default();
        self.foot_scope.clear();
        self.release_foot_support();
        self.flexibles.clear();
        let mut gpus = std::mem::take(&mut self.gpu);
        for (idx, g) in gpus.iter_mut().enumerate() {
            self.release_obj(renderer, idx, g);
        }
        // (emptied, with the room it had)
        gpus.clear();
        self.gpu = gpus;
        self.removals.clear();
        self.removal_pending.clear();
        self.shelter_holds.clear();
        self.slot_users.clear();
        self.pick.reset();
        self.list_index.reset();
        self.worn_reach = Default::default();
        renderer.cull.objects.reset();
        for (_, r) in self.regions.drain() {
            for (_, c) in r.chunks {
                renderer.free_mesh(c.alloc);
                renderer.records.free(c.record);
            }
            r.surface.free(renderer, &mut self.textures);
        }
        self.water.clear(renderer);
        self.studio_stage.clear(renderer);
        self.loading_logos.clear(renderer);
        self.bokeh_lights.clear(renderer);
        // (their meshes and records are this renderer's: a recovery or a
        // relog makes them again)
        self.tumbleweeds.clear(renderer);
        self.light_pillars = Default::default();
        self.debris_textures.clear(renderer);
        self.banlines.clear(renderer);
        self.spinning_cat.clear(renderer);
        self.portals.clear(renderer);
        self.creation_preview.clear(renderer);
        self.build_hologram.clear(renderer);
        self.physics_shapes.clear(renderer);
        self.land_overlays.clear(renderer);
        self.particles.clear(&mut self.textures);
        for id in self.probe_lights.take_textures() {
            self.textures.release(&id);
        }
        // (our avatar is a first appearance again at the next login)
        self.loading = Default::default();
        self.last_origin = None;
        self.sets.clear();
        self.mat_changes.clear_users();
        self.anchors.clear();
        self.hud_roots.clear();
        self.selection_contours.clear();
        self.give_marks = Default::default();
        self.posed_slots.clear();
        self.hair_record_sync.clear();
        self.attachment_rebind.clear();
        self.hair_name_requests.clear();
        self.hair_wind_exposure.clear();
        self.attachment_poses.clear();
        self.palette_free.extend(self.palette_slots.values().copied());
        self.palette_retired = true;
        let headers = self.retire_weather(renderer);
        if !headers.is_empty() && !renderer.device_lost() {
            renderer.clear_palette_headers(&self.palettes, &headers);
        }
        self.palette_slots.clear();
        self.motions.clear();
        self.palette_free.clear();
        self.palette_fresh.clear();
        self.palette_count = self.live_morphs.slots;
        self.live_morphs.uploaded = false;
    }

    /// The assets come from another store from now on: a login on another grid
    /// (`cache::grid_store`). An id names one asset on one grid only, so what
    /// is held from the grid left goes, and what is on its way for it is not
    /// taken. Asked before the login's request, once `clear` let every object
    /// go; nothing on the same grid, whose assets stay for the relog. True
    /// when the store changed.
    pub fn change_store(&mut self, dir: &std::path::Path) -> bool {
        if dir == self.textures.cache_dir() {
            return false;
        }
        log::info!("cache: another grid, its assets have their own store");
        self.store_changes += 1;
        // (the Build window lets it go at its next frame only)
        self.release_inspected_mesh();
        // (a prim's shape comes from its parameters, on any grid)
        let from_asset = |key: &GeomKey| {
            matches!(
                key,
                GeomKey::Mesh { .. } | GeomKey::Sculpt { .. } | GeomKey::SculptPlaceholder { .. }
            )
        };
        let theirs: Vec<GeomKey> = self
            .geoms
            .iter()
            .filter(|(key, e)| e.refs == 0 && from_asset(key))
            .map(|(key, _)| *key)
            .collect();
        let mut faces = std::mem::take(&mut self.left_faces);
        for key in theirs {
            self.remove_unused_geometry(key, |face| faces.push(face));
        }
        self.left_faces = faces;
        self.geom_trash.empty(&self.jobs);
        // (an answer still to come goes nowhere: its channel is dropped)
        self.legacy_mats = Default::default();
        // A mesh ID can refer to a different body on another grid. Drop
        // pending decode replies together with the sampled contact meshes.
        self.chest_decode_cache = ChestDecodeCache::default();
        self.sculpt_area.retain(|key, _| !from_asset(key));
        self.grid_area.retain(|key, _| !from_asset(key));
        self.textures.change_grid(dir.to_path_buf(), &self.jobs);
        self.meshes.change_grid(dir.to_path_buf(), &self.jobs);
        self.materials.change_grid(dir.to_path_buf());
        self.anims.change_grid(dir.to_path_buf());
        self.sounds.change_grid(crate::cache::sound_store(dir));
        self.settings.change_grid(dir.to_path_buf());
        true
    }

    /// The GPU device is lost (app/gpu_recovery.rs): what the scene holds on
    /// `old` is released through `clear`'s bookkeeping (CPU only: nothing
    /// waits on the lost device), with what a logout keeps besides: the
    /// geometry cache, the environment and projector textures, the
    /// impostors. The world stays: `clear` forgets the render origin, whose
    /// change at the next `sync` marks every object and terrain chunk dirty,
    /// and all of it is built again on the new renderer ([`Self::adopt_gpu`]).
    pub fn forget_gpu(&mut self, old: &mut Renderer) {
        for (id, _) in std::mem::take(&mut self.env_tex) {
            if !id.is_nil() {
                self.textures.release(&id);
            }
        }
        self.face_pattern.forget(&mut self.textures);
        // (the world's too, set aside while the Avatar Studio is open)
        let world = self.world_lights.as_mut().map(|kept| std::mem::take(&mut kept.textures));
        for (_, (id, _)) in std::mem::take(&mut self.light_textures)
            .into_iter()
            .chain(world.into_iter().flatten())
        {
            self.textures.release(&id);
        }
        // the snow's and the water's own textures, made again on the new
        // renderer (`clear` keeps them: a logout or a teleport keeps the
        // renderer)
        self.snow_detail.forget_gpu();
        self.water_foam.forget_gpu();
        self.light_beam.forget_gpu();
        self.clear(old);
        // every GpuGeom holds allocations of the lost device's arena. The
        // tables go to the trash thread whole (`Jobs::discard`), as the
        // geometries collected each frame do: freeing them touches every
        // geometry's picking faces and joint bounds, and after a driver
        // reset Windows has often paged the viewer's memory out, so each
        // free read it back from the disk first. Two freeze reports
        // (#2997, #2998) stopped there, in `forget_gpu`, with the window
        // not answering for 10 s.
        self.jobs.discard((
            std::mem::take(&mut self.geoms),
            std::mem::take(&mut self.geom_waiting),
            std::mem::take(&mut self.geom_delayed),
        ));
        self.geom_trash.empty(&self.jobs);
        // (ranges of the lost device's arena)
        self.left_faces.clear();
        self.geom_zero.clear();
        self.idle_geometry = geometry_cache::IdleGeometry::new();
        self.geom_pending = 0;
        self.geom_waiting_spare.clear();
        self.joint_boxes = Default::default();
        self.skin_binds = Default::default();
        self.sculpt_area.clear();
        self.grid_area.clear();
        self.surface_measured.clear();
        self.surface_hidden.clear();
        self.surface_scanned = 0;
        self.grass.clear();
        self.impostors = Default::default();
        self.far_avatars.clear();
        // Blender Live's images: installed again from its snapshot
        self.preview_images.clear();
        self.preview_appearances.clear();
        self.meshes.gpu_reset();
        // set again from the new renderer at the next `sync`
        self.staging = None;
    }

    /// The renderer's staging pool for the streamers' jobs, taken once (and
    /// again for the renderer of a GPU recovery, `adopt_gpu`).
    fn take_staging(&mut self, renderer: &mut Renderer) {
        if self.staging.is_some() {
            return;
        }
        let pool = renderer.staging_pool();
        self.textures.set_staging(Some(pool.clone()));
        // (AURORA_TEXTURE_BC7=0: every texture stays RGBA8, to compare)
        let wanted = std::env::var("AURORA_TEXTURE_BC7").map_or(true, |v| v != "0");
        self.textures.bc7 = wanted && renderer.textures.bc7();
        // (AURORA_TEXTURE_BC7_CACHE=0: every texture decoded from its JPEG 2000
        // data at each visit)
        self.textures.uses_pack = std::env::var("AURORA_TEXTURE_BC7_CACHE").map_or(true, |v| v != "0");
        log::info!(
            "textures: BC7 compression {} (GPU support: {})",
            if self.textures.bc7 { "on" } else { "off" },
            renderer.textures.bc7()
        );
        self.meshes.staging = Some(pool.clone());
        self.staging = Some(pool);
    }

    /// The new renderer of a GPU recovery: every texture held gets a slot of
    /// it and is uploaded again from memory or the disk cache, and the jobs
    /// stage into its pool from now on (the imports published again at once
    /// need it).
    pub fn adopt_gpu(&mut self, new: &mut Renderer) {
        self.textures.gpu_reset(new);
        self.take_staging(new);
    }

    /// The nearest avatar the ray `(origin, dir)` meets before `far`, and
    /// where: the hover search leaves avatars out (the cursor's actions are
    /// the objects'), the world's hover tips name them. Each avatar is the
    /// upright capsule of `pick_at` narrowed to the body: `pick_at` tests a
    /// point already on the avatar, a ray would meet that one in the air
    /// around the head and shoulders.
    pub fn avatar_on_ray(&self, world: &World, (origin, dir): (Vec3, Vec3), far: f32) -> Option<(usize, Vec3)> {
        const RADIUS: f32 = 0.3;
        let mut best: Option<(f32, usize)> = None;
        for (idx, o) in world.objects.avatars() {
            // not ours: the camera behind it keeps it under the pointer
            if o.full_id == world.agent_id {
                continue;
            }
            let Some(g) = self.gpu.get(idx).filter(|g| g.is_avatar && !g.faces.is_empty()) else {
                continue;
            };
            let Some(t) = ray_capsule(origin, dir, g.center, RADIUS, -1.1, 0.95) else {
                continue;
            };
            if t <= far && best.is_none_or(|(b, _)| t < b) {
                best = Some((t, idx));
            }
        }
        best.map(|(t, idx)| (idx, origin + dir * t))
    }

    /// What is at a picked world point: an avatar (capsule test) or the most
    /// specific object whose oriented box contains the point.
    pub fn pick_at(&self, world: &World, point: Vec3, now: Instant) -> Option<usize> {
        self.pick_at_filtered(world, point, now, false)
    }

    fn pick_at_filtered(&self, world: &World, point: Vec3, now: Instant, skip_ignored: bool) -> Option<usize> {
        let mut best: Option<(f32, usize)> = None;
        for (idx, g) in self.gpu.iter().enumerate() {
            if g.faces.is_empty() || g.hud {
                continue;
            }
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            if skip_ignored && o.click_action == crate::interaction::code::IGNORE {
                continue;
            }
            if g.is_avatar {
                let rel = point - g.center;
                if Vec3::new(rel.x, rel.y, 0.0).length() < 0.6 && (-1.25..=1.15).contains(&rel.z) {
                    return Some(idx);
                }
                continue;
            }
            if g.owner_avatar.is_some() && o.visual_volume().is_mesh() {
                continue; // rigged / worn mesh: the avatar capsule handles it
            }
            let scale = o.visual_scale_at(now).max(Vec3::splat(0.01));
            // the geometry centre lies in the prim box: farther than the box
            // diagonal plus the tolerance, the point cannot be inside
            if !g.rigged && g.radius > 0.0 && (point - g.center).length() > scale.length() + 0.2 {
                continue;
            }
            let Some((pos, rot, _)) = Self::object_transform(world, idx, now, 0) else {
                continue;
            };
            let local = rot.inverse() * (point - pos);
            let tol = Vec3::splat(0.06);
            if (local.abs() - (scale * 0.5 + tol)).max_element() <= 0.0 {
                let volume = scale.x * scale.y * scale.z;
                if best.is_none_or(|(v, _)| volume < v) {
                    best = Some((volume, idx));
                }
            }
        }
        best.map(|(_, i)| i)
    }

    /// Keep the sky / water textures resident; returns their slots (0 until loaded).
    pub fn env_textures(&mut self, renderer: &mut Renderer, ids: [Uuid; 6]) -> [u32; 6] {
        let mut out = [0u32; 6];
        for (i, id) in ids.iter().enumerate() {
            if self.env_tex[i].0 != *id {
                let old = self.env_tex[i].0;
                let slot = if id.is_nil() {
                    0
                } else {
                    self.textures.acquire(renderer, *id, TexSource::Asset)
                };
                if !old.is_nil() {
                    self.textures.release(&old);
                }
                self.env_tex[i] = (*id, slot);
            }
            if !id.is_nil() {
                self.textures.note_usage_fixed(id, 2048.0);
                if self.textures.is_ready(id) {
                    out[i] = self.env_tex[i].1;
                }
            }
        }
        out
    }

    /// Nearest visible mirror (SL hero probe: a box reflection probe flagged
    /// as mirror, plane through its center along its local +Z, facing the camera).
    pub fn find_mirror(&self, world: &World, view: &CullView, now: Instant) -> Option<aurora_render::MirrorParams> {
        let mut best: Option<(f32, aurora_render::MirrorParams)> = None;
        // in index order: of two mirrors at the same distance, the first wins
        for &idx in &self.mirror_objects {
            if !self.gpu.get(idx).is_some_and(|g| g.mirror) {
                continue;
            }
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            let Some((pos, rot, hud)) = Self::object_transform(world, idx, now, 0) else {
                continue;
            };
            let d = pos.distance(view.eye);
            if hud || d > self.draw_distance || !view.sphere_visible(pos, (o.visual_scale_at(now) * 0.5).length()) {
                continue;
            }
            let normal = rot * Vec3::Z;
            if normal.dot(view.eye - pos) < 0.0 {
                continue;
            }
            if best.as_ref().is_some_and(|(bd, _)| *bd <= d) {
                continue;
            }
            let to_box = Mat4::from_scale_rotation_translation(o.visual_scale_at(now).max(Vec3::splat(0.01)), rot, pos).inverse();
            best = Some((
                d,
                aurora_render::MirrorParams {
                    point: pos,
                    normal,
                    world_to_box: to_box,
                },
            ));
        }
        best.map(|(_, m)| m)
    }

    fn object_geom_key(o: &Object, lod: u8) -> Option<GeomKey> {
        use aurora_prim::params::{LL_PCODE_LEGACY_GRASS, LL_PCODE_LEGACY_TREE};
        // (LL_PCODE_TREE_NEW objects are never created by the Legacy
        // Viewer: LLViewerObject::createObject returns none for them)
        match o.pcode {
            LL_PCODE_LEGACY_TREE => {
                let species = o
                    .tree_species
                    .filter(|&s| (s as usize) < aurora_prim::tree::TREE_SPECIES.len())
                    .unwrap_or(0);
                // (a trunk past the finest four: not drawn, tree_detail.rs)
                if lod == plants::NOT_DRAWN {
                    return None;
                }
                return Some(GeomKey::Tree { species, lod: lod.min(3) });
            }
            LL_PCODE_LEGACY_GRASS => {
                if lod == plants::NOT_DRAWN {
                    return None;
                }
                return Some(GeomKey::Grass {
                    id: o.full_id,
                    hash: plants::grass_hash(o),
                });
            }
            _ => {}
        }
        if o.is_avatar() || o.is_tree() || o.pcode != aurora_prim::params::LL_PCODE_VOLUME {
            return None;
        }
        if o.visual_volume().is_mesh() {
            return o.visual_volume().sculpt.map(|s| GeomKey::Mesh {
                id: s.texture,
                lod,
                alt: 0,
            });
        }
        if o.is_flexible() {
            return Some(GeomKey::Flexible {
                id: o.full_id,
                hash: o.visual_volume().cache_key(),
                lod,
            });
        }
        if o.visual_volume().is_sculpt() {
            return Some(GeomKey::Sculpt {
                hash: o.visual_volume().cache_key(),
                lod,
            });
        }
        Some(GeomKey::Prim {
            hash: o.visual_volume().cache_key(),
            lod,
        })
    }

    /// World (render-space) transform of an object, following parents. For
    /// an avatar: its root (pelvis) position, shape offset included.
    pub fn object_transform(world: &World, idx: usize, now: Instant, depth: u32) -> Option<Xf> {
        Self::object_transform_in(world, idx, now, depth, None)
    }

    /// `object_transform` as the world has it, whatever moment of a strobe's
    /// recording is put back: the Avatar Studio's stage follows our avatar, not
    /// its poses.
    pub fn object_transform_own(world: &World, idx: usize, now: Instant) -> Option<Xf> {
        Self::object_transform_live(world, idx, now, 0, None)
    }

    /// Object position before its own avatar shape and hover offsets.
    /// Camera focus must use this directly: adding then subtracting offsets
    /// loses precision and couples the view to the renderer's pose timing.
    pub fn object_transform_unshifted(world: &World, idx: usize, now: Instant) -> Option<Xf> {
        Self::object_transform_raw(world, idx, now, 0, None)
    }

    /// An avatar's standing height from its shape, before mesh joint
    /// overrides (the server's agent size), once its skeleton is built.
    pub fn neutral_body_height(&self, avatar: &Uuid) -> Option<f32> {
        self.skeletons.get(avatar).map(|s| s.neutral_body_height)
    }

    /// An avatar's pelvis-to-foot after mesh joint overrides, once its
    /// skeleton is built: the joint measurement
    /// `LLAvatarAppearance::computeBodySize` keeps for RLVa `@adjustheight`
    /// (Firestorm, indra/llappearance/llavatarappearance.cpp, getPelvisToFoot),
    /// leg-joint overrides of worn meshes included.
    pub fn pelvis_to_foot(&self, avatar: &Uuid) -> Option<f32> {
        self.skeletons
            .get(avatar)
            .map(|s| s.pelvis_to_foot)
            .filter(|v| v.is_finite() && *v > 0.0)
    }

    /// Where our avatar's object is (render space) while it sits on another:
    /// its seat-relative position through the seat's transform, without the
    /// shape offset of the drawn root (sitting branch of
    /// LLAgent::setPositionAgent). None when standing or before the seat is
    /// known.
    pub fn seated_agent_position(world: &World, now: Instant) -> Option<Vec3> {
        let idx = world.objects.index_of_uuid(&world.agent_id)?;
        let o = world.objects.get(idx).filter(|o| o.parent_id != 0)?;
        world.objects.parent_of(o)?;
        Self::object_transform_raw(world, idx, now, 0, None).map(|(p, _, _)| p)
    }

    /// `object_transform`, taking the parents' transforms from `cache` when
    /// they were placed this frame (same `now`, so the same result).
    fn object_transform_in(world: &World, idx: usize, now: Instant, depth: u32, cache: Option<&XfCache>) -> Option<Xf> {
        // (a moment of a strobe's recording: where it stood, on nothing)
        if !world.replayed.is_empty()
            && let Some(&(p, r)) = world.objects.get(idx).and_then(|o| world.replayed.get(&o.full_id))
        {
            return Some((p, r, false));
        }
        Self::object_transform_live(world, idx, now, depth, cache)
    }

    /// The same without the moment put back.
    fn object_transform_live(world: &World, idx: usize, now: Instant, depth: u32, cache: Option<&XfCache>) -> Option<Xf> {
        let (p, r, hud) = Self::object_transform_raw(world, idx, now, depth, cache)?;
        let o = world.objects.get(idx)?;
        let dz = if o.is_avatar() {
            world.avatar_shape_dz.get(&o.full_id).copied().unwrap_or(0.0)
                + world.appearance_hover(&o.full_id)
                + world.water_visual_dz(&o.full_id)
        } else {
            0.0
        };
        // updateRootPositionAndRotation: a seated root follows the full seat
        // rotation; hover is in avatar-local space (vehicles can tilt).
        let offset = if o.is_avatar() && o.parent_id != 0 {
            r * (Vec3::Z * dz)
        } else if o.is_avatar() {
            // (and sideways with the deck it stands on, as it rocks)
            world.water_visual_shift(&o.full_id).with_z(dz)
        } else {
            Vec3::Z * dz
        };
        // a floating root rides the wind's sea, its linkset and who sits on
        // it with it (water_ride.rs)
        if o.parent_id == 0
            && !o.is_avatar()
            && let Some((heave, tilt, pivot)) = world.water_ride.pose(&o.full_id)
        {
            // (turned about its waterline under its hull's middle)
            let (p, r) = crate::movement::water_ride::place(p, r, heave, tilt, pivot);
            return Some((p, r, hud));
        }
        Some((p + offset, r, hud))
    }

    fn object_transform_raw(world: &World, idx: usize, now: Instant, depth: u32, cache: Option<&XfCache>) -> Option<Xf> {
        let o = world.objects.get(idx)?;
        // (the photo mode's frozen world holds our avatar too)
        let held = world.objects.held_pose(o);
        let (p, mut r) = if let Some(pose) = held {
            pose
        } else if o.full_id == world.agent_id && world.agent.has_local_control() {
            // The agent is already in main-region coordinates. Its object
            // can still belong to the previous/next region during an arrival.
            (
                world.agent.position - world.region_offset(o.key.region)?,
                world.agent.body_rotation(),
            )
        } else {
            let (mut p, r) = world.objects.predicted(o, now);
            // LLViewerObject::interpolateLinearMotion: an avatar that is
            // extrapolated does not sink into the land
            if o.is_avatar() && o.parent_id == 0 && o.velocity != Vec3::ZERO {
                p.z = world.avatar_floor(o, p).map_or(p.z, |floor| p.z.max(floor));
            }
            (p, r)
        };
        // a seated avatar turned on purpose keeps that turn until the
        // simulator reports its rotation
        if o.parent_id != 0
            && held.is_none()
            && o.is_avatar()
            && let Some(snap) = world.seat_snaps.get(&o.full_id)
            && snap.parent_id == o.parent_id
            && snap.reported == o.rotation
        {
            r = snap.local;
        }
        // a standing avatar is drawn turned toward where it goes
        if o.parent_id == 0
            && o.is_avatar()
            && let Some(b) = world.bodies.get(&o.full_id)
        {
            r = b.rotation;
        }
        if o.parent_id == 0 || depth > 16 {
            let off = world.region_offset(o.key.region)?;
            return Some((off + p, r, false));
        }
        let pidx = world.objects.parent_of(o)?;
        let parent = world.objects.get(pidx)?;
        let (pp, pr, phud) = match cache.and_then(|c| c.get(pidx)) {
            Some(xf) => xf,
            None => Self::object_transform_in(world, pidx, now, depth + 1, cache)?,
        };
        if parent.is_avatar() && o.state != 0 {
            // attachment root: relative to the attachment point (the frame
            // the GPU places worn objects from, anchors.rs), at most 3.5 m
            // from it (draw_limits.rs)
            let p = draw_limits::attachment_offset(p);
            let anchors::AttachFrame { pos: apos, rot: arot, hud } = anchors::attach_frame(world, parent, o.attachment_point());
            if hud {
                let offset = if parent.full_id == world.agent_id {
                    world.hud_scales.offset(o.full_id)
                } else {
                    Vec3::ZERO
                };
                return Some((apos + arot * p + offset, arot * r, true));
            }
            let pos = pp + pr * (apos + arot * p);
            return Some((pos, pr * arot * r, hud));
        }
        Some((
            pp + pr * (p * if phud { world.hud_scale(idx) } else { 1.0 }),
            (pr * r).normalize(),
            phud,
        ))
    }

    /// The photo's isolation (`snapshot::isolate`) and the hidden rendering
    /// types (`render_types`): what they leave out is flagged, every object
    /// again when one of them changes, else those synced this frame (an
    /// object arriving, one attached or linked); and while choosing in the
    /// scene, what is chosen is outlined, every prim and attachment of it.
    fn sync_photo_isolation(&mut self, renderer: &mut Renderer, world: &World, synced: &[usize]) {
        use crate::snapshot::isolate;
        let iso = &world.photo_isolation;
        let types = self.hidden_types;
        // (hidden, unseen); a HUD is no rendering type: it stays
        let preview = world.has_preview_copy();
        // the picture a strobe's poses are compared with has none of them, and a moment
        // those that were there
        let gone: Arc<[Uuid]> = self.replay.as_ref().map_or_else(
            || Arc::from([]),
            |replay| {
                let out = |id: &&Uuid| replay.leaves_out(id);
                replay.subjects.iter().filter(out).copied().collect()
            },
        );
        let left_out = |idx: usize, hud: bool| {
            if !hud && replay::among(world, &gone, idx) {
                return (true, false);
            }
            // the AO and import previews' skeletons (world/ao_preview.rs):
            // posed for their stages, drawn nowhere
            if (!hud && types.hides_object(world, idx)) || (preview && world.on_ao_preview(idx)) {
                return (true, false);
            }
            match isolate::object_view(world, idx) {
                isolate::View::Drawn => (false, false),
                isolate::View::Unseen => (false, true),
                isolate::View::Gone => (true, false),
            }
        };
        let studio_roots = if world.avatar_studio {
            isolate::studio_roots(world)
        } else {
            Vec::new()
        };
        if self.photo_isolation_version != iso.version
            || self.hidden_types_applied != types
            || self.studio_visible != world.avatar_studio
            || self.studio_roots != studio_roots
        {
            self.photo_isolation_version = iso.version;
            self.hidden_types_applied = types;
            self.studio_visible = world.avatar_studio;
            self.studio_roots = studio_roots;
            for (idx, g) in self.gpu.iter_mut().enumerate() {
                let out = left_out(idx, g.hud);
                if (g.hidden, g.unseen) != out {
                    (g.hidden, g.unseen) = out;
                    renderer.cull.objects.set(idx, g.cull_object(idx, self.anchors.of(idx)));
                }
            }
        } else if iso.hides() || types.any_object() || world.avatar_studio || preview || !gone.is_empty() {
            for &idx in synced {
                if let Some(g) = self.gpu.get_mut(idx) {
                    (g.hidden, g.unseen) = left_out(idx, g.hud);
                }
            }
        }
        self.find_recorded(world);
        if self.replay_flagged != gone {
            let was = std::mem::replace(&mut self.replay_flagged, gone.clone());
            for idx in replay::families(world, was.iter().chain(gone.iter())) {
                if let Some(g) = self.gpu.get_mut(idx) {
                    (g.hidden, g.unseen) = left_out(idx, g.hud);
                    renderer.cull.objects.set(idx, g.cull_object(idx, self.anchors.of(idx)));
                    self.list_index.set(idx, g);
                }
            }
        }
        self.photo_marks.clear();
        if iso.picking {
            let mut stack: Vec<usize> = iso.chosen().iter().filter_map(|id| world.objects.index_of_uuid(id)).collect();
            while let Some(idx) = stack.pop() {
                if self.photo_marks.insert(idx)
                    && let Some(o) = world.objects.get(idx)
                {
                    stack.extend(world.objects.children_of(&o.key).iter().copied());
                }
            }
        }
    }

    /// Outline the avatar `avatar` (an object index) and everything it
    /// wears while an inventory drag would give to it, as the photo's
    /// chosen subjects are (#991); `None` once the drag leaves it. Read again
    /// at each call: what it wears may arrive meanwhile.
    pub fn mark_give_target(&mut self, world: &World, avatar: Option<usize>) {
        let (target, marks) = &mut self.give_marks;
        if avatar.is_none() && target.is_none() {
            return;
        }
        *target = avatar;
        marks.clear();
        let mut stack: Vec<usize> = avatar.into_iter().collect();
        while let Some(idx) = stack.pop() {
            if marks.insert(idx)
                && let Some(o) = world.objects.get(idx)
            {
                stack.extend(world.objects.children_of(&o.key).iter().copied());
            }
        }
    }

    fn sync_parcel_crossings(&mut self, world: &mut World) {
        if world.parcel_visibility.active() {
            // Anchored attachments normally follow their wearer entirely on the
            // GPU. A parcel crossing must also visit those subtrees this frame.
            let crossings: Vec<_> = self
                .sets
                .own_moving
                .as_slice()
                .iter()
                .copied()
                .filter(|&idx| {
                    world.objects.get(idx).is_some_and(|o| o.is_avatar() || o.parent_id == 0)
                        && self
                            .gpu
                            .get(idx)
                            .is_some_and(|g| g.parcel_hidden == world.parcel_object_visible(idx))
                })
                .collect();
            let mut visited = std::collections::HashSet::new();
            let mut stack: Vec<_> = crossings.into_iter().map(|idx| (idx, 0)).collect();
            while let Some((idx, depth)) = stack.pop() {
                if depth >= sync_sets::MAX_DEPTH || !visited.insert(idx) {
                    continue;
                }
                if let Some(o) = world.objects.get_mut_untracked(idx) {
                    o.render.needs_records = true;
                    let key = o.key;
                    self.sets.dirty.insert(idx);
                    stack.extend(world.objects.children_of(&key).iter().map(|&child| (child, depth + 1)));
                }
            }
        }
    }

    /// LLWorld::shiftRegions (indra/newview/llworld.cpp) and
    /// LLPipeline::shiftObjects (indra/newview/pipeline.cpp): an origin shift
    /// changes transforms, not the region-local terrain mesh.
    fn update_origin(&mut self, world: &mut World) -> bool {
        let origin = world.main_origin();
        if origin == self.last_origin {
            return false;
        }
        if let (Some(old), Some(new)) = (self.last_origin, origin) {
            let shift = Vec3::new((old.0 as f64 - new.0 as f64) as f32, (old.1 as f64 - new.1 as f64) as f32, 0.0);
            for state in self.flexibles.values_mut() {
                state.sim.shift(shift);
            }
        }
        // clear/forget_gpu discards all allocations but keeps the world's
        // received heightmaps. A fresh renderer still needs a full upload.
        if self.last_origin.is_none() {
            for region in world.regions.values_mut() {
                region.dirty_chunks.extend(0..region.heightmap.chunk_count());
            }
        }
        self.last_origin = origin;
        for (idx, object) in world.objects.slots.iter_mut().enumerate() {
            if let Some(object) = object {
                object.render.needs_records = true;
                self.sets.dirty.insert(idx);
            }
        }
        true
    }

    /// LLDrawable's damping uses the preceding view's visibility and camera
    /// distance, rounded to centimetres by LLDrawable::updateDistance.
    pub fn drawable_damping_view(&self, idx: usize) -> Option<crate::world::motion::DampingView> {
        let gpu = self.gpu.get(idx)?;
        let view = self.last_cull.as_ref()?;
        let (center, radius) = gpu.sphere();
        // render_hud_attachments (llviewerdisplay.cpp) sorts HUD drawables
        // with a camera at (-1, 0, 0), independent of the world camera.
        let eye = if gpu.hud { Vec3::NEG_X } else { view.eye };
        let distance = (center.distance(eye) * 100.0).round() * 0.01;
        let visible = if gpu.hud {
            self.hud_own.binary_search(&idx).is_ok()
        } else {
            view.sphere_visible(center, radius)
        };
        // LLDrawable::isVisible tests the spatial entry/group, not its
        // drawn faces (LLPipeline::stateSort marks visibility before face
        // classification). rebuild_faces omits fully transparent geometry;
        // that must not cancel its transform's damping, which also moves
        // visible children, particles and floating text.
        Some(crate::world::motion::DampingView {
            distance_squared: distance * distance,
            visible: !gpu.hidden && !gpu.parcel_hidden && visible,
        })
    }

    /// Bring GPU records up to date, visiting only the objects that need it
    /// (sync_sets.rs): what moves (avatars, their attachments, moving
    /// linksets), what changed, what waits for its geometry, and this
    /// frame's LOD slice. Their placement (transform, detail level, bounds)
    /// is computed in parallel, parents' level first so children reuse the
    /// parents' transforms; transform-only updates are then applied in turn
    /// (unchanged records are not uploaded again), the rest goes through the
    /// full `sync_object`. What an avatar wears is placed by the GPU from
    /// the anchors written here (anchors.rs) and is not visited.
    pub fn sync(&mut self, renderer: &mut Renderer, world: &mut World, view: &CullView) {
        self.finish_mesh_lod_resets(world, Instant::now());
        self.update_surface_protection(world);
        if self.parcel_visibility_version != world.parcel_visibility.version {
            self.parcel_visibility_version = world.parcel_visibility.version;
            for (idx, object) in world.objects.slots.iter_mut().enumerate() {
                if let Some(object) = object {
                    object.render.needs_records = true;
                    self.sets.dirty.insert(idx);
                }
            }
        }
        if self.objects_unloaded != self.hidden_types.unloaded {
            self.objects_unloaded = self.hidden_types.unloaded;
            for (idx, object) in world.objects.slots.iter_mut().enumerate() {
                if let Some(object) = object.as_mut().filter(|o| !o.is_avatar()) {
                    object.render.needs_records = true;
                    self.sets.dirty.insert(idx);
                }
            }
        }
        for (idx, id) in self.attachment_rebind.drain(..) {
            if let Some(o) = world.objects.get_mut_untracked(idx).filter(|o| o.full_id == id) {
                o.render.needs_records = true;
                o.material_dirty = true;
                self.sets.dirty.insert(idx);
            }
        }
        let rlva_state = (
            world.rlva.camera_texture(),
            world.rlva.has("showself"),
            world.rlva.has("showselfhead"),
        );
        if self.rlva_render_state != rlva_state {
            if self.rlva_render_state.0 != rlva_state.0 {
                self.rlva_pbr_snapshot(world, rlva_state.0.is_some());
            }
            self.rlva_render_state = rlva_state;
            for (idx, object) in world.objects.slots.iter_mut().enumerate() {
                if let Some(object) = object {
                    object.render.needs_records = true;
                    object.material_dirty = true;
                    self.sets.dirty.insert(idx);
                    if object.is_avatar()
                        && let Some(gpu) = self.gpu.get_mut(idx)
                    {
                        gpu.tex_generation = u64::MAX;
                    }
                }
            }
        }
        self.rebuild_reslotted(world);
        use crate::frame_profile::Part;
        let t0 = Instant::now();
        let mut slow = self.sync_slow.map(|limit| sync_slow::SlowSync::new(limit, t0));
        let step = |slow: &mut Option<sync_slow::SlowSync>, name| {
            if let Some(s) = slow {
                s.step(name);
            }
        };
        self.world_frame();
        self.ensure_avatar_parts(renderer);
        step(&mut slow, "parts");
        // (the derez of what was killed first: it looks for walls in the world)
        let kills = std::mem::take(&mut world.objects.killed);
        if !kills.is_empty() {
            self.note_kills(renderer, world, kills, Instant::now());
        }
        let began = Instant::now();
        self.collect_garbage(renderer, &mut world.objects, self.share.for_objects() / 2);
        self.share.gives(began.elapsed());
        step(&mut slow, "garbage");
        // Classify our own bakes before the first acquire at login.
        self.textures.set_agent(&world.agent_id);
        self.update_shown_bakes(world);
        // settings assets the environment waits for (the default day, the
        // environment selector's items)
        for id in world.eep.wanted_settings() {
            match self.settings.get(id) {
                settings::SettingsState::Ready(s) => world.eep.on_settings(id, Some(s)),
                settings::SettingsState::Failed => world.eep.on_settings(id, None),
                settings::SettingsState::Pending => {}
            }
        }

        if self.update_origin(world) {
            renderer.cut_motion_history();
            renderer.rebase_world();
            self.water.clear(renderer);
        }

        step(&mut slow, "origin");
        self.sync_terrain(renderer, world, view.eye);
        self.water
            .sync(renderer, world, view.eye, self.planet_radius, self.water_effects.geometry.is_some());
        step(&mut slow, "terrain");

        if self.gpu.len() < world.objects.slots.len() {
            self.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        }
        // the GPU object table covers every slot (an attachment's avatar
        // index is always in it, as in the CPU lists)
        renderer.cull.objects.ensure_len(self.gpu.len());
        let now = self.held_at.unwrap_or_else(Instant::now);
        let n = world.objects.slots.len();
        let agent = world.agent_id;
        // what a move of its own held out of the rain's shelter map comes
        // back into it: its linkset synced once more, which finds it still
        self.end_shelter_holds(world, now);
        // objects changed since the last frame
        let mut touched = std::mem::take(&mut self.touched_tmp);
        world.objects.take_touched(&mut touched);
        for &idx in &touched {
            // a new object in the slot of a removed one not released yet
            self.release_slot(renderer, idx);
            self.note_worn_change(world, idx);
            // a new object: its first sync waits its turn, without a
            // place in this frame's list
            if world.objects.is_arrival(idx) {
                self.sets.arrivals.push(idx);
                continue;
            }
            let rigged = self.gpu.get(idx).is_some_and(|g| g.moves_with_skeleton(self.anchors.of(idx)));
            self.sets.touched(&world.objects, agent, idx, rigged);
            if let Some(object) = world.objects.get_mut_untracked(idx)
                && std::mem::take(&mut object.render.click_pick_dirty)
            {
                self.update_click_records(&mut renderer.records, idx, object.click_action);
            }
            // (its click action or flags may have changed)
            self.pick.changed(idx);
        }
        touched.clear();
        self.touched_tmp = touched;
        self.sync_parcel_crossings(world);
        step(&mut slow, "touched");
        // a new material generation: the faces using materials are rebuilt
        let mat_gen = self.materials.generation;
        if mat_gen != self.sets.seen_mat_gen {
            self.sets.seen_mat_gen = mat_gen;
            let targeted = mat_changes::mode() == mat_changes::Mode::Targeted;
            for &idx in self.sets.material_users.as_slice() {
                if targeted && !self.mat_changes.candidate(idx) {
                    continue;
                }
                if self
                    .gpu
                    .get(idx)
                    .is_some_and(|g| self.mat_changes.stale(&g.material_ids, g.mat_generation, mat_gen))
                {
                    self.mat_changes.retry(idx);
                    self.sets.dirty.insert(idx);
                    if let Some((_, wearer)) = Self::wearer_avatar(world, idx) {
                        self.bom_stale.insert(wearer);
                    }
                }
            }
            self.mat_changes.checked();
        }
        // detail level checks: by events, or the slice of every object
        let events = !sync_sets::slice_mode();
        let dt = self.last_sync.replace(now).map_or(0.0, |last| (now - last).as_secs_f32());
        let second = view.second.map(|s| (s.eye, s.lod_scale, s.lens));
        let camera_moved = self
            .sets
            .lod
            .advance(view.eye, second, self.lod_factor, self.fov_y, self.tree_lod_factor);
        if let Some(s) = &view.second {
            self.sets.lod.enter(&s.planes);
        }
        self.check_focus_band(world, view.eye, view.second.as_ref(), now);
        if events {
            self.note_hud_changes(world);
        }
        let list = {
            let state = FrameState {
                gpu: &self.gpu,
                anchors: &self.anchors,
                geoms: &self.geoms,
                textures: &self.textures,
                mat_gen,
                mat_changes: &self.mat_changes,
                still_huds: events,
            };
            let checks = if events {
                sync_sets::LodChecks::Events {
                    anchored: self.anchors.members(),
                    dt,
                    camera_moved,
                }
            } else {
                sync_sets::LodChecks::Slice
            };
            self.sets.frame_list(&world.objects, agent, self.frame, n, &state, checks)
        };
        self.stats.synced = list.items.len();
        self.stats.rebuilt = 0;
        let mut check = self.sync_check.take();
        if let Some(c) = &mut check {
            c.listed(list.sources, list.lod_checked);
        }
        let t_part = self.parts.lap(Part::SyncList, t0);
        step(&mut slow, "list");

        // (the animated objects' boxes first: their rigged meshes' level)
        self.update_anim_boxes(world, now);
        // placement in parallel, one level of the parent chains at a time
        self.xf_cache.next_frame(n);
        let mut plans: Vec<(usize, Plan)> = Vec::with_capacity(list.items.len());
        for level in list.levels() {
            // (a few objects, as the avatars' level: this thread alone)
            let planned: Vec<Vec<(usize, Plan)>> = {
                let ctx = self.sync_ctx(world, &renderer.records, view.eye, view.second, now);
                frame_par::fold(
                    &level,
                    PLAN_GRAIN,
                    || Vec::with_capacity(PLAN_GRAIN.chunk),
                    |mut part, &idx| {
                        part.push((idx, ctx.plan(idx)));
                        part
                    },
                )
            };
            for part in planned {
                for (idx, plan) in &part {
                    if let Some(xf) = plan.xf() {
                        self.xf_cache.set(*idx, xf);
                    }
                }
                plans.extend(part);
            }
        }
        let t_part = self.parts.lap(Part::SyncPlan, t_part);
        step(&mut slow, "plan");
        // what the avatars' attachments show of their bakes, for those the
        // loop below syncs in full and that need it looked at again
        self.bom_ready = self.bom_masks_due(world, &plans);
        let t_part = self.parts.lap(Part::SyncMasks, t_part);
        step(&mut slow, "masks");
        let mut synced: Vec<usize> = plans.iter().map(|(idx, _)| *idx).collect();
        // Moves and avatars are applied whatever they cost. The other full
        // syncs (new objects, geometry bound, faces rebuilt) only while the
        // frame's budget lasts: the rest waits in the backlog, served
        // nearest first, and the faces a waiting object already has keep
        // following it.
        let mut budget = FullSyncBudget::new(self.share.for_objects());
        for (idx, plan) in plans {
            let kind = check.as_ref().and_then(|_| {
                world
                    .objects
                    .get(idx)
                    .map(|o| sync_check::Kind::of(world, idx, o, self.gpu.get(idx), self.anchors.of(idx)))
            });
            let mut note = |outcome| {
                if let (Some(c), Some(kind)) = (&mut check, kind) {
                    c.visited(kind, outcome);
                }
            };
            match plan {
                Plan::Move(m) => {
                    note(if m.changed {
                        sync_check::Outcome::Moved
                    } else {
                        sync_check::Outcome::Checked
                    });
                    if let Some(s) = &mut slow {
                        s.moved();
                    }
                    self.apply_move(renderer, world, idx, m)
                }
                Plan::Full { xf, interim } => {
                    let avatar = self.gpu.get(idx).is_some_and(|g| g.is_avatar) || world.objects.get(idx).is_some_and(|o| o.is_avatar());
                    // (without a transform the sync only notes that the
                    // object still waits for its parent)
                    let now_or_never = avatar || xf.is_none();
                    if !now_or_never && self.sets.arrivals.contains(idx) {
                        // listed with its parent: its turn comes with the
                        // other new objects
                        note(sync_check::Outcome::Waiting);
                        continue;
                    }
                    if now_or_never || (self.sets.backlog.is_empty() && budget.allows()) {
                        note(sync_check::Outcome::Full);
                        let started = Instant::now();
                        self.sets.backlog.remove(idx);
                        self.sync_object(renderer, world, idx, now, view, xf);
                        self.after_full_sync(world, idx, mat_gen);
                        if avatar {
                            self.parts.add(Part::SyncAvatars, started.elapsed().as_secs_f32() * 1000.0);
                        }
                        if let Some(s) = &mut slow {
                            let kind = if avatar { sync_slow::Full::Avatar } else { sync_slow::Full::Listed };
                            s.full(kind, idx, started);
                        }
                        if !now_or_never {
                            budget.spend(started.elapsed());
                        }
                    } else {
                        note(sync_check::Outcome::Waiting);
                        if let Some(m) = interim {
                            self.apply_move(renderer, world, idx, m);
                        }
                        let distance = xf.map_or(0.0, |(pos, _, _)| pos.distance(view.eye));
                        self.sets.backlog.push(idx, distance);
                    }
                }
            }
        }
        // (the other full syncs of the frame find their own)
        self.bom_ready.clear();
        // New objects first, for half of the time left at most: what they
        // ask for (a geometry to build, a mesh to download) takes the
        // longest to come, and the objects already waiting for their faces
        // keep the other half.
        step(&mut slow, "apply");
        let reserve = budget.left() / 2;
        let (before, started) = (synced.len(), Instant::now());
        self.sync_arrivals(renderer, world, now, view, mat_gen, &mut budget, reserve, &mut synced);
        if let Some(s) = &mut slow {
            s.fulls(sync_slow::Full::Arrival, synced.len() - before, started);
        }
        step(&mut slow, "arrivals");
        while budget.allows() {
            let Some(idx) = self.sets.backlog.pop() else {
                break;
            };
            let started = Instant::now();
            self.sync_object(renderer, world, idx, now, view, None);
            self.after_full_sync(world, idx, mat_gen);
            synced.push(idx);
            if let Some(s) = &mut slow {
                s.full(sync_slow::Full::Backlog, idx, started);
            }
            budget.spend(started.elapsed());
        }
        step(&mut slow, "backlog");
        let (before, started) = (synced.len(), Instant::now());
        self.sync_arrivals(
            renderer,
            world,
            now,
            view,
            mat_gen,
            &mut budget,
            std::time::Duration::ZERO,
            &mut synced,
        );
        if let Some(s) = &mut slow {
            s.fulls(sync_slow::Full::Arrival, synced.len() - before, started);
        }
        step(&mut slow, "arrivals");
        self.share.gives(budget.spent());
        self.stats.sync_backlog = self.sets.backlog.len() + self.sets.arrivals.len();
        if let Some(c) = &mut check {
            let range = c.sweep_range(self.gpu.len());
            let end = range.end >= self.gpu.len();
            c.swept(self.lod_behind(world, &renderer.records, view.eye, view.second, now, range), end);
            if c.frame() {
                c.write();
            }
        }
        self.sync_check = check;
        step(&mut slow, "check");
        let t_part = self.parts.lap(Part::SyncApply, t_part);
        self.update_anchors(renderer, world, now, self.sync_check.is_some());
        let dirty = self.skin_binds.take_dirty();
        renderer.set_skin_binds(self.skin_binds.list(), &dirty);
        let t_part = self.parts.lap(Part::SyncAnchors, t_part);
        step(&mut slow, "anchors");
        self.sync_flexibles(renderer, world, &synced, now, view);
        self.sync_grass_ground(renderer, world, now, &mut synced);
        let t_part = self.parts.lap(Part::SyncFlexibles, t_part);
        step(&mut slow, "flexibles");
        self.sync_photo_isolation(renderer, world, &synced);
        // GPU object table: bounds and flags of what was synced (unchanged
        // entries are not uploaded); the same bounds for the hover search,
        // the same flags for the lists
        for idx in synced {
            if let Some(g) = self.gpu.get(idx) {
                renderer.cull.objects.set(idx, g.cull_object(idx, self.anchors.of(idx)));
                self.pick.set(idx, hover::PickEntry::of(g));
                self.list_index.set(idx, g);
                self.note_worn_reach(idx);
            }
        }
        // the objects fading in after their arrival
        let on = self.edge_fade.on;
        let gpu = &self.gpu;
        let arrivals_at = self.arrivals_at.unwrap_or(now);
        for (idx, arrive) in self
            .arrivals
            .step(on, arrivals_at, |idx| gpu.get(idx).is_some_and(|g| !g.faces.is_empty()))
        {
            if let Some(g) = self.gpu.get_mut(idx) {
                g.arrive = arrive;
                renderer.cull.objects.set(idx, g.cull_object(idx, self.anchors.of(idx)));
            }
        }
        for idx in crate::world::object_motion_trace::slots() {
            let Some(o) = world.objects.get(idx) else { continue };
            let Some(gpu) = self.gpu.get(idx) else { continue };
            let Some(expected) = Self::object_transform(world, idx, now, 0) else {
                continue;
            };
            let local = world.objects.predicted(o, now);
            let model = gpu.faces.first().and_then(|f| renderer.records.get(f.record)).map(|r| {
                let local = Mat4::from_cols_array_2d(&r.model);
                // The vertex shader also applies the moving object's or
                // attachment's palette anchor. Compare the final matrix,
                // as update_anchors' mover verification does.
                self.anchors
                    .of(idx)
                    .and_then(|a| self.palettes.get(a.matrix as usize))
                    .map_or(local, |anchor| Mat4::from_cols_array_2d(anchor) * local)
            });
            let damping_view = self.drawable_damping_view(idx);
            log::info!(
                "object motion trace: render slot={idx} cpu_raw_gap={:?} model_cpu_gap={:?} turn_gap={:?} raw_size={:?} shown_size={:?} faces={} built_faces={} hidden={} parcel_hidden={} anchor={} visible={:?} distance2={:?} parent_slot={:?}",
                (local.0 - o.position).to_array(),
                model.map(|m| (m.w_axis.truncate() - expected.0).to_array()),
                model.map(|m| m.to_scale_rotation_translation().1.angle_between(expected.1)),
                o.scale.to_array(),
                o.visual_scale().to_array(),
                gpu.faces.len(),
                gpu.built_faces,
                gpu.hidden,
                gpu.parcel_hidden,
                self.anchors.of(idx).is_some(),
                damping_view.map(|v| v.visible),
                damping_view.map(|v| v.distance_squared),
                world.objects.parent_of(o),
            );
        }
        step(&mut slow, "tables");

        self.geom_gc(renderer);
        let t_part = self.parts.lap(Part::SyncApply, t_part);
        step(&mut slow, "geom_gc");
        self.stats.objects = world.objects.len();
        self.stats.geometries = self.geoms.len();
        self.stats.geom_pending = self.geom_pending;
        self.stats.jobs = self.jobs.pending();
        self.stats.sync_ms = t0.elapsed().as_secs_f32() * 1000.0;
        // Textures changed alpha class (first texels, a finer level): the
        // faces using their slots are classified again (new faces are
        // classified when built).
        let mut changed = std::mem::take(&mut self.alpha_changes_tmp);
        // Textures showing their first pixels: the rez effect looks at
        // the objects using them (rez.rs) instead of walking them all.
        self.textures.take_first_texels(&mut changed);
        self.rez_first_texels(renderer, &changed);
        changed.clear();
        self.textures.take_alpha_changes(&mut changed);
        if !changed.is_empty() {
            self.reclassify_slots(renderer, &changed);
            changed.clear();
        }
        self.alpha_changes_tmp = changed;
        self.parts.lap(Part::SyncAlpha, t_part);
        if let Some(watch) = &mut self.sculpt_watch {
            watch.poll(world, &self.gpu, &self.textures, now);
        }
        if let Some(mut s) = slow {
            s.step("alpha");
            let gpu = &self.gpu;
            let name = |idx: usize| match world.objects.get(idx) {
                Some(o) => {
                    let kind = sync_check::Kind::of(world, idx, o, gpu.get(idx), self.anchors.of(idx));
                    let faces = gpu.get(idx).map_or(0, |g| g.faces.len());
                    format!("{kind:?} {} ({faces} faces)", o.key.local_id)
                }
                None => format!("removed slot {idx}"),
            };
            if let Some(line) = s.line(name) {
                log::info!("{line}");
            }
        }
    }

    /// Textures given a slot after a full table, or rebound to/from local
    /// files (`TextureStreamer::take_reslotted`): the objects and avatars
    /// whose faces still hold the previous slot are built again. One pass
    /// over the objects only after a slot transition, never for pixel-only
    /// local reloads.
    fn rebuild_reslotted(&mut self, world: &mut World) {
        let mut ids = std::mem::take(&mut self.reslotted_tmp);
        self.textures.take_reslotted(&mut ids);
        if !ids.is_empty() {
            let t0 = Instant::now();
            let wanted: std::collections::HashSet<Uuid> = ids.iter().copied().collect();
            let mut rebuilt = 0;
            for (idx, g) in self.gpu.iter_mut().enumerate() {
                if !g.tex_ids.iter().any(|t| wanted.contains(t)) {
                    continue;
                }
                let Some(o) = world.objects.get_mut_untracked(idx) else {
                    continue;
                };
                o.render.needs_records = true;
                o.material_dirty = true;
                if g.is_avatar {
                    // (the body parts: `needs_full`)
                    g.tex_generation = u64::MAX;
                }
                self.sets.dirty.insert(idx);
                rebuilt += 1;
            }
            log::info!(
                "texture table: {rebuilt} objects drawing {} textures given a slot again are built again ({} objects looked at in {:.2} ms)",
                wanted.len(),
                self.gpu.len(),
                t0.elapsed().as_secs_f64() * 1000.0
            );
            ids.clear();
        }
        self.reslotted_tmp = ids;
    }

    /// Classify again the faces whose base texture is in one of `slots`
    /// (found through `slot_users`, not by a pass over every face of the
    /// scene, which ran in most frames while textures arrive); the changed
    /// ones update their record's alpha mode, their GPU face entry and
    /// their object's `special` flag. Shadow shaders use the same face
    /// mode as the lists.
    fn reclassify_slots(&mut self, renderer: &mut Renderer, slots: &[u32]) {
        let alpha = &self.textures.alpha_by_slot;
        let channel = &self.textures.alpha_channel_by_slot;
        // Aurora Weather's foliage (the canopy map): marked on the records
        let foliage = &self.textures.foliage_by_slot;
        for &slot in slots {
            for &(_, idx) in self.slot_users.range((slot, 0)..=(slot, u32::MAX)) {
                let idx = idx as usize;
                let Some(g) = self.gpu.get_mut(idx) else {
                    continue;
                };
                let neither_rigged_nor_hud = !g.rigged && !g.hud;
                let fading = self.lod_fade.is_fading(idx);
                let mut any = false;
                for (fi, f) in g.faces.iter_mut().enumerate() {
                    if f.base_slot != slot {
                        continue;
                    }
                    let (pass, pool) = face_mode(f, alpha, channel, neither_rigged_nor_hud);
                    // Aurora Weather's foliage, set or cleared with the slot's
                    // verdict (a reused slot's new texture may not be leaves)
                    let leafy = leafy_slot(foliage, alpha, slot);
                    let foliage_changed = renderer.records.get(f.record).is_some_and(|r| r.foliage() != leafy);
                    if pass == f.pass && pool == f.glow_pool && !foliage_changed {
                        continue;
                    }
                    any |= pass != f.pass || pool != f.glow_pool;
                    let before = f.record_flags();
                    f.pass = pass;
                    f.glow_pool = pool;
                    let mode = f.record_flags();
                    let mode_changed = before != mode;
                    let face = cull_face(f, idx, fi == 0);
                    let (record, face) = (f.record, if fading { lod_fade::routed(face) } else { face });
                    // (a rank follows the pass: a rigged face's, and a
                    // blended face's of an object neither rigged nor a HUD)
                    let rank = face_layer_rank(f, neither_rigged_nor_hud);
                    if (mode_changed || rank.is_some() || foliage_changed)
                        && let Some(mut r) = renderer.records.get(record).copied()
                    {
                        r.flags[0] = (r.flags[0] & !(flags::ALPHA_BLEND | flags::ALPHA_MASK)) | mode;
                        if let Some(rank) = rank {
                            r.set_layer_rank(rank);
                        }
                        r.set_foliage(leafy);
                        renderer.records.set(record, r);
                    }
                    renderer.records.set_face(record, face);
                }
                if any {
                    g.special = is_special(&g.faces);
                    self.list_index.set(idx, g);
                    // (a face that became see-through, or stopped being)
                    self.pick.changed(idx);
                }
            }
        }
    }

    /// Classify freshly built faces of object `idx`: pass, record alpha
    /// mode, GPU face entries, `special`; and note the object as a user of
    /// their texture slots. `neither_rigged_nor_hud` is for the layer ranks
    /// (`face_layer_rank`) and the alpha mask rule (`may_auto_mask`): the
    /// caller knows it before `g.rigged` is set.
    fn finish_faces(&mut self, renderer: &mut Renderer, idx: usize, g: &mut ObjGpu, neither_rigged_nor_hud: bool) {
        // (new faces: what the cursor is over may have changed)
        self.pick.changed(idx);
        self.fresh_usage.insert(idx);
        let alpha = &self.textures.alpha_by_slot;
        let channel = &self.textures.alpha_channel_by_slot;
        let foliage = &self.textures.foliage_by_slot;
        let mut last_slot = None;
        // (an object appearing keeps its rez effect through a rebuild)
        // (and its geometry may have been what it waited for)
        if let Some((v, glow)) = self.rez.value_of(idx) {
            rez::rez_faces(renderer, &mut g.faces, v, glow);
            self.rez.note_ready(idx);
        }
        // a change of its level fading: these faces are the new level, drawn
        // through the masked passes until it is over (lod_fade.rs)
        let fade_in = self.lod_fade.fade_in(idx);
        for (fi, f) in g.faces.iter_mut().enumerate() {
            // (faces of an object mostly share their texture: one entry)
            if last_slot != Some(f.base_slot) {
                last_slot = Some(f.base_slot);
                self.slot_users.insert((f.base_slot, idx as u32));
            }
            let (pass, pool) = face_mode(f, alpha, channel, neither_rigged_nor_hud);
            f.pass = pass;
            f.glow_pool = pool;
            let mode = f.record_flags();
            // (a new record has rank 0: only another one is written)
            let rank = face_layer_rank(f, neither_rigged_nor_hud).filter(|&rank| rank != 0);
            let leafy = leafy_slot(foliage, alpha, f.base_slot);
            if (mode != 0 || rank.is_some() || leafy)
                && let Some(mut r) = renderer.records.get(f.record).copied()
            {
                r.flags[0] = (r.flags[0] & !(flags::ALPHA_BLEND | flags::ALPHA_MASK)) | mode;
                if let Some(rank) = rank {
                    r.set_layer_rank(rank);
                }
                if leafy {
                    r.set_foliage(true);
                }
                renderer.records.set(f.record, r);
            }
            let face = cull_face(f, idx, fi == 0);
            if let Some(value) = fade_in {
                renderer.records.set_lod_fade(f.record, value);
                renderer.records.set_face(f.record, lod_fade::routed(face));
            } else {
                renderer.records.set_face(f.record, face);
            }
        }
        g.special = is_special(&g.faces);
    }

    /// Keep `light_objects` in step with an object's light parameters.
    fn note_light(&mut self, world: &World, idx: usize) {
        let light = world.objects.get(idx).is_some_and(|o| o.extra.light.is_some());
        if let Some(g) = self.gpu.get_mut(idx)
            && g.is_light != light
        {
            g.is_light = light;
            if light {
                self.light_objects.insert(idx);
            } else {
                self.light_objects.remove(&idx);
            }
        }
    }

    /// Transform-only update planned in parallel: bounds and the faces'
    /// model matrix (records uploaded only when it changed).
    fn apply_move(&mut self, renderer: &mut Renderer, world: &mut World, idx: usize, m: MoveSync) {
        self.note_light(world, idx);
        let posed = self.posed_of(renderer, self.gpu.get(idx).and_then(|g| g.geom), m.posed_rest);
        // (as `sync_object`: what moves is out of the rain's shelter map)
        let physical = self.note_shelter_pose(world, idx, m.xf.2);
        let Some(g) = self.gpu.get_mut(idx) else {
            return;
        };
        g.physical = physical;
        g.posed = posed;
        g.wide = g.wide.filter(|_| posed.is_some());
        g.hud = m.xf.2;
        g.owner_avatar = m.owner_avatar;
        if m.mirror != g.mirror {
            g.mirror = m.mirror;
            if m.mirror {
                self.mirror_objects.insert(idx);
            } else {
                self.mirror_objects.remove(&idx);
            }
        }
        g.center = m.center;
        g.radius = m.radius;
        g.bounded = m.bounded;
        g.local_center = m.local_center;
        if m.changed {
            if let Some(still) = &mut self.still
                && !g.hud
                && let Some(old) = g.faces.first().and_then(|f| renderer.records.get(f.record))
                // (same space: not a record passing to or from an anchor)
                && old.anchor() == m.anchor.map(|a| a.matrix)
                && let Some(o) = world.objects.get(idx)
            {
                let moved = Vec3::from_slice(&old.model[3][..3]).distance(Vec3::from_slice(&m.model[3][..3]));
                still.moved(o.full_id, m.owner_avatar.is_some(), moved, || still_check::describe(o, g.lod));
            }
            for f in &g.faces {
                if g.hud {
                    renderer.records.set_hud_model(f.record, m.model, world.hud_scale(idx));
                } else {
                    renderer.records.set_placement(f.record, m.model, m.anchor.map(|a| a.matrix));
                }
            }
            // the old level of a fade moves with it (never a HUD's)
            for f in self.lod_fade.old_faces(idx) {
                renderer.records.set_placement(f.record, m.model, m.anchor.map(|a| a.matrix));
            }
        }
        self.anchors.placed(world, idx, m.anchor);
        if let Some(metrics) = m.lod {
            self.watch_lod(world, idx, m.anchor.is_some(), metrics);
        }
        if m.clear_flags
            && let Some(o) = world.objects.get_mut_untracked(idx)
        {
            o.render.needs_records = false;
        }
    }

    /// The detail level of object `idx` was checked with this size and
    /// distance: when it is looked at again. What follows a moving object
    /// is checked at each frame, what the GPU places from an avatar in
    /// turn (sync_sets.rs); the others when the camera has travelled far
    /// enough to change their level (lod_watch.rs). An object whose turn
    /// came before that keeps the wait it has, unless it came into the second
    /// camera's view or left it: that wait was for another distance.
    fn watch_lod(&mut self, world: &World, idx: usize, anchored: bool, metrics: sync_plan::LodFrame) {
        let (radius, distance) = (metrics.radius, metrics.level_distance);
        // (also for one that keeps its wait: its level was chosen again)
        let crossed = self.sets.lod.note_outside(idx, metrics.outside);
        if anchored || self.sets.follows_motion(idx) {
            self.sets.lod.forget(idx);
        } else if crossed || !(self.sets.only_checked(idx) && self.sets.lod.is_watched(idx)) {
            let plant = world
                .objects
                .get(idx)
                .and_then(|o| plants::plant_slack(o, distance, self.tree_lod_factor, self.lod_factor));
            // (only a mesh has lighter versions of its high level)
            let mesh = world.objects.get(idx).is_some_and(|o| o.visual_volume().is_mesh());
            let mut slack =
                plant.unwrap_or_else(|| lod_watch::lod_slack(radius, distance, self.lod_factor, self.fov_y, self.lod_fade.enabled, mesh));
            if self.geometry_pressure > 0 && mesh {
                slack = slack.min((distance - geometry_budget::far_edge(self.draw_distance, radius)).abs());
            }
            self.sets.lod.watch(idx, slack);
        }
    }

    /// AURORA_SYNC_CHECK: a look at the objects of `range` (the frame's
    /// slice of the check's pass over every object). Those at rest whose
    /// detail level could be judged and those whose wanted geometry is not
    /// what their distance asks for at this moment, then the same for the
    /// objects the GPU places from an avatar. New objects and those whose
    /// full sync waits for its turn are left out.
    fn lod_behind(
        &self,
        world: &World,
        records: &aurora_render::arena::RecordStore,
        eye: Vec3,
        second: Option<SecondView>,
        now: Instant,
        range: std::ops::Range<usize>,
    ) -> [usize; 4] {
        let ctx = self.sync_ctx(world, records, eye, second, now);
        let mut out = [0; 4];
        for (idx, g) in self.gpu.iter().enumerate().take(range.end).skip(range.start) {
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            if g.is_avatar || o.is_avatar() || g.hud || g.wanted_geom.is_none() {
                continue;
            }
            if self.sets.arrivals.contains(idx) || self.sets.backlog.contains(idx) || self.sets.follows_motion(idx) {
                continue;
            }
            let Some(wanted) = ctx.wanted_now(idx, o) else {
                continue;
            };
            let at = if self.anchors.of(idx).is_some() { 2 } else { 0 };
            out[at] += 1;
            if wanted != g.wanted_geom {
                let detail = |key: GeomKey| match key {
                    GeomKey::Mesh { lod, alt, .. } => Some((lod, alt)),
                    _ => key.level().map(|lod| (lod, 0)),
                };
                log::debug!(
                    target: "aurora_viewer::scene::sync_check",
                    "detail change during sweep: frame={} slot={idx} anchor={:?} mesh={} rigged={} requested={:?} previous_request={:?}",
                    self.frame,
                    self.anchors.of(idx).map(|a| (a.wearer, a.slot)),
                    o.visual_volume().is_mesh(),
                    g.rigged,
                    wanted.and_then(detail),
                    g.wanted_geom.and_then(detail),
                );
                out[at + 1] += 1;
            }
        }
        out
    }

    /// HUD attachments of our avatar are not placed again at each frame
    /// with what follows it: note those whose place on the screen changed
    /// without an update of theirs (window resized, local zoom or offset),
    /// for this frame's list.
    fn note_hud_changes(&mut self, world: &mut World) {
        let mut roots = std::mem::take(&mut self.hud_roots_tmp);
        roots.clear();
        if let Some(me) = world.objects.index_of_uuid(&world.agent_id).and_then(|i| world.objects.get(i)) {
            for &idx in world.objects.children_of(&me.key) {
                let Some(o) = world.objects.get(idx).filter(|o| (31..=38).contains(&o.attachment_point())) else {
                    continue;
                };
                let offset = world.hud_scales.offset(o.full_id);
                let placed = [world.hud_aspect, world.hud_scales.scale(o.full_id), offset.x, offset.y, offset.z];
                roots.push((idx, o.full_id, placed));
            }
        }
        if roots.len() != self.hud_roots.len() {
            self.hud_roots.retain(|idx, _| roots.iter().any(|r| r.0 == *idx));
        }
        for &(idx, id, placed) in &roots {
            if self.hud_roots.insert(idx, (id, placed)) == Some((id, placed)) {
                continue;
            }
            // (as an update of the attachment: its prims are placed with it)
            if let Some(o) = world.objects.get_mut_untracked(idx) {
                o.render.needs_records = true;
            }
            self.sets.dirty.insert(idx);
        }
        self.hud_roots_tmp = roots;
    }

    /// First sync of the new objects, in arrival order, while `budget`
    /// allows it beyond `reserve`.
    #[allow(clippy::too_many_arguments)]
    fn sync_arrivals(
        &mut self,
        renderer: &mut Renderer,
        world: &mut World,
        now: Instant,
        view: &CullView,
        mat_gen: u64,
        budget: &mut FullSyncBudget,
        reserve: std::time::Duration,
        synced: &mut Vec<usize>,
    ) {
        while !self.sets.arrivals.is_empty() && budget.allows_beyond(reserve) {
            // (the clock is read once for a few objects: a first sync that
            // only asks for a geometry takes a fraction of a microsecond)
            let started = Instant::now();
            for _ in 0..ARRIVALS_PER_CLOCK {
                let Some(idx) = self.sets.arrivals.pop() else {
                    break;
                };
                self.sync_object(renderer, world, idx, now, view, None);
                self.after_full_sync(world, idx, mat_gen);
                synced.push(idx);
            }
            budget.spend(started.elapsed());
        }
    }

    /// The materials changed since the last frame (arrived, given up, local):
    /// a new generation for the legacy ones (the glTF store counts its own),
    /// and each noted at the generation that counts it, so that only their
    /// users are rebuilt (mat_changes.rs).
    pub(crate) fn note_material_changes(&mut self) {
        let mut changed = std::mem::take(&mut self.mat_changed_tmp);
        self.materials.take_changed(&mut changed);
        let gltf = changed.len();
        self.legacy_mats.take_changed(&mut changed);
        if changed.len() > gltf {
            self.materials.generation += 1;
        }
        let generation = self.materials.generation;
        for id in changed.drain(..) {
            self.mat_changes.note(id, generation);
        }
        self.mat_changed_tmp = changed;
    }

    /// Bookkeeping after a full sync: what could not finish is retried next
    /// frame, geometry still pending is watched, material users noted, and
    /// a mesh found rigged starts moving. A new object is no longer one.
    fn after_full_sync(&mut self, world: &mut World, idx: usize, mat_gen: u64) {
        // (whichever path synced a new object first: the arrivals, the
        // objects listed, the backlog)
        if world.objects.is_arrival(idx) {
            self.rez.arrived(idx);
            if self.edge_fade.on {
                self.arrivals.arrived(idx, Instant::now());
            }
        }
        world.objects.settle(idx);
        let Some(g) = self.gpu.get(idx) else {
            return;
        };
        let mats_changed = self.mat_changes.stale(&g.material_ids, g.mat_generation, mat_gen);
        if world
            .objects
            .get(idx)
            .is_some_and(|o| o.render.needs_records || o.shape_dirty || o.material_dirty || mats_changed)
        {
            self.sets.dirty.insert(idx);
        }
        self.sets.geometry_wanted(idx, g.wanted_geom.is_some() && g.wanted_geom != g.geom);
        if g.material_ids.is_empty() {
            self.sets.material_users.remove(idx);
        } else {
            self.sets.material_users.insert(idx);
            self.mat_changes.watch(idx, &g.material_ids, mats_changed);
        }
        let rigged = g.moves_with_skeleton(self.anchors.of(idx));
        self.sets.synced(&world.objects, world.agent_id, idx, rigged);
    }

    /// Where a full sync places the object (`xf` when it was planned), its
    /// light listed with it. None while its parent is not known: its light
    /// is not listed yet, or it would be at the zero of a centre never
    /// written, the corner of the region.
    fn sync_transform(&mut self, world: &World, idx: usize, now: Instant, xf: Option<Xf>) -> Option<Xf> {
        let xf = xf.or_else(|| Self::object_transform_in(world, idx, now, 0, Some(&self.xf_cache)))?;
        self.note_light(world, idx);
        Some(xf)
    }

    fn sync_object(&mut self, renderer: &mut Renderer, world: &mut World, idx: usize, now: Instant, view: &CullView, xf: Option<Xf>) {
        let parcel_visibility = world.parcel_object_visibility(idx);
        if parcel_visibility != Some(true) {
            if let Some(mut g) = self.gpu.get_mut(idx).map(std::mem::take) {
                self.release_obj(renderer, idx, &mut g);
            }
            if let Some(g) = self.gpu.get_mut(idx) {
                g.parcel_hidden = true;
            }
            self.anchors.forget(idx);
            self.pick.remove(idx);
            self.list_index.remove(idx);
            self.sets.lod.forget(idx);
            if let Some(object) = world.objects.get_mut_untracked(idx) {
                object.render.needs_records = parcel_visibility.is_none();
                object.shape_dirty = false;
                object.material_dirty = false;
            }
            return;
        }
        if let Some(g) = self.gpu.get_mut(idx) {
            g.parcel_hidden = false;
        }
        let Some((pos, rot, hud)) = self.sync_transform(world, idx, now, xf) else {
            return;
        };
        let Some(o) = world.objects.get(idx) else {
            return;
        };
        let is_avatar = o.is_avatar();
        let scale = o.visual_scale_at(now).max(Vec3::splat(0.001));
        let radius = (scale * 0.5).length().max(0.05);

        // ---- avatar
        if is_avatar {
            self.sync_avatar(renderer, world, idx, pos, rot);
            if let Some(o) = world.objects.get_mut_untracked(idx) {
                o.render.needs_records = false;
                o.shape_dirty = false;
                o.material_dirty = false;
            }
            return;
        }

        // objects not loaded (Advanced › Rendering types): nothing drawn
        // and nothing asked for, as for a stopped plant, synced again when
        // the switch changes
        if !hud && self.hidden_types.unloads_object(world, idx) {
            self.stop_drawing(renderer, world, idx);
            self.sets.lod.forget(idx);
            return;
        }

        // ---- geometry / LOD
        let metrics = if hud {
            sync_plan::LodFrame::default()
        } else {
            self.sync_ctx(world, &renderer.records, view.eye, view.second, now)
                .lod_frame(idx, o, pos)
        };
        let (lod_radius, lod_dist) = (metrics.radius, metrics.level_distance);
        let lod = mesh_inspection::display_lod(
            &self.mesh_lod_overrides,
            o,
            hud,
            self.sync_ctx(world, &renderer.records, view.eye, view.second, now)
                .level_for(idx, o, lod_radius, lod_dist),
        );
        // (whatever comes of this sync; what the GPU places leaves below)
        self.watch_lod(world, idx, false, metrics);
        let Some(o) = world.objects.get(idx) else {
            return;
        };
        let lightened = mesh_inspection::high_lightened(
            &self.mesh_lod_overrides,
            o,
            self.lod_lighten,
            lod,
            self.sync_ctx(world, &renderer.records, view.eye, view.second, now)
                .band_for(idx, metrics),
        );
        let key = Self::object_geom_key(o, lod);
        if metrics.worn_at.is_some()
            && let Some(GeomKey::Mesh { id, .. }) = key
        {
            // (before its levels are built: their error is the avatar's)
            self.meshes.mark_worn(&id);
        }
        let wanted = Self::mesh_variant(&self.meshes, self.lod_repair, lightened, key);
        // a plant the trees' detail stops (tree_detail.rs), or a large
        // surface the protection hides (surface_area.rs): its drawing goes,
        // as for a parcel that hides it, but it stays watched and synced so
        // that it comes back when that changes
        if lod == plants::NOT_DRAWN || self.count_surface(idx, wanted) {
            self.stop_drawing(renderer, world, idx);
            return;
        }
        let wearer = Self::wearer_avatar(world, idx);
        let owner_avatar = wearer.map(|(_, i)| i);
        // Before the skin arrives the mesh might be either rigid or
        // worn. Never select a worn cache entry with its object's size.
        let high = if !hud
            && self.lod_lighten
            && self.meshes.after_load
            && let Some(k @ GeomKey::Mesh { lod: 3, alt: 0, .. }) = wanted
            && self.geoms.get(&k).is_none_or(|e| matches!(e.state, GeomState::Pending))
        {
            let probe = |frame| mesh_inspection::high_lightened(&self.mesh_lod_overrides, o, true, lod, self.first_high_band(frame));
            let object = probe(metrics);
            let worn = if metrics.worn_at.is_some() {
                object
            } else if let Some(owner) = owner_avatar
                && Self::skeleton_owner(world, idx).is_some_and(|(_, i)| i == owner)
                && let Some((at, _, _)) = Self::object_transform(world, owner, now, 0)
            {
                let posed = self.gpu.get(owner).and_then(|g| g.posed_sphere);
                let d = worn_distance(view.eye, view.second.as_ref(), at, posed);
                probe(sync_plan::LodFrame::worn(d, false))
            } else {
                0
            };
            meshes::HighView { object, worn }
        } else {
            meshes::HighView::default()
        };
        let first_person_hidden = Self::attachment_first_person_hidden(world, idx);
        // Only a new or pending mesh needs a frustum test for its queue
        // position. Keep the much more frequent resident path free of it.
        let own = hud || wearer.is_some_and(|(id, _)| id == world.agent_id);
        let need = || MeshNeed {
            high,
            px: if hud {
                f32::MAX
            } else {
                sync_plan::mesh_rank_pixels(view, pos, radius, lod_radius, lod_dist, wearer.is_some())
            },
            own,
        };
        // FLAGS_USE_PHYSICS, moving now or a while ago (`moves_for_shelter`):
        // the snow is laid where it stands from the ground's memory, so on
        // what moves it slid over it
        let moving = self.note_shelter_pose(world, idx, hud);
        let g = &mut self.gpu[idx];
        g.hud = hud;
        g.owner_avatar = owner_avatar;
        g.first_person_hidden = first_person_hidden;
        g.physical = moving;
        // reflection probe with the box and mirror flags (LLReflectionProbeParams)
        let mirror = o.extra.reflection_probe.is_some_and(|p| p.flags & 0x4 != 0 && p.flags & 0x1 != 0);
        if mirror != g.mirror {
            g.mirror = mirror;
            if mirror {
                self.mirror_objects.insert(idx);
            } else {
                self.mirror_objects.remove(&idx);
            }
        }
        let mut sculpt_wait = None;
        if let Some(GeomKey::Sculpt { .. }) = wanted
            && let Some(s) = o.visual_volume().sculpt
        {
            sculpt_wait = Some(s.texture);
        }
        let previous_geom = self.gpu[idx].geom;
        let mut bind_new = None;
        let mut stand_in = None;
        if let Some(k @ GeomKey::Grass { .. }) = wanted {
            self.request_grass(renderer, world, idx, k, pos);
        }
        if let Some(k) = wanted {
            // need an Object reference for building: re-borrow
            let obj = world.objects.get(idx);
            let ready = match obj {
                Some(obj) => self.request_geom(k, obj, need),
                None => false,
            };
            if ready {
                if self.gpu[idx].geom != Some(k) {
                    bind_new = Some(k);
                }
            } else if let Some(shown) = self.stand_in(k, self.gpu[idx].geom) {
                // a generated level not made yet: the level as uploaded
                // meanwhile (lod_hold.rs)
                stand_in = Some(shown);
                if self.gpu[idx].geom != Some(shown) && world.objects.get(idx).is_some_and(|obj| self.request_geom(shown, obj, need)) {
                    bind_new = Some(shown);
                }
            } else if self.geom_failed(&k) {
                // fall back to any other LOD already loaded
            }
        }
        self.update_mesh_demand(idx, wanted, stand_in);
        if let Some(st) = sculpt_wait {
            // sculpt textures are fetched at full resolution and kept on the CPU
            if !self.gpu[idx].tex_ids.contains(&st) {
                let _ = self.textures.acquire(renderer, st, TexSource::Asset);
                self.gpu[idx].tex_ids.push(st);
            }
            // A face can already hold this UUID as an ordinary colour map.
            self.textures.want_sculpt(&st);
            // a map missing or failed shows the sphere placeholder, or the
            // shape of what came of it, until it decodes (LLVOVolume::sculpt
            // passes isMissingAsset as LLVolume::sculpt's
            // visible_placeholder); one still loading draws nothing, as there
            if let Some(GeomKey::Sculpt { hash, lod }) = wanted
                && bind_new.is_none()
                && self.gpu[idx].geom != wanted
                && self.textures.sculpt_unavailable(&st)
                && let Some(k) = sync_plan::sculpt_stand_in(&self.textures, &st, (hash, lod), self.gpu[idx].geom)
                && world.objects.get(idx).is_some_and(|obj| self.request_geom(k, obj, need))
            {
                bind_new = Some(k);
            }
        }
        // waits for its sculpt texture only until this sculpt is bound (a
        // wait left set kept the object synced every frame)
        self.gpu[idx].sculpt_wait = sculpt_wait.filter(|_| self.gpu[idx].geom != wanted);
        if let Some(k) = bind_new {
            // (another level of the same shape may fade: lod_fade.rs keeps
            // the old geometry referenced until the fade is over)
            if let Some(old) = self.gpu[idx].geom
                && !self.start_lod_fade(renderer, idx, (old, k), hud, now)
            {
                self.geom_unref(old);
            }
            self.gpu[idx].geom = Some(k);
            self.geom_ref(k);
            self.gpu[idx].lod = lod;
            if self.gpu[idx].sculpt_wait.is_some() && matches!(k, GeomKey::Sculpt { .. }) {
                self.gpu[idx].sculpt_wait = None;
            }
        }

        // ---- records
        let Some(geom_key) = self.gpu[idx].geom else {
            // Not ready: keep bounds for culling anyway. The pending set
            // brings it back when its geometry can progress.
            let g = &mut self.gpu[idx];
            g.center = pos;
            g.radius = radius;
            g.bounded = false;
            self.anchors.unbound(idx);
            g.posed = None;
            g.wide = None;
            if let Some(o) = world.objects.get_mut_untracked(idx) {
                o.render.needs_records = false;
                o.shape_dirty = false;
                o.material_dirty = false;
            }
            return;
        };
        let Some(geom) = self.geom_ready(&geom_key) else {
            return;
        };
        let Some(o) = world.objects.get(idx) else {
            return;
        };
        let Placement {
            model,
            center,
            radius,
            bounded,
            rigged,
            skeleton_owner,
            anchor,
            local_center,
            posed_rest,
        } = self
            .sync_ctx(world, &renderer.records, view.eye, view.second, now)
            .placement(idx, o, (pos, rot, hud), geom_key, &geom);

        let why = still_check::RebuildWhy {
            material: o.material_dirty,
            skeleton: self.gpu[idx].skeleton_owner != skeleton_owner.map(|p| p.0),
            rigged: self.gpu[idx].rigged != rigged,
            shape: o.shape_dirty,
            // compared with the faces built, not drawn: fully transparent
            // faces get no record and made this rebuild every frame
            faces: self.gpu[idx].built_faces != geom.faces.iter().filter(|f| f.is_some()).count(),
            geometry: bind_new.is_some(),
            material_generation: self.mat_changes.stale(
                &self.gpu[idx].material_ids,
                self.gpu[idx].mat_generation,
                self.materials.generation,
            ),
        };
        let full_rebuild = why.any();

        if full_rebuild {
            self.stats.rebuilt += 1;
            if let Some(still) = &mut self.still {
                still.rebuilt(o.full_id, why, || {
                    format!(
                        "{}, was {:?}, {:.2} m away",
                        still_check::describe(o, lod),
                        previous_geom,
                        pos.distance(view.eye)
                    )
                });
            }
            self.rebuild_faces(renderer, world, idx, &geom, model, anchor);
            if !hud {
                let model = model.to_cols_array_2d();
                for f in self.lod_fade.old_faces(idx) {
                    renderer.records.set_placement(f.record, model, anchor.map(|a| a.matrix));
                }
            }
        } else {
            // transform-only update; an unchanged record is not uploaded again
            let model = model.to_cols_array_2d();
            for f in &self.gpu[idx].faces {
                if hud {
                    renderer.records.set_hud_model(f.record, model, world.hud_scale(idx));
                } else {
                    renderer.records.set_placement(f.record, model, anchor.map(|a| a.matrix));
                }
            }
            // the old level of a fade moves with it (never a HUD's)
            for f in self.lod_fade.old_faces(idx) {
                renderer.records.set_placement(f.record, model, anchor.map(|a| a.matrix));
            }
        }
        self.anchors.placed(world, idx, anchor);
        if anchor.is_some() {
            self.sets.lod.forget(idx);
        }
        // (after the faces: a rigged mesh gets its skin bindings with them)
        let posed = self.posed_of(renderer, Some(geom_key), posed_rest);
        let rig_order = skeleton_owner.filter(|_| rigged).map(|(_, skeleton)| {
            // eyelashes, brows: the joints of a nonzero weight all of the face
            let skin = match geom_key {
                GeomKey::Mesh { id, .. } => self.meshes.skin(&id),
                _ => None,
            };
            let face_detail = skin.is_some_and(|skin| {
                blend_order::face_detail(
                    geom.joint_bounds
                        .iter()
                        .filter_map(|b| skin.joint_names.get(b.joint as usize).map(String::as_str)),
                )
            });
            blend_order::RigOrder::of(world, idx, skeleton, face_detail)
        });
        let g = &mut self.gpu[idx];
        g.center = center;
        g.radius = radius;
        g.bounded = bounded;
        g.local_center = local_center;
        g.posed = posed;
        g.wide = g.wide.filter(|_| posed.is_some());
        g.rigged = rigged;
        g.skeleton_owner = skeleton_owner.map(|p| p.0);
        g.rig_order = rig_order;
        g.is_avatar = false;
        g.hud = hud;
        if let Some(o) = world.objects.get_mut_untracked(idx) {
            o.render.needs_records = false;
            o.shape_dirty = false;
            o.material_dirty = false;
        }
    }

    /// What the GPU poses the bounds of a rigged mesh from, when it places
    /// it (`rest`: the sphere of its skeleton, `Placement::posed_rest`):
    /// the joint boxes of its geometry, given their place in the GPU table
    /// here, and the skin bindings of its mesh. Without them the skeleton's
    /// sphere stands for its bounds until its next visit.
    fn posed_of(&mut self, renderer: &mut Renderer, key: Option<GeomKey>, rest: Option<[f32; 4]>) -> Option<anchors::Posed> {
        let mut posed = anchors::Posed {
            boxes: 0,
            count: 0,
            binds: 0,
            rest: rest?,
        };
        if let Some(key @ GeomKey::Mesh { id, .. }) = key
            && let Some(binds) = self.skin_binds.base_of(&id)
            && let Some(GeomState::Ready(geom)) = self.geoms.get(&key).map(|e| &e.state)
            && let Some((boxes, count)) = self
                .joint_boxes
                .range(key, &geom.joint_bounds, |i, b| renderer.cull.boxes.set(i, b))
        {
            posed.boxes = boxes;
            posed.count = count;
            posed.binds = binds;
        }
        Some(posed)
    }

    /// The object owning the skeleton that drives a rigged mesh: the wearing
    /// avatar, or the root of an animated-mesh (animesh) linkset.
    pub fn skeleton_owner(world: &World, idx: usize) -> Option<(Uuid, usize)> {
        animesh::owner(&world.objects, idx)
    }

    /// The palette base of a skeleton owner that has one.
    pub fn palette_of(&self, owner: &Uuid) -> Option<u32> {
        self.palette_slots.get(owner).map(|s| *s * anim::PALETTE_JOINTS as u32)
    }

    /// Palette base (first matrix index) for a skeleton owner.
    fn palette_base(&mut self, owner: Uuid) -> u32 {
        if let Some(s) = self.palette_slots.get(&owner) {
            return *s * anim::PALETTE_JOINTS as u32;
        }
        let slot = self.palette_free.pop().unwrap_or_else(|| {
            self.palette_count += 1;
            self.palette_count - 1
        });
        self.palette_slots.insert(owner, slot);
        self.palette_fresh.push(slot as usize);
        // Sync can draw this owner immediately, before update_poses runs
        // again. Never deform a new resident with a departed one's pose.
        let base = slot as usize * anim::PALETTE_JOINTS;
        let end = base + anim::PALETTE_JOINTS;
        if self.palettes.len() < end {
            self.palettes.resize(end, [[0.0; 4]; 4]);
        }
        let block = &mut self.palettes[base..end];
        block[self.avatar_lib.rig.len()..live_morphs::WEIGHTS].fill(Mat4::IDENTITY.to_cols_array_2d());
        block[live_morphs::WEIGHTS..].fill([[0.0; 4]; 4]);
        self.avatar_lib.rig.write_rest(block);
        base as u32
    }

    fn set_hair_records(
        binds: &mut skin_binds::SkinBinds,
        rig: &anim::Rig,
        renderer: &mut Renderer,
        object: &ObjGpu,
        geom: Option<&GpuGeom>,
    ) {
        let cards = match (object.hair_kind, object.geom, geom) {
            (hair_physics::HairKind::None, _, _) => &[][..],
            (_, Some(key @ GeomKey::Mesh { .. }), Some(geom)) => binds.hair_cards(key, geom, rig),
            _ => &[],
        };
        for face in &object.faces {
            if let Some(mut record) = renderer.records.get(face.record).copied() {
                let block = cards.get(face.te_index as usize).copied().unwrap_or(0);
                let offset = if block == 0 { 0 } else { face.cmd.base_vertex as u32 };
                let hair = [object.hair_kind.as_u32(), block, offset, record.hair[3]];
                let mesh = geom
                    .and_then(|g| *g.faces.get(face.te_index as usize)?)
                    .filter(|m| hair[0] != 0 && m.vertex_offset as i32 == face.cmd.base_vertex);
                renderer.records.set_hair_mesh(face.record, mesh);
                if record.hair != hair {
                    record.hair = hair;
                    renderer.records.set(face.record, record);
                }
            }
        }
    }

    /// `model`: the object's placement, relative to `anchor` when the GPU
    /// places it (a worn object, anchors.rs).
    fn rebuild_faces(
        &mut self,
        renderer: &mut Renderer,
        world: &World,
        idx: usize,
        geom: &GpuGeom,
        model: Mat4,
        anchor: Option<anchors::AnchorRef>,
    ) {
        let Some(o) = world.objects.get(idx) else {
            return;
        };
        // release previous textures; a face built again keeps the record it
        // had (`kept_record`), those no longer drawn free theirs below
        let mut g = std::mem::take(&mut self.gpu[idx]);
        self.ignored_draws.remove(&idx);
        let mut had: Vec<(u8, u32)> = Vec::with_capacity(g.faces.len());
        for f in g.faces.drain(..) {
            self.slot_users.remove(&(f.base_slot, idx as u32));
            had.push((f.te_index, f.record));
        }
        if aurora_render::ab_records_off() {
            // (`AURORA_RT_AB=records`: freed first, as they were)
            for (_, record) in had.drain(..) {
                renderer.records.free(record);
            }
        }
        let old_tex: Vec<Uuid> = std::mem::take(&mut g.tex_ids);
        g.material_ids.clear();
        let wearer = Self::wearer_avatar(world, idx);
        let ignored = !g.hud && o.click_action == crate::interaction::code::IGNORE;
        let bake_wearer = Self::bake_wearer(world, idx, g.hud);
        g.named_pelvic = false;
        let rigged_owner = match g.geom {
            Some(GeomKey::Mesh { id, .. }) => match self.meshes.skin(&id) {
                Some(skin) if !skin.joint_names.is_empty() && skin.joint_names.len() == skin.inverse_bind.len() => {
                    Self::skeleton_owner(world, idx).map(|(owner, _)| {
                        let worn = !g.hud && wearer.is_some_and(|(id, _)| id == owner);
                        g.named_pelvic = worn && Self::named_pelvic(world, idx);
                        let binds = self.skin_binds.draw_mesh(id, skin, &self.avatar_lib.rig, g.named_pelvic);
                        (owner, skin.joint_names.len() as u32, binds)
                    })
                }
                _ => None,
            },
            _ => None,
        };
        let prepared_joints = rigged_owner.and_then(|(_, count, _)| geom.prepared_joints(count));
        let hud_zoom = if g.hud { world.hud_scale(idx) } else { 1.0 };
        let selected_faces = self.picked_faces(idx);
        let selected_object = self.selection_wire.contains_key(&idx) || self.selection_contours.contains_key(&idx);
        // a Linden plant: its species texture, alpha-tested at 0.5, whatever
        // its texture entry says
        let plant = plants::plant_face(o);
        let visible = world.rlva_object_visible(idx);
        g.rlva_hidden = !visible;
        let shows_invisible = self.debug_alpha.is_some() || self.pass_view || self.beacon_highlights.contains(&idx) || selected_object;
        // What face `fi` is drawn with: its texture face, its material and
        // whether it is fully transparent (then drawn for a tool only).
        // None for a face not drawn: an object RLVa hides, or a fully
        // transparent face (LL registers it as PASS_ALPHA_INVISIBLE, never
        // drawn, and its glow is not drawn either).
        let look = |fi: usize| {
            if !visible {
                return None;
            }
            let tf = plant.unwrap_or_else(|| o.visual_texture_face(fi));
            let mat_id = o.visual_material(fi).filter(|_| plant.is_none());
            // a glTF material ignores the texture entry's color: its own base
            // color alpha decides, in `classify`
            let invisible = tf.color[3] < 0.004 && mat_id.is_none();
            let shown = !invisible || shows_invisible || selected_faces & 1u64.checked_shl(fi as u32).unwrap_or(0) != 0;
            shown.then_some((tf, mat_id, invisible))
        };
        // the faces no longer drawn free their records before any is handed
        // out: a face drawn for the first time in the same change takes one
        // of those slots (a new slot is not drawable while the records'
        // buffer cannot grow)
        had.retain(|&(te, record)| {
            let drawn = geom.faces.get(te as usize).is_some_and(Option::is_some) && look(te as usize).is_some();
            if !drawn {
                renderer.records.free(record);
            }
            drawn
        });
        for (fi, face) in geom.faces.iter().enumerate() {
            let Some(alloc) = face else {
                continue;
            };
            let Some((tf, mat_id, invisible)) = look(fi) else {
                continue;
            };
            let mut rec = te_record_base(model, &tf);
            if plant.is_some() {
                rec.params[3] = PLANT_MASK_CUTOFF;
            }
            // the OIT tie-break: the object's id and this face
            rec.identity[0] = aurora_render::oit_tie(*o.full_id.as_bytes(), fi as u32);
            rec.identity[1] = idx as u32 + 1;
            // a Linden tree is always foliage (Aurora Weather's leaves)
            if o.is_tree() {
                rec.set_foliage(true);
            }
            // LLVOVolume: prims of the "light" material are fullbright
            if o.prim_material == LL_MCODE_LIGHT {
                rec.flags[0] |= flags::FULLBRIGHT;
            }
            let mut pbr_alpha = None;
            let mut waiting_pbr = false;
            let mut aux_tex = [Uuid::nil(); 3];
            // texture streaming: the face's repeats, the texture entry's
            // smaller scale for every map (LLViewerTextureList::
            // updateImageDecodePriority: glTF transforms not counted), or
            // the frame grid of a texture animation (below)
            let mut repeats = tf.scale_s.abs().min(tf.scale_t.abs());
            let mut two_sided = false;
            // GLTF material?
            let mut base_tex = tf.texture;
            // a face without a glTF material takes `@setcam_textures` while
            // it is held (LLFace::getTexture)
            let mut rlva_pbr_covered = true;
            if let Some(mid) = mat_id {
                g.material_ids.push(mid);
                // render material: the asset with the face's override on
                // top, or the default material while the asset loads or
                // when it cannot be loaded; never the texture entry's
                // diffuse texture (see meshes::render_material)
                let ov = world
                    .gltf_overrides
                    .get(&o.key)
                    .and_then(|s| s.iter().rev().find(|(f, _)| *f as usize == fi))
                    .map(|(_, ov)| ov)
                    .filter(|_| o.takes_simulator_override(fi));
                // (`rlva_pbr_snapshot`: the shared material, no override)
                rlva_pbr_covered = ov.is_none() && self.rlva_pbr_covered.contains(&mid);
                let material = self.materials.resolve(&mid);
                waiting_pbr = matches!(material, meshes::MaterialStatus::Pending);
                let mut m = meshes::render_material(&material, ov);
                if let Some(appearance) = o.local_appearance(fi) {
                    appearance.apply_pbr(&mut m);
                }
                self.display_material(&mut m);
                // glTF materials replace the legacy shininess
                rec.flags[0] &= !flags::LEGACY_MAT;
                rec.flags[0] |= flags::PBR;
                rec.flags[0] &= !flags::FULLBRIGHT;
                // the material's base color replaces the face color (LLFace::getGeometryVolume)
                rec.base_color = m.base_color_factor;
                rec.params[1] = m.metallic_factor;
                rec.params[2] = m.roughness_factor;
                rec.params[3] = m.alpha_cutoff;
                rec.emissive = [m.emissive_factor[0], m.emissive_factor[1], m.emissive_factor[2], tf.glow];
                // one transform per map; the texture entry's repeats do not
                // apply to glTF faces (LLFace::getGeometryVolume)
                let so = |t: &aurora_assets::material::TextureTransform| [t.scale[0], t.scale[1], t.offset[0], t.offset[1]];
                let [tb, tn, tmr, te_] = &m.transforms;
                rec.uv_st = so(tb);
                rec.params[0] = tb.rotation;
                rec.mat_uv = so(tn);
                rec.spec_uv = so(tmr);
                rec.spec_color = so(te_);
                // FLAG_PBR still identifies glTF UVs, linear tint, alpha
                // and picking. The unused fourth component selects lighting.
                rec.legacy = [tn.rotation, tmr.rotation, te_.rotation, if self.pbr_enabled { 0.0 } else { -1.0 }];
                base_tex = m.base_color_texture.unwrap_or(Uuid::nil());
                let mut slot_of = |id: Option<Uuid>, read_as: ReadAs, default: u32, g: &mut ObjGpu, s: &mut Self| -> (Uuid, u32) {
                    match id {
                        Some(id) if !id.is_nil() => {
                            let (id, source) = s.face_texture(renderer, world, id, bake_wearer);
                            if id.is_nil() {
                                return (id, default);
                            }
                            g.tex_ids.push(id);
                            (id, s.textures.acquire_map(renderer, id, source, read_as))
                        }
                        _ => (Uuid::nil(), default),
                    }
                };
                let (flat, white) = (aurora_render::textures::FLAT_NORMAL, aurora_render::textures::WHITE);
                (aux_tex[0], rec.tex[1]) = slot_of(m.normal_texture, ReadAs::Relief, flat, &mut g, self);
                (aux_tex[1], rec.tex[2]) = slot_of(m.metallic_roughness_texture, ReadAs::Surface, white, &mut g, self);
                (aux_tex[2], rec.tex[3]) = slot_of(m.emissive_texture, ReadAs::Glow, white, &mut g, self);
                pbr_alpha = Some(match m.alpha_mode {
                    aurora_assets::AlphaMode::Opaque => 0,
                    aurora_assets::AlphaMode::Blend => 1,
                    aurora_assets::AlphaMode::Mask => 2,
                });
                two_sided = m.double_sided;
                if two_sided {
                    rec.flags[0] |= flags::DOUBLE_SIDED;
                }
            }
            // legacy material (LLMaterial) of the texture entry
            let mut legacy_alpha = plant.map(|_| legacy_mat::alpha_mode::MASK);
            let mut legacy_glare = false;
            let local_normal = o.local_texture(fi, crate::world::objects::LocalTextureSlot::Normal);
            let local_specular = o.local_texture(fi, crate::world::objects::LocalTextureSlot::Specular);
            if mat_id.is_none() && (!tf.material_id.is_nil() || local_normal.is_some() || local_specular.is_some()) {
                g.material_ids.push(tf.material_id);
                let cap = materials_cap(world, &o.key.region);
                let loaded = (!tf.material_id.is_nil())
                    .then(|| self.legacy_mats.get(&tf.material_id, cap))
                    .flatten();
                let material = loaded.map(|m| (*m).clone()).or_else(|| {
                    (local_normal.is_some() || local_specular.is_some()).then(|| legacy_mat::LegacyMaterial {
                        diffuse_alpha_mode: self.textures.default_alpha_mode(&tf.texture),
                        ..Default::default()
                    })
                });
                if let Some(mut lm) = material {
                    if let Some(appearance) = o.local_appearance(fi) {
                        appearance.apply_legacy(&mut lm);
                    }
                    rec.flags[0] |= flags::LEGACY_MAT;
                    aux_tex[0] = lm.normal_map;
                    aux_tex[1] = lm.specular_map;
                    if !lm.normal_map.is_nil() {
                        g.tex_ids.push(lm.normal_map);
                        rec.tex[1] = self.textures.acquire_map(renderer, lm.normal_map, TexSource::Asset, ReadAs::Relief);
                    }
                    if !lm.specular_map.is_nil() {
                        g.tex_ids.push(lm.specular_map);
                        rec.tex[2] = self
                            .textures
                            .acquire_map(renderer, lm.specular_map, TexSource::Asset, ReadAs::Shine);
                    }
                    let (mut normal, mut specular) = ((lm.normal_st, lm.normal_rot), (lm.specular_st, lm.specular_rot));
                    if o.tex_anim
                        .is_some_and(|a| tex_anim_targets(a.face, fi) && crate::world::objects::is_still_frame(&a))
                    {
                        let diffuse = (rec.uv_st, rec.params[0]);
                        normal = still_frame_map(normal, diffuse);
                        specular = still_frame_map(specular, diffuse);
                    }
                    rec.mat_uv = normal.0;
                    rec.spec_uv = specular.0;
                    // without a specular map the material's specular color, exponent
                    // and environment are ignored: the face's shininess (none / low /
                    // medium / high) stands for all three (LLVolumeGeometryManager)
                    let lin = |c: f32| c.clamp(0.0, 1.0).powf(2.2);
                    let (spec_rgb, gloss, env) = if lm.specular_map.is_nil() {
                        let s = [0.0, 0.25, 0.5, 0.75][tf.shiny() as usize & 3];
                        ([s; 3], s, s)
                    } else {
                        let c = lm.specular_color;
                        (
                            [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0],
                            lm.specular_exp as f32 / 255.0,
                            lm.env_intensity as f32 / 255.0,
                        )
                    };
                    rec.legacy = [normal.1, specular.1, gloss, env];
                    legacy_glare = gloss > 0.0 || env > 0.0;
                    rec.spec_color = [lin(spec_rgb[0]), lin(spec_rgb[1]), lin(spec_rgb[2]), 1.0];
                    rec.params[3] = lm.alpha_cutoff as f32 / 255.0;
                    // (the alpha `classify` reads too, so flag and pass agree)
                    if emissive_mask_applies(lm.diffuse_alpha_mode, rec.base_color[3]) {
                        rec.flags[0] |= flags::EMISSIVE_MASK;
                    }
                    legacy_alpha = Some(lm.diffuse_alpha_mode);
                }
            }
            // texture (with bake-on-mesh redirection); without a bake wearer
            // the placeholder stays, an ordinary texture asset
            let face_layer = RiggedLayer::for_texture(&base_tex, &o.full_id);
            let (texture, mut source) = self.face_texture(renderer, world, base_tex, bake_wearer);
            base_tex = texture;
            // media replaces the diffuse texture (LLViewerMediaTexture::switchTexture)
            if let Some(media_tex) = world.media.face_texture(&o.full_id, fi as u8, &base_tex) {
                base_tex = media_tex;
                source = TexSource::Asset;
            }
            if wearer.is_none()
                && plants::takes_camera_texture(o)
                && rlva_pbr_covered
                && let Some(texture) = world.rlva.camera_texture()
            {
                base_tex = texture;
                source = TexSource::Asset;
            }
            // Texture-entry bump presets fill the normal slot only when no
            // explicit normal map is present. PBR faces take the earlier
            // material branch and never reach this Legacy Viewer path.
            let bump_mode = tf.bump();
            let mut bump_height_source = Uuid::nil();
            if legacy_bump::should_apply(
                bump_mode,
                mat_id.is_some(),
                local_normal.is_some_and(|id| !id.is_nil()) || !aux_tex[0].is_nil(),
            ) {
                let bump_source = match legacy_bump::bump_source(bump_mode) {
                    legacy_bump::BumpSource::Brightness | legacy_bump::BumpSource::Darkness => Some(base_tex),
                    legacy_bump::BumpSource::Standard(id) => Some(id),
                    legacy_bump::BumpSource::None => None,
                };
                if let Some(source_id) = bump_source
                    && !source_id.is_nil()
                {
                    bump_height_source = source_id;
                    let generated = self.textures.request_legacy_bump(renderer, source_id, bump_mode);
                    // Hold the height source while its image is decoded and
                    // while finer resident levels improve its cached normal.
                    let height_kind = if source_id == base_tex { source.clone() } else { TexSource::Asset };
                    let _ = self.textures.acquire(renderer, source_id, height_kind);
                    g.tex_ids.push(source_id);
                    if let Some(generated) = generated {
                        g.tex_ids.push(generated);
                        aux_tex[0] = generated;
                        rec.tex[1] = self.textures.acquire_map(renderer, generated, TexSource::Asset, ReadAs::Relief);
                        // A texture-entry bump follows the diffuse mapping,
                        // even when a material with no normal map supplies a
                        // separate normal transform.
                        rec.mat_uv = rec.uv_st;
                        rec.legacy[0] = rec.params[0];
                    }
                }
            }
            if !base_tex.is_nil() {
                g.tex_ids.push(base_tex);
            }
            rec.tex[0] = self.textures.acquire(renderer, base_tex, source);
            // a Linden tree's or grass's texture is foliage, whatever the
            // classifier says (what blows about falls through grass to the
            // ground, as through a crown)
            if (o.is_tree() || o.pcode == aurora_prim::params::LL_PCODE_LEGACY_GRASS) && !base_tex.is_nil() {
                self.textures.force_foliage(base_tex, rec.tex[0]);
            }
            let rigged = rigged_owner.is_some();
            if let Some((owner, _, binds)) = rigged_owner {
                rec.flags[0] |= flags::SKINNED;
                rec.flags[1] = self.palette_base(owner);
                rec.flags[2] = binds;
            }
            // The tag belongs to the worn instance. Fitted seams keep
            // their normal body response, including on shared meshes.
            rec.hair[3] = u32::from(g.named_pelvic);
            // texture animation: written once, evaluated by the vertex shaders
            if plant.is_none()
                && let Some(a) = tex_anim_record(o, fi, &tf, renderer.anim_clock())
            {
                rec.flags[0] |= flags::TEX_ANIM;
                rec.flags[3] = a.packed;
                rec.anim = a.anim;
                rec.anim_xf = a.constants;
                // A flipbook shows one frame of its texture at a time: it is
                // loaded for the frame's size on screen (#1229). The Legacy
                // Viewer does so only at rate 0, where the frame goes into the
                // texture entry's scale (LLVOVolume::animateTextures); a running
                // animation keeps the entry's scale there, and a 4 x 4 grid
                // loads four times too coarse each way.
                if let Some(r) = a.frame_repeats {
                    repeats = r;
                }
            }
            // (a flexible prim bends without its records being written again)
            rec.set_own_normals(
                !rigged
                    && !matches!(g.geom, Some(GeomKey::Flexible { .. }))
                    && geom.pick_faces.get(fi).and_then(Option::as_ref).is_some_and(|f| f.own_normals),
            );
            rec.set_hud_zoom(hud_zoom);
            rec.set_ignore_object_pick(ignored);
            if !g.hud {
                rec.flags[3] |= flags::OBJECT_MASK_PICK;
            }
            // Alt-focus keeps an emissive mask's clear texels whatever the
            // face's alpha, also where EMISSIVE_MASK is dropped above
            // (LLVOVolume::lineSegmentIntersect's `ignore_alpha`).
            if legacy_alpha == Some(legacy_mat::alpha_mode::EMISSIVE) {
                rec.flags[3] |= flags::PICK_IGNORES_ALPHA;
            }
            rec.set_world_blend_pick(
                !g.hud
                    && wearer.is_none()
                    && matches!(pbr_alpha, None | Some(1))
                    && matches!(legacy_alpha, None | Some(legacy_mat::alpha_mode::BLEND)),
            );
            rec.set_anchor(anchor.map(|a| a.matrix));
            let record = if let Some(record) = kept_record(&mut had, fi as u8) {
                renderer.records.renew(record, rec, prepared_joints);
                record
            } else if let Some(count) = prepared_joints {
                renderer.records.alloc_rigged(rec, count)
            } else {
                renderer.records.alloc(rec)
            };
            g.faces.push(FaceDraw {
                te_index: fi as u8,
                record,
                cmd: DrawCmd {
                    index_count: alloc.index_count,
                    first_index: alloc.index_offset,
                    base_vertex: alloc.vertex_offset as i32,
                    record,
                    bounds: [0.0; 4],
                },
                base_slot: rec.tex[0],
                tex_id: base_tex,
                aux_tex,
                bump_height_source,
                te_alpha: if invisible { 0.0 } else { rec.base_color[3] },
                pbr_alpha,
                waiting_pbr,
                legacy_alpha,
                legacy_glare,
                two_sided,
                repeats,
                glow: rec.emissive[3] > 0.0,
                shines: lens_lights::shines(rec.flags[0], rec.emissive),
                pass: Pass::Hidden,
                glow_pool: false,
                rez_glow: false,
                system: None,
                // (its rank is written once its pass is known, finish_faces)
                layer: rigged.then_some(face_layer),
                first_person_hidden: false,
            });
        }
        // (a record no face took back)
        for (_, record) in had {
            renderer.records.free(record);
        }
        self.give_back(&mut g, old_tex);
        g.tex_generation = self.textures.generation;
        g.mat_generation = self.materials.generation;
        g.built_faces = geom.faces.iter().filter(|f| f.is_some()).count();
        // g.rigged is set only after rebuild_faces returns; use the skin we
        // just bound so the first classify already skips auto-Mask.
        let object_auto_mask = rigged_owner.is_none() && !g.hud;
        self.finish_faces(renderer, idx, &mut g, object_auto_mask);
        let hair_kind = if !g.hud && wearer.is_some() && o.visual_volume().is_mesh() {
            let (named_hair, to_head) = self.attachment_hair_context(world, idx, anchor.is_some().then_some(model));
            let skin = match g.geom {
                Some(GeomKey::Mesh { id, .. }) if rigged_owner.is_some() => self.meshes.meta(&id).and_then(|m| m.skin),
                _ => None,
            };
            let candidate = hair_physics::classify_hair_attachment(
                true,
                g.faces.iter().any(|f| f.layer.and_then(|l| l.bake).is_some()),
                skin.as_deref(),
                Some(&geom.joint_bounds),
                to_head.is_some(),
            );
            // Reuse the existing bounded name lookup for weighted ear
            // links. A linked piece may be nowhere near the main mesh.
            if named_hair.is_none()
                && (candidate != hair_physics::HairKind::None
                    || skin
                        .as_deref()
                        .is_some_and(|s| skin_binds::uses_ear_bones(&self.avatar_lib.rig, s, &geom.joint_bounds)))
            {
                self.queue_hair_name(world, idx, Instant::now());
            }
            if named_hair == Some(true) && !g.named_pelvic {
                candidate
            } else {
                hair_physics::HairKind::None
            }
        } else {
            hair_physics::HairKind::None
        };
        g.hair_kind = hair_kind;
        if hair_kind != hair_physics::HairKind::None {
            Self::set_hair_records(&mut self.skin_binds, &self.avatar_lib.rig, renderer, &g, Some(geom));
        }
        if ignored && !g.faces.is_empty() {
            self.ignored_draws.insert(idx);
        }
        self.gpu[idx] = g;
    }

    /// Gives back the textures that an object `had` before its faces were built
    /// again. A sculpt keeps the map that it waits for, whatever stands in for it:
    /// nothing else would hold it until the object's next sync.
    fn give_back(&mut self, g: &mut ObjGpu, had: Vec<Uuid>) {
        for t in had {
            if g.sculpt_wait == Some(t) && !g.tex_ids.contains(&t) {
                g.tex_ids.push(t);
            } else {
                self.textures.release(&t);
            }
        }
    }

    /// The pose object `idx`'s own data gives at this sync (a move of its
    /// own starts a hold, shelter_hold.rs), and whether it is out of the
    /// rain's shelter map (`moves_for_shelter`). A HUD is never in it.
    fn note_shelter_pose(&mut self, world: &World, idx: usize, hud: bool) -> bool {
        let now = self.held_at.unwrap_or_else(Instant::now);
        if !hud
            && let (Some(o), Some(g)) = (world.objects.get(idx), self.gpu.get_mut(idx))
            && g.shelter.note(o.position, o.rotation, now)
            && let Some(end) = g.shelter.end()
        {
            self.shelter_holds.push(end, idx);
        }
        Self::moves_for_shelter(world, &self.gpu, idx, now)
    }

    /// The holds that ended by `now`: those objects and what is linked to
    /// them are synced once more, which puts them back into the shelter map
    /// (an object moved again since waits for its new end).
    fn end_shelter_holds(&mut self, world: &World, now: Instant) {
        while let Some(idx) = self.shelter_holds.pop_due(now) {
            let Some(g) = self.gpu.get_mut(idx) else {
                continue;
            };
            match g.shelter.due(now) {
                shelter_hold::Due::Later(end) => self.shelter_holds.push(end, idx),
                shelter_hold::Due::Stale => {}
                shelter_hold::Due::Ended => {
                    // (a linkset is 256 prims at most; attachments hang a
                    // level deeper)
                    let mut linked = vec![idx];
                    let mut seen = 0;
                    while let Some(i) = linked.pop()
                        && seen < 1024
                    {
                        seen += 1;
                        self.sets.dirty.insert(i);
                        if let Some(o) = world.objects.get(i) {
                            linked.extend_from_slice(world.objects.children_of(&o.key));
                        }
                    }
                }
            }
        }
    }

    /// Whether object `idx` moves as far as the rain's shelter map is
    /// concerned, it or a prim it is linked to (up to its root): physical
    /// (FLAGS_USE_PHYSICS), drawn moving (`Object::has_motion`: a reported
    /// velocity or spin however slow, a correction fading; the same test as
    /// the drawing's, where a threshold of its own left a slow spin in the
    /// map), or moved by its own data a while ago (`ShelterPose::held`: a
    /// rotation a script steps carries no motion). The map is drawn from
    /// what stands still: what moves in it lays its old shape under the
    /// snow and the rain, in the map's squares (#3642).
    /// Whether an object `moves_for_shelter` only because it, or a prim it
    /// is linked to, was moved by its own data a while ago
    /// (`ShelterPose::held`), nothing of it physical or drawn moving: it
    /// stands where the squares' print counts it (`Scene::survey`).
    pub(super) fn moved_and_still(world: &World, gpu: &[ObjGpu], mut idx: usize, now: Instant) -> bool {
        let mut held = false;
        for _ in 0..sync_sets::MAX_DEPTH {
            let Some(o) = world.objects.get(idx) else {
                break;
            };
            if o.update_flags & 1 != 0 || o.has_motion() {
                return false;
            }
            held |= gpu.get(idx).is_some_and(|g| g.shelter.held(now));
            let Some(parent) = world.objects.parent_of(o) else {
                break;
            };
            idx = parent;
        }
        held
    }

    pub(super) fn moves_for_shelter(world: &World, gpu: &[ObjGpu], mut idx: usize, now: Instant) -> bool {
        for _ in 0..sync_sets::MAX_DEPTH {
            let Some(o) = world.objects.get(idx) else {
                return false;
            };
            if o.update_flags & 1 != 0 || o.has_motion() || gpu.get(idx).is_some_and(|g| g.shelter.held(now)) {
                return true;
            }
            let Some(parent) = world.objects.parent_of(o) else {
                return false;
            };
            idx = parent;
        }
        false
    }

    /// For an attachment, the wearing avatar (full id, object index).
    /// LLViewerObjectList::setAllObjectPBRDefaultTextures (called by the
    /// RLVa handler of `RLV_MODIFIER_SETCAM_TEXTURE`, rlvhandler.cpp): when
    /// the forced texture comes or changes, the glTF materials then loaded on
    /// the faces of the volumes present that are not worn and carry no
    /// override get it as their base colour. The material is shared, so a
    /// face that shows it later without an override takes it too; a
    /// material loaded afterwards, or a face with an override, keeps its
    /// own. Cleared when the texture goes.
    fn rlva_pbr_snapshot(&mut self, world: &World, on: bool) {
        if !on {
            self.rlva_pbr_covered.clear();
            return;
        }
        for (idx, o) in world.objects.slots.iter().enumerate() {
            let Some(o) = o else {
                continue;
            };
            let worn = o.pcode != aurora_prim::params::LL_PCODE_VOLUME || Self::wearer_avatar(world, idx).is_some();
            let overrides = world.gltf_overrides.get(&o.key);
            let overridden = |face: u8| overrides.is_some_and(|s| s.iter().any(|(f, _)| *f == face));
            let materials = &self.materials;
            let covered: Vec<Uuid> =
                rlva_pbr_covered_faces(worn, &o.extra.render_materials, overridden, |id| materials.is_loaded(id)).collect();
            self.rlva_pbr_covered.extend(covered);
        }
    }

    fn wearer_avatar(world: &World, mut idx: usize) -> Option<(Uuid, usize)> {
        for _ in 0..sync_sets::MAX_DEPTH {
            let o = world.objects.get(idx)?;
            if o.is_avatar() {
                return Some((o.full_id, idx));
            }
            idx = world.objects.parent_of(o)?;
        }
        None
    }

    /// The avatar whose bakes replace the "use baked" placeholders of object
    /// `idx`: its wearer, unless it is a HUD or an animated object, whose
    /// skeleton is its own. On the ground, on a HUD or on an animesh the
    /// placeholder is drawn as the texture asset it is
    /// (LLViewerObject::getBakedTextureForMagicId, llviewerobject.cpp).
    fn bake_wearer(world: &World, idx: usize, hud: bool) -> Option<(Uuid, usize)> {
        let wearer = Self::wearer_avatar(world, idx)?;
        (!hud && Self::skeleton_owner(world, idx) == Some(wearer)).then_some(wearer)
    }

    /// LLVOAvatarSelf::updateAttachmentVisibility uses the root attachment's
    /// avatar_lad.xml flag for all its linked prims, rigged or not.
    fn attachment_first_person_hidden(world: &World, mut idx: usize) -> bool {
        for _ in 0..64 {
            let Some(object) = world.objects.get(idx) else { return false };
            let Some(parent) = world.objects.parent_of(object) else {
                return false;
            };
            if world.objects.get(parent).is_some_and(|p| p.is_avatar()) {
                return world
                    .avatar_lib
                    .attach_points
                    .get(&object.attachment_point())
                    .is_some_and(|p| !p.hud && !p.visible_in_first_person);
            }
            idx = parent;
        }
        false
    }

    fn first_person_object_visible(&self, idx: usize, g: &ObjGpu) -> bool {
        g.hud
            || self.first_person.is_none()
            || self.agent_idx.is_none()
            || g.avatar(idx) != self.agent_idx
            || (self.first_person == Some(true) && !g.first_person_hidden)
    }

    pub fn set_first_person(&mut self, show: Option<bool>) {
        if self.first_person != show {
            self.first_person = show;
            self.hover.invalidate();
        }
    }

    /// Object `idx` changed or arrived through the store: if it is worn, what
    /// its wearer's attachments show of its bakes is looked at again.
    fn note_worn_change(&mut self, world: &World, idx: usize) {
        if world.objects.get(idx).is_some_and(|o| !o.is_avatar())
            && let Some((_, wearer)) = Self::wearer_avatar(world, idx)
        {
            self.bom_stale.insert(wearer);
        }
    }

    /// Whether an avatar's full sync looks again at the bake slots its
    /// attachments show (`bom_mask`): its first one, something it wears
    /// changed, arrived or left (`bom_stale`), or its turn of the sweep.
    fn bom_mask_due(&self, idx: usize) -> bool {
        !self.gpu.get(idx).is_some_and(|g| g.is_avatar)
            || self.bom_stale.contains(&idx)
            || (self.frame as usize + idx).is_multiple_of(BOM_SWEEP_FRAMES)
    }

    /// Those bake slots for the avatars `plans` syncs in full and that need
    /// them looked at again (`bom_mask_due`), found on the frame's helper
    /// threads: each walks every prim an avatar wears and its faces, and
    /// while a crowd arrives what they wear keeps arriving and changing.
    /// Nothing the loop over `plans` does before an avatar's turn changes
    /// what this reads: what it wears comes after it (the plans go by level
    /// of the parent chains), and a full sync does not change the texture
    /// entries, the overrides or the materials loaded (but the blank
    /// material, which shows no bake).
    fn bom_masks_due(&self, world: &World, plans: &[(usize, Plan)]) -> FastMap<usize, u64> {
        let due: Vec<usize> = plans
            .iter()
            .filter(|(idx, plan)| {
                matches!(plan, Plan::Full { .. }) && world.objects.get(*idx).is_some_and(|o| o.is_avatar()) && self.bom_mask_due(*idx)
            })
            .map(|(idx, _)| *idx)
            .collect();
        frame_par::filter_map_indexed(&due, MASK_GRAIN, |_, &idx| Some((idx, self.bom_mask(world, idx))))
            .into_iter()
            .collect()
    }

    /// Bake slots (texture-entry index bits) shown by the avatar's attachments
    /// and their child prims. Preserve the texture-entry rule of
    /// LLVOAvatar::updateMeshVisibility and also count rendered PBR maps so
    /// a body using only PBR BOM does not overlap the system body.
    pub(crate) fn bom_mask(&self, world: &World, avatar_idx: usize) -> u64 {
        let Some(av) = world.objects.get(avatar_idx) else {
            return 0;
        };
        let mut mask = 0u64;
        let mut scan = |i: usize| {
            if let Some(o) = world.objects.get(i)
                && let Some(te) = &o.te
            {
                let mark = |bits: &mut u64, texture: Uuid| {
                    if let Some((slot, _)) = avatar::bake_slot_for(&texture) {
                        *bits |= 1u64 << slot.min(63);
                    }
                };
                let material = |bits: &mut u64, fi: usize, mid: Uuid| {
                    let appearance = o.local_appearance(fi);
                    let ov = world
                        .gltf_overrides
                        .get(&o.key)
                        .and_then(|s| s.iter().rev().find(|(face, _)| *face as usize == fi))
                        .map(|(_, ov)| ov)
                        .filter(|_| o.takes_simulator_override(fi));
                    let status = self
                        .materials
                        .peek(&mid)
                        .map_or(meshes::MaterialStatus::Pending, meshes::MaterialStatus::Loaded);
                    let mut m = meshes::render_material(&status, ov);
                    if let Some(appearance) = appearance {
                        appearance.apply_pbr(&mut m);
                    }
                    self.display_material(&mut m);
                    for id in [
                        m.base_color_texture,
                        m.normal_texture,
                        m.metallic_roughness_texture,
                        m.emissive_texture,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        mark(bits, id);
                    }
                };
                // (a local mesh preview draws its own materials: the slow
                // path reads what is drawn)
                if o.render.local_appearance.is_empty() && o.render.local_volume.is_none() && te.faces.len() <= u64::BITS as usize {
                    // The decoded entry usually repeats its default over many slots.
                    let mut previous = Uuid::nil();
                    for face in &te.faces {
                        if face.texture != previous {
                            previous = face.texture;
                            mark(&mut mask, previous);
                        }
                    }
                    // visual_material takes the first match, even if it is nil.
                    let mut seen = o.render.blinn_phong_faces;
                    for &(face, mid) in &o.extra.render_materials {
                        if face as usize >= te.faces.len() || seen & (1u64 << face) != 0 {
                            continue;
                        }
                        seen |= 1u64 << face;
                        if !mid.is_nil() {
                            material(&mut mask, face as usize, mid);
                        }
                    }
                } else {
                    for fi in 0..te.faces.len() {
                        mark(&mut mask, o.visual_texture_face(fi).texture);
                        if let Some(mid) = o.visual_material(fi) {
                            material(&mut mask, fi, mid);
                        }
                    }
                }
            }
        };
        for &att in world.objects.children_of(&av.key) {
            if Self::skeleton_owner(world, att).is_some_and(|(_, i)| i != avatar_idx) {
                continue;
            }
            scan(att);
            if let Some(a) = world.objects.get(att) {
                for &c in world.objects.children_of(&a.key) {
                    scan(c);
                }
            }
        }
        mask
    }

    fn body_part_weights(&self, world: &World, owner: Uuid) -> HashMap<i32, f32> {
        // A shape transition may have advanced since the pose was evaluated.
        let values = world.visual_params(&owner).unwrap_or(&[]);
        let mut weights = self.avatar_lib.shape_params.effective_weights(values);
        // LLHandMotion moves the live hands relative to this baked pose.
        weights.insert(default_motions::RELAXED_HANDS, 1.0);
        weights
    }

    fn sync_avatar(&mut self, renderer: &mut Renderer, world: &World, idx: usize, pos: Vec3, rot: Quat) {
        let Some(o) = world.objects.get(idx) else {
            return;
        };
        let lib = self.avatar_lib.clone();
        // parts are in skeleton space: put the pelvis at the avatar position
        let avatar_model = Mat4::from_rotation_translation(rot, pos) * Mat4::from_translation(-lib.pelvis);
        let palette = self.palette_base(o.full_id);
        // its records read the skeleton's place in the palette (anchors.rs):
        // nothing to write again when the avatar moves or turns
        let anchor = anchors::enabled()
            .then(|| Self::anchor_matrix(&self.palette_slots, self.palettes.len(), o, 0))
            .flatten();
        if anchor.is_some() {
            self.anchors.keep(idx as u32, o.full_id, 0);
        }
        let record_model = if anchor.is_some() { Mat4::IDENTITY } else { avatar_model }.to_cols_array_2d();
        let system_binds = self.skin_binds.system(&self.avatar_lib.rig);
        let appearance_gen = world.appearance_generation(&o.full_id);
        // bakes used by attachments: when something worn changed, and every
        // BOM_SWEEP_FRAMES in case (each time it walks every prim worn)
        // (found beforehand on the helper threads by `bom_masks_due` when
        // the sync's apply step got here)
        let bom_mask =
            if !self.gpu[idx].is_avatar || self.bom_stale.remove(&idx) || (self.frame as usize + idx).is_multiple_of(BOM_SWEEP_FRAMES) {
                self.bom_ready.remove(&idx).unwrap_or_else(|| self.bom_mask(world, idx))
            } else {
                self.gpu[idx].bom_mask
            };
        // over the complexity limit: grey silhouette of the system body
        // (Pipeline::generateImpostor: avatar geometry only, alpha masking
        // off, filled with the muted color LLColor4::grey4)
        let jelly = self.too_complex.contains(&idx);
        let rlva_silhouette = self.rlva_silhouettes.contains(&idx);
        let g = &self.gpu[idx];
        // (a morphed part that was being built is there, or never will be)
        let morphs_arrived = g.morph_pending && g.morph_geoms.iter().all(|k| self.geom_ready(k).is_some() || self.geom_failed(k));
        let needs_full = !g.is_avatar
            || g.faces.len()
                != lib
                    .parts
                    .iter()
                    .filter(|p| world.rlva_body_part_visible(o.full_id == world.agent_id, p.name))
                    .count()
            || g.tex_generation != appearance_gen
            || g.bom_mask != bom_mask
            || g.jelly != jelly
            || g.rlva_silhouette != rlva_silhouette
            || morphs_arrived;
        if needs_full {
            let mut g = std::mem::take(&mut self.gpu[idx]);
            self.drop_faces(renderer, idx, &mut g);
            let old_tex: Vec<Uuid> = std::mem::take(&mut g.tex_ids);
            // the body parts as the avatar's shape morphs them (morph.rs)
            let mut weights: Option<HashMap<i32, f32>> = None;
            let held = std::mem::take(&mut g.morph_geoms);
            g.morph_pending = false;
            for (pi, part) in lib.parts.iter().enumerate() {
                if !world.rlva_body_part_visible(o.full_id == world.agent_id, part.name) {
                    continue;
                }
                let tex = self.shown_bake(renderer, world, idx, part.bake_te);
                // Skirt only when a skirt bake exists; invisible bakes hide parts.
                let hidden = match tex {
                    Some(t) => t == avatar::IMG_INVISIBLE || (part.name == "skirt" && t == avatar::IMG_DEFAULT_AVATAR),
                    None => part.name == "skirt",
                };
                // a worn mesh shows this bake: hide the system part
                // (LLVOAvatar::updateMeshVisibility)
                let hidden = if jelly {
                    part.name == "skirt" && tex.is_none_or(|t| t == avatar::IMG_DEFAULT_AVATAR)
                } else {
                    hidden || bom_mask & (1u64 << part.bake_te.min(63)) != 0
                };
                // (a hidden part is not morphed: most avatars hide the whole
                // system body under a mesh one)
                let mut key = GeomKey::AvatarPart(pi as u8);
                let morphed = (!hidden).then(|| {
                    let w = weights.get_or_insert_with(|| self.body_part_weights(world, o.full_id));
                    self.avatar_morph(pi as u8, w)
                });
                if let Some(morphed) = morphed.flatten() {
                    self.geom_ref(morphed);
                    g.morph_geoms.push(morphed);
                    if self.geom_ready(&morphed).is_some() {
                        key = morphed;
                    } else {
                        // drawn as its file has it until the morph is built
                        g.morph_pending |= !self.geom_failed(&morphed);
                    }
                }
                let Some(geom) = self.geom_ready(&key) else {
                    continue;
                };
                let Some(Some(alloc)) = geom.faces.first().copied() else {
                    continue;
                };
                let minimum_alpha = if part.name == "skirt" {
                    AVATAR_SKIRT_MINIMUM_ALPHA
                } else {
                    AVATAR_MINIMUM_ALPHA
                };
                let mut rec = DrawRecord {
                    model: record_model,
                    params: [0.0, 0.0, 0.8, minimum_alpha],
                    flags: [flags::SKINNED, palette, system_binds, 0],
                    // the OIT tie-break: the avatar's id and the part, in a
                    // range of its own above the faces of an object
                    identity: [aurora_render::oit_tie(*o.full_id.as_bytes(), 0x8000 | pi as u32), 0, 0, 0],
                    ..Default::default()
                };
                if let Some((base, count, moving)) = self.live_morphs.parts.get(pi).copied().flatten() {
                    rec.flags[0] |= flags::LIP_SYNC;
                    rec.anim = [alloc.vertex_offset, base, count, moving];
                }
                let mut slot = aurora_render::textures::WHITE;
                if jelly {
                    rec.base_color = if rlva_silhouette {
                        [0.05, 0.05, 0.05, 1.0]
                    } else {
                        [0.3, 0.3, 0.3, 1.0]
                    };
                    rec.flags[0] |= flags::FULLBRIGHT;
                } else if let Some(t) = tex.filter(|t| *t != avatar::IMG_DEFAULT_AVATAR && !t.is_nil()) {
                    let src = avatar::bake_name(part.bake_te)
                        .map(|b| world.bake_source(o.full_id, b, t))
                        .unwrap_or(TexSource::Asset);
                    slot = self.textures.acquire(renderer, t, src);
                    g.tex_ids.push(t);
                } else {
                    rec.base_color = [0.62, 0.58, 0.66, 1.0];
                }
                rec.tex[0] = slot;
                rec.set_anchor(anchor);
                let record = renderer.records.alloc(rec);
                g.faces.push(FaceDraw {
                    te_index: 0,
                    record,
                    cmd: DrawCmd {
                        index_count: alloc.index_count,
                        first_index: alloc.index_offset,
                        base_vertex: alloc.vertex_offset as i32,
                        record,
                        bounds: [0.0; 4],
                    },
                    base_slot: slot,
                    tex_id: tex.unwrap_or(Uuid::nil()),
                    aux_tex: [Uuid::nil(); 3],
                    bump_height_source: Uuid::nil(),
                    te_alpha: if hidden { 0.0 } else { 1.0 },
                    pbr_alpha: None,
                    waiting_pbr: false,
                    legacy_alpha: None,
                    legacy_glare: false,
                    two_sided: false,
                    repeats: 1.0,
                    glow: false,
                    shines: false,
                    pass: Pass::Hidden,
                    glow_pool: false,
                    rez_glow: false,
                    system: Some(SystemPart::of(part.name)),
                    layer: None,
                    first_person_hidden: matches!(part.name, "head" | "hair" | "eyelashes" | "eye_left" | "eye_right"),
                });
            }
            for t in old_tex {
                self.textures.release(&t);
            }
            // (after the new ones are held: a geometry kept is not let go)
            for k in held {
                self.geom_unref(k);
            }
            g.is_avatar = true;
            g.body_palette = palette + 1;
            g.tex_generation = appearance_gen;
            g.bom_mask = bom_mask;
            g.jelly = jelly;
            g.rlva_silhouette = rlva_silhouette;
            // (the avatar's own body: neither rigged nor a HUD)
            self.finish_faces(renderer, idx, &mut g, true);
            self.gpu[idx] = g;
        } else {
            // (unchanged records are not uploaded again)
            for f in &self.gpu[idx].faces {
                renderer.records.set_placement(f.record, record_model, anchor);
            }
        }
        // the couple partner the animation editor moved (or held while they
        // walk in the world) is drawn away from their place: their body is
        // checked against where it is drawn, or it would be culled there
        let drawn = world
            .avatar_models
            .get(&o.full_id)
            .and_then(|model| world.couple_shift(o.full_id, *model))
            .map_or(pos, |shift| shift.transform_point3(pos));
        let posed = self.posed_avatar_sphere(o.full_id, palette, system_binds, avatar_model, drawn);
        let g = &mut self.gpu[idx];
        g.center = pos;
        g.radius = 1.2;
        g.posed_sphere = posed;
    }

    /// Sphere of an avatar's system body as posed by its current palette
    /// (joint boxes of the skinned vertices, as `animesh::posed_bounds`),
    /// for culling and occlusion; None before a sane pose exists.
    fn posed_avatar_sphere(&mut self, _id: Uuid, palette_base: u32, binds: u32, model: Mat4, pos: Vec3) -> Option<(Vec3, f32)> {
        if self.system_bounds.is_empty() {
            let mut boxes = HashMap::<u8, (Vec3, Vec3)>::new();
            for i in 0..self.avatar_lib.parts.len() {
                for b in self.geom_ready(&GeomKey::AvatarPart(i as u8))?.joint_bounds.iter() {
                    let e = boxes.entry(b.joint).or_insert((b.min, b.max));
                    e.0 = e.0.min(b.min);
                    e.1 = e.1.max(b.max);
                }
            }
            self.system_bounds = boxes
                .into_iter()
                .map(|(joint, (min, max))| animesh::JointBounds { joint, min, max })
                .collect();
        }
        let (c, r) = animesh::posed_bounds(&self.system_bounds, |j| {
            let b = self.skin_binds.list().get(binds as usize + j as usize)?;
            let p = self.palettes.get(palette_base as usize + b.joint[0] as usize)?;
            Some(model * Mat4::from_cols_array_2d(p) * Mat4::from_cols_array_2d(&b.inverse_bind))
        })?;
        // a palette not posed yet collapses the body (or throws it away)
        (c.is_finite() && (0.3..8.0).contains(&r) && c.distance(pos) < BODY_REACH).then_some((c, r))
    }

    // ------------------------------------------------------------ terrain & water

    /// What to draw of a square of land to survey it from above: its terrain
    /// and the solid faces of what stands on it. Not what moves, the avatars
    /// nor what they wear. None while the shape of one of its objects is
    /// still to come, if it `wait`s for them. With it, whether the picture
    /// lacks something not waited for any longer: an object still to sync,
    /// one whose shape is still to come, or one drawn with the shape it had
    /// before while the one that replaces it is made. The picture is not
    /// kept under the objects' print then (`survey::print_taken`).
    pub fn survey(
        &self,
        world: &World,
        ((cell_x, cell_y), (square_x, square_y)): crate::far_terrain::survey::Place,
        wait: bool,
        tag: u64,
        reply: std::sync::mpsc::Sender<aurora_render::far_survey::Picture>,
    ) -> Option<(aurora_render::far_survey::Survey, bool)> {
        use crate::far_terrain::survey::SQUARE;
        let mut old_shape = false;
        let (ox, oy) = world.main_origin()?;
        let corner = glam::Vec2::new(
            (f64::from(cell_x) * 256.0 - f64::from(ox)) as f32 + square_x as f32 * SQUARE,
            (f64::from(cell_y) * 256.0 - f64::from(oy)) as f32 + square_y as f32 * SQUARE,
        );
        let over = |center: Vec3, radius: f32| {
            let p = center.truncate() - corner;
            p.cmpge(glam::Vec2::splat(-radius)).all() && p.cmple(glam::Vec2::splat(SQUARE + radius)).all()
        };
        let mut survey = aurora_render::far_survey::Survey {
            corner: corner.to_array(),
            size: SQUARE,
            range: [f32::MAX, f32::MIN],
            // (the surveyed region's own: a lake's over a dam)
            water: world
                .regions
                .get(&aurora_net::origin_to_handle(cell_x * 256, cell_y * 256))
                .and_then(|r| r.info.as_ref())
                .map_or(world.main_water_height(), |i| i.water_height),
            terrain: Vec::new(),
            terrain_pbr: Vec::new(),
            objects: Vec::new(),
            see_through: Vec::new(),
            cuts: aurora_render::far_survey::FIRST_CUT,
            tag,
            reply,
        };
        for region in self.regions.values() {
            for chunk in region.chunks.values() {
                let center = chunk.world_center(region.offset);
                if !over(center, chunk.radius) {
                    continue;
                }
                survey.range[0] = survey.range[0].min(center.z - chunk.radius);
                survey.range[1] = survey.range[1].max(center.z + chunk.radius);
                let cmd = DrawCmd {
                    index_count: chunk.alloc.index_count,
                    first_index: chunk.alloc.index_offset,
                    base_vertex: chunk.alloc.vertex_offset as i32,
                    record: chunk.record,
                    bounds: [0.0; 4],
                };
                if region.surface.pbr {
                    survey.terrain_pbr.push(cmd);
                } else {
                    survey.terrain.push(cmd);
                }
            }
        }
        if survey.range[0] > survey.range[1] {
            return None;
        }
        // (how low and how high the ground, or the sea, may be under an
        // object: which cuts it adds to, `cuts_reached`)
        let base = [survey.range[0].max(survey.water), survey.range[1].max(survey.water)];
        // the highest cut goes that far over the ground, and no farther
        let highest = survey.range[1].max(survey.water) + aurora_render::far_survey::CUTS[aurora_render::far_survey::CUTS.len() - 1];
        survey.range[0] = survey.range[0].min(survey.water);
        survey.range[1] = highest;
        // an object of the square come but not synced yet (its first sync
        // waits its turn, `sync_arrivals`) has no bounds below, and one
        // whose full sync is put off may still show what it was: where the
        // world puts them decides (the maps survey before the backlog is
        // empty)
        if self.arriving_over(world, |center, radius| center.z - radius <= highest && over(center, radius)) {
            if wait {
                return None;
            }
            // (taken without waiting any longer: the picture is not what
            // the objects' print tells, and is taken again)
            old_shape = true;
        }
        let now = self.held_at.unwrap_or_else(Instant::now);
        for (idx, g) in self.gpu.iter().enumerate() {
            let part = g.is_avatar || g.hud || g.rigged || g.owner_avatar.is_some() || g.skeleton_owner.is_some();
            let unseen = g.hidden || g.unseen || g.parcel_hidden || g.rlva_hidden;
            if part || unseen {
                continue;
            }
            // (one whose shape is being replaced is waited for below where
            // the new shape may reach, which the bounds of the one still
            // drawn do not tell: a cut box made whole)
            let within = |center: Vec3, radius: f32| center.z - radius <= highest && over(center, radius);
            let drawn_here = within(g.center, g.radius);
            if !drawn_here && !Self::next_shape_over(world, idx, g, within) {
                continue;
            }
            // (an object the simulator removed, its faces still drawn while
            // its derez lasts, `Scene::derez_blended`: the squares' print no
            // longer counts it, so pictured it would stay on the map)
            let Some(object) = world.objects.get(idx) else {
                continue;
            };
            // (a temporary object, which the squares' print leaves out,
            // `App::square_prints`: pictured, it would stay on the map after
            // it is gone, its square's print unchanged; before the wait
            // below, which it must not start)
            if crate::far_terrain::survey::left_out(object.update_flags) {
                continue;
            }
            // what moves is left out, but for what only moved a while ago (a
            // door a script stepped): the squares' print counts it where it
            // stands now, so a picture taken without it would be kept under
            // that print, and lack it once it is still. Waited for like a
            // shape still to come, then taken with it, to be pictured again
            if g.physical {
                if !Self::moved_and_still(world, &self.gpu, idx, now) {
                    continue;
                }
                if wait {
                    return None;
                }
                old_shape = true;
            }
            // an object of the square whose shape is not made yet: the
            // square is tried again later, not kept without it (avatars and
            // what they wear, left out above, hold nothing back); not for a
            // shape that will never come (a mesh that failed to download, a
            // sculpt map that is unavailable: the same tests as the avatars'
            // loading, scene/loading.rs); the uploaded level shown until a
            // generated one is made (`stand_in`) holds it back too while it
            // is still to be built or bound, like `sync_plan`'s wait
            // (nor with the shape it had before, while the one that replaces
            // it is made: that picture would be kept under the new shape's
            // print, and not taken again; another level of the same shape
            // is the shape)
            // (a sculpt's placeholder is not its shape either: while its map
            // is unavailable it is all there will be, taken as it is below,
            // but once the map has come the real shape is on its way, and
            // binding it changes nothing in the square's print)
            if GeomKey::shape_to_come(g.geom, g.wanted_geom) {
                let held = g
                    .stand_in
                    .is_some_and(|s| matches!(self.geoms.get(&s).map(|e| &e.state), Some(GeomState::Ready(_) | GeomState::Pending)));
                let coming = held
                    || match g.wanted_geom {
                        None => false,
                        Some(k) if self.geom_failed(&k) => false,
                        Some(GeomKey::Mesh { id, .. }) => !self.meshes.failed(&id),
                        Some(GeomKey::Sculpt { .. }) => !g.sculpt_wait.is_some_and(|t| self.textures.is_unavailable(&t)),
                        Some(_) => true,
                    };
                if coming && wait {
                    return None;
                }
                old_shape |= coming;
            }
            // (only its next shape may reach here: nothing to draw yet)
            if !drawn_here {
                continue;
            }
            // (blended faces too, their see-through parts left out by the
            // survey's shader: roads and decals are often blended; those
            // parts drawn again apart, laid over what is under them: a
            // lake's water)
            survey.cuts |= aurora_render::far_survey::cuts_reached(base, g.center.z - g.radius, g.center.z + g.radius);
            survey
                .objects
                .extend(g.faces.iter().filter(|f| f.pass != Pass::Hidden).map(|f| f.cmd));
            survey
                .see_through
                .extend(g.faces.iter().filter(|f| f.pass == Pass::Blend).map(|f| f.cmd));
        }
        Some((survey, old_shape))
    }

    /// Whether an object waiting for its first sync, or for a full sync put
    /// off to a frame with time left (the shape it is drawn with may be the
    /// one it had before: `wanted_geom` is not the new one yet), stands
    /// `over` a place (its centre and radius in the scene); not those
    /// `survey` leaves out (worn, physical, temporary).
    fn arriving_over(&self, world: &World, over: impl Fn(Vec3, f32) -> bool) -> bool {
        self.sets
            .arrivals
            .iter()
            .chain(self.sets.backlog.iter())
            .any(|idx| Self::world_ball(world, idx).is_some_and(|(center, radius)| over(center, radius)))
    }

    /// Whether the shape object `idx` waits for (`GeomKey::shape_to_come`)
    /// may stand `over` a place, wherever the one drawn meanwhile does: its
    /// size is known, not its bounds yet.
    fn next_shape_over(world: &World, idx: usize, g: &ObjGpu, over: impl Fn(Vec3, f32) -> bool) -> bool {
        GeomKey::shape_to_come(g.geom, g.wanted_geom) && Self::world_ball(world, idx).is_some_and(|(center, radius)| over(center, radius))
    }

    /// Where the world puts an object the survey pictures (its centre and
    /// radius in the scene, from its size: whatever its shape); None for one
    /// it leaves out (worn, physical, temporary).
    fn world_ball(world: &World, idx: usize) -> Option<(Vec3, f32)> {
        use crate::build::edits::FLAGS_USE_PHYSICS;
        let o = world.objects.get(idx)?;
        if o.pcode != aurora_prim::params::LL_PCODE_VOLUME || crate::far_terrain::survey::left_out(o.update_flags) {
            return None;
        }
        let mut at = o.position;
        if o.parent_id != 0 {
            let par = world.objects.parent_of(o).and_then(|i| world.objects.get(i))?;
            // (a physical root's children are left out of the survey
            // too: not waited for)
            if par.is_avatar() || par.parent_id != 0 || par.update_flags & FLAGS_USE_PHYSICS != 0 {
                return None;
            }
            at = par.position + par.rotation * o.position;
        }
        let off = world.region_offset(o.key.region)?;
        Some((off + at, o.scale.length() * 0.5))
    }

    /// Starts to look at the objects of a 256 m square of the grid, to be
    /// shown from afar later (far_terrain/objects.rs).
    pub fn far_look(&self, world: &World, cell: crate::far_terrain::Cell, eye: Vec3) -> Option<far_objects::Look> {
        let origin = world.main_origin()?;
        Some(far_objects::Look {
            cell,
            origin,
            next: 0,
            found: far_objects::Found {
                folder: self.textures.cache_dir().to_path_buf(),
                eye: eye - far_objects::corner(cell, origin),
                reach: self.draw_distance,
                ..Default::default()
            },
        })
    }

    /// The void water's height while the far terrain is drawn (`None`:
    /// the agent region's), see `water::WaterGpu::void_height`.
    pub fn set_void_water(&mut self, height: Option<f32>) {
        self.water.void_height = height;
    }

    /// The void water's own height, when it is not the agent region's
    /// (`set_void_water`).
    pub fn void_water_height(&self) -> Option<f32> {
        self.water.void_height
    }

    /// Where the void water lies at its own height, and that height
    /// (`water::WaterGpu::void_water`).
    pub fn void_water(&self) -> Option<([f32; 4], f32)> {
        self.water.void_water()
    }

    /// Goes on with a look for about `time`. Only references are taken here:
    /// the meshes are made in the background.
    pub fn far_objects(
        &self,
        world: &World,
        renderer: &Renderer,
        look: &mut far_objects::Look,
        time: std::time::Duration,
    ) -> far_objects::Step {
        /// Slots between two looks at the clock.
        const SLOTS: usize = 64;
        if world.main_origin() != Some(look.origin) {
            return far_objects::Step::Lost;
        }
        let started = Instant::now();
        let (ox, oy) = look.origin;
        let corner = far_objects::corner(look.cell, look.origin);
        let found = &mut look.found;
        found.reach = found.reach.min(self.draw_distance);
        let to_corner = Mat4::from_translation(-corner);
        while let Some(slot) = world.objects.slots.get(look.next) {
            let idx = look.next;
            if idx.is_multiple_of(SLOTS) && started.elapsed() >= time {
                return far_objects::Step::More;
            }
            look.next += 1;
            let Some(o) = slot else { continue };
            let Some(g) = self.gpu.get(idx) else { continue };
            let part = g.is_avatar || g.hud || g.rigged || g.owner_avatar.is_some() || g.skeleton_owner.is_some();
            let unseen = g.hidden || g.unseen || g.parcel_hidden || g.rlva_hidden || g.physical;
            let passing = o.update_flags & far_objects::TEMPORARY != 0 || o.is_client_preview();
            if part || unseen || passing || g.radius < far_objects::SMALLEST && g.radius > 0.0 {
                continue;
            }
            let center = g.center - corner;
            if g.radius <= 0.0 {
                // (not placed yet)
                let id = far_objects::number(o.full_id);
                found.note(&id);
                found.others.insert(id);
                continue;
            }
            if center.x < 0.0 || center.x >= 256.0 || center.y < 0.0 || center.y >= 256.0 {
                continue;
            }
            let (rx, ry) = aurora_net::handle_to_origin(o.key.region);
            let region = world.regions.get(&o.key.region);
            // (its own region's land, `along` from its centre)
            let land = |along: (f32, f32)| {
                region.map(|r| {
                    let x = g.center.x + along.0 + (f64::from(ox) - f64::from(rx)) as f32;
                    let y = g.center.y + along.1 + (f64::from(oy) - f64::from(ry)) as f32;
                    r.heightmap.sample(x, y)
                })
            };
            // (over its own region's land and water, a lake's included)
            let ground = region.map_or(0.0, |r| {
                let water = r.info.as_ref().map_or(world.main_water_height(), |i| i.water_height);
                land((0.0, 0.0)).unwrap_or(0.0).max(water)
            });
            if center.z - g.radius > ground + far_objects::CEILING {
                continue;
            }
            // (all of it under the land: nothing of it shows)
            let r = g.radius;
            let around = [(0.0, 0.0), (r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r)];
            if far_objects::buried(g.center.z, r, around.into_iter().filter_map(land)) {
                continue;
            }
            let id = far_objects::number(o.full_id);
            let ready = g.geom.and_then(|key| match &self.geoms.get(&key)?.state {
                GeomState::Ready(geom) => Some(geom.clone()),
                _ => None,
            });
            let Some(geometry) = ready.filter(|_| !g.faces.is_empty()) else {
                found.note(&id);
                found.others.insert(id);
                continue;
            };
            let faces: Vec<_> = g
                .faces
                .iter()
                .filter(|f| f.pass != Pass::Hidden && !f.fully_transparent() && !f.water_exclusion())
                .filter_map(|f| {
                    let record = renderer.records.get(f.record)?;
                    let planar = record.flags[0] & (flags::PLANAR | flags::TEX_ANIM) != 0;
                    Some(far_objects::Face {
                        face: usize::from(f.te_index),
                        model: to_corner * Mat4::from_cols_array_2d(&record.model),
                        color: record.base_color,
                        uv: (!planar).then_some((record.uv_st, record.params[0])),
                        pbr: f.pbr_alpha.is_some(),
                        see_through: matches!(f.pass, Pass::Blend | Pass::Mask | Pass::MaskTwoSided),
                        texture: f.tex_id,
                    })
                })
                .collect();
            for f in &faces {
                found
                    .textures
                    .entry(f.texture)
                    .or_insert_with(|| self.textures.preview_source_unnamed(&f.texture));
            }
            found.add(far_objects::Part {
                id,
                center,
                radius: g.radius,
                geometry,
                faces,
            });
        }
        far_objects::Step::Done
    }

    /// Changes when a chunk of terrain comes or goes: what `land_chunks` is
    /// asked again for. (An order of its own in each map: summed.)
    pub fn land_mark(&self) -> u64 {
        self.regions.iter().fold(self.regions.len() as u64, |mark, (handle, region)| {
            let one = (handle ^ (region.chunks.len() as u64).rotate_left(21)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            mark.wrapping_add((one ^ (one >> 31)).wrapping_mul(0xff51_afd7_ed55_8ccd))
        })
    }

    /// The chunks of terrain there are, per 256 m square of the grid (the
    /// far terrain leaves their place to them).
    pub fn land_chunks(&self, world: &World) -> HashMap<crate::far_terrain::Cell, [u32; 2]> {
        self.chunks_of(world, |_| true)
    }

    fn chunks_of(&self, world: &World, taken: impl Fn(&RegionGpu) -> bool) -> HashMap<crate::far_terrain::Cell, [u32; 2]> {
        let mut out = HashMap::new();
        for (handle, region) in self.regions.iter().filter(|(_, r)| taken(r)) {
            let across = world.regions.get(handle).map_or(0, |r| r.heightmap.size_x / CHUNK_CELLS);
            if across > 0 {
                let (x, y) = aurora_net::handle_to_origin(*handle);
                crate::far_terrain::chunk_masks((x / 256, y / 256), across, region.chunks.keys().copied(), &mut out);
            }
        }
        out
    }

    /// Takes in the land that came round the camera, and leaves out of the
    /// draws the water that lies under it (land_map.rs). `saved`: the
    /// heights Far Terrain kept of the regions around; `far`: the far land
    /// of the last frame.
    pub fn follow_land(
        &mut self,
        world: &World,
        eye: Vec3,
        saved: &[(crate::far_terrain::Cell, Arc<crate::far_terrain::heights::RegionHeights>)],
        far: Option<&land_map::FarDrawn>,
        views: land_map::Views,
    ) {
        let void = self.water.void_height.unwrap_or(world.main_water_height());
        self.land_map.update(world, eye.truncate(), saved, far, void, Instant::now());
        // AURORA_WATER_BURIED=0: the water under the land drawn, as before
        // (to compare)
        static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let off = *OFF.get_or_init(|| std::env::var("AURORA_WATER_BURIED").is_ok_and(|v| v.trim() == "0"));
        // (from under the land, the water over it shows; hidden land hides
        // nothing)
        let main = world.main_origin();
        let kept = || {
            let [_, high] = self.land_map.land()?.ground(main?, eye.truncate())?;
            Some(high)
        };
        // (a patch that has not come reads 0 m)
        let real = world.ground_height(eye).filter(|g| *g != 0.0);
        let from_under = real.or_else(kept).is_some_and(|g| eye.z < g);
        let (Some(land), Some(main), false) = (
            self.land_map.land(),
            main,
            off || views.second || from_under || self.hidden_types.terrain || self.hidden_types.water,
        ) else {
            if self.buried_for.take().is_some() {
                self.water.bury(None);
            }
            return;
        };
        let holed = self
            .regions
            .iter()
            .filter(|(_, r)| r.surface.masked)
            .fold(0u64, |mark, (handle, _)| {
                mark.wrapping_add(handle.wrapping_mul(0x9e37_79b9_7f4a_7c15))
            });
        let now = BuriedFor {
            land: land.version,
            main,
            tiles: self.water.key(),
            eye: (eye.truncate() / land_map::CELL).floor().as_ivec2(),
            chunks: self.land_mark() ^ holed,
        };
        let far = far.filter(|_| !views.headset);
        if self
            .buried_for
            .as_ref()
            .is_some_and(|(done, was, _)| *done == now && was.as_ref() == far)
        {
            return;
        }
        let started = Instant::now();
        // (a ground of materials cut out by their alpha has holes)
        let whole = self.chunks_of(world, |r| !r.surface.masked);
        let drawn = land.drawn(main, &whole, far);
        // (the far land's patches are split and joined all the time as the
        // camera flies: the same land is drawn)
        let same = self.buried_for.as_ref().is_some_and(|(done, _, was)| {
            (done.land, done.main, done.tiles, done.eye) == (now.land, now.main, now.tiles, now.eye) && *was == drawn
        });
        if !same {
            let seen_from = (now.eye.as_vec2() + Vec2::splat(0.5)) * land_map::CELL;
            let cover = land_map::Cover::new(land, main, &drawn, seen_from);
            let (under, all) = self.water.bury(Some(&cover));
            let [ground, high] = cover.cells;
            log::debug!(
                "water: {under} patches of {all} under the land ({ground} cells of it over the water, {high} high enough), found in {:.2} ms",
                started.elapsed().as_secs_f32() * 1000.0
            );
        }
        self.buried_for = Some((now, far.cloned(), drawn));
    }

    // ------------------------------------------------------------ culling

    /// Build this frame's draw lists.
    ///
    /// With the GPU lists (`Renderer::gpu_culling`, gpu_cull.rs) the GPU
    /// culls the opaque and masked faces, the object shadow casters and
    /// the reflection / probe draws from the scene's tables; this only
    /// visits the objects with blended or glowing faces (`ObjGpu::special`),
    /// a thirtieth of the objects for the texture usage, the selection,
    /// the pictured impostors and, in debug, everything. Without them (or
    /// AURORA_CPU_CULL=1) every object is visited and every list built here.
    pub fn build_lists(&mut self, renderer: &mut Renderer, view: &CullView, shadows: bool) {
        let t0 = Instant::now();
        self.lists.clear();
        self.lists.selection_occlusion = self.selection_occlusion;
        self.lists.portal_clipping = !self.portals.planes.is_empty();
        self.last_cull = Some(*view);
        let gpu_mode = renderer.gpu_culling();
        let debug_alpha = self.debug_alpha;
        let pass_view = self.pass_view;
        let dd = self.draw_distance;
        let shadow_dist = dd.min(256.0);
        // terrain (none while the Surface Patch rendering type is hidden:
        // not drawn, casting no shadow, in no reflection)
        let terrain_regions = if self.hidden_types.terrain { None } else { Some(&self.regions) };
        for (&handle, r) in terrain_regions.into_iter().flatten() {
            // all of the land there is, whatever the draw distance, as the
            // Second Life viewer, Firestorm and Alchemy (`mInfiniteFarClip`
            // of LLTerrainPartition, llvosurfacepatch.cpp): it stopped at 1.5
            // times that, and a region seen from afar lost its ground in
            // steps of 32 m. Each pass keeps the chunks in its own frustum.
            for c in r.chunks.values() {
                let center = c.world_center(r.offset);
                let cmd = DrawCmd {
                    index_count: c.alloc.index_count,
                    first_index: c.alloc.index_offset,
                    base_vertex: c.alloc.vertex_offset as i32,
                    record: c.record,
                    bounds: [0.0; 4],
                };
                // with the shadows off too: the rain's shelter map takes the
                // terrain (deep snow stands on what it holds, and found no
                // ground on bare land; only it draws them then)
                self.lists.terrain_shadow_casters.push(ShadowCaster {
                    cmd,
                    center,
                    radius: c.radius,
                    alpha: r.surface.masked,
                    two_sided: false,
                });
                if self.reflections {
                    // with its bounds: each reflection pass keeps the chunks
                    // in its own frustum
                    let reflected = cmd.with_bounds(center, c.radius);
                    if r.surface.pbr {
                        self.lists.reflection_terrain_pbr.push(reflected);
                    } else {
                        self.lists.reflection_terrain.push(reflected);
                    }
                }
                if view.sphere_visible(center, c.radius) {
                    // one shader per kind of terrain (env.wgsl)
                    if r.surface.masked {
                        self.lists.terrain_mask.push(cmd);
                    } else if r.surface.pbr {
                        self.lists.terrain_pbr.push(cmd);
                    } else {
                        self.lists.terrain.push(cmd);
                    }
                    for record in self.land_overlays.records(handle) {
                        self.lists.land_overlay.push(DrawCmd { record, ..cmd });
                    }
                }
            }
        }
        // (a hidden water draws neither itself nor its reflection pass)
        if !self.hidden_types.water {
            self.lists
                .water
                .extend(self.water.draws(view, self.water_effects.geometry, self.planet_radius));
        }

        // Full avatars (our own first), then impostors. Adaptive mode
        // prioritises the camera's subjects within RenderAvatarMaxNonImpostors.
        let index_mode = list_index::mode();
        // (a thirtieth of the frames: the check walks every object)
        if index_mode == list_index::Mode::Check && self.frame.is_multiple_of(30) {
            self.list_index.verify(&self.gpu);
        }
        let by_index = index_mode != list_index::Mode::Walk;
        let avatar_distance = |i: usize, g: &ObjGpu| self.avatar_distance(i, g, view.eye);
        // (those the photo's isolation leaves out take no place, not even
        // as an impostor)
        // (but those a strobe leaves out for a frame keep theirs: nobody else
        // must look otherwise in it)
        let there = |i: usize, g: &ObjGpu| !g.hidden || !self.replay_flagged.is_empty() && self.strobe_slots.contains(&i);
        let mut avatars: Vec<(f32, usize)> = if by_index {
            self.list_index
                .with(list_index::AVATAR)
                .filter_map(|(i, _)| Some(i).zip(self.gpu.get(i).filter(|g| there(i, g))))
                .map(|(i, g)| (avatar_distance(i, g), i))
                .collect()
        } else {
            self.gpu
                .iter()
                .enumerate()
                .filter(|&(i, g)| g.is_avatar && there(i, g))
                .map(|(i, g)| (avatar_distance(i, g), i))
                .collect()
        };
        avatars.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut avatar_ok = self.full_avatars(&avatars, view);
        self.replay_full_avatars(&mut avatar_ok);
        for &index in self.portals.planes.keys() {
            avatar_ok[index] = true;
        }
        let imp_avatars = self.carded_avatars(&avatars, &avatar_ok, view);
        let mut avatar_far = vec![false; self.gpu.len()];
        for a in &imp_avatars {
            avatar_far[a.idx] = true;
        }
        let mut plan = self.impostors.plan(&imp_avatars, view.eye, Instant::now());
        self.far_avatars.clear();
        self.far_avatars.extend(imp_avatars.iter().map(|a| (a.idx, *a)));
        if self.sync_check.is_some() {
            let (taken, stale, since) = &mut self.picture_check;
            *taken += plan.capture.len() as u64;
            *stale += plan.capture.keys().filter(|i| !self.posed_now.contains(i)).count() as u64;
            let since = since.get_or_insert_with(Instant::now);
            if since.elapsed().as_secs() >= 10 {
                let (kept, wrong) = std::mem::take(&mut self.anchors.kept_centres);
                let (anchors, wrong_anchors) = std::mem::take(&mut self.anchors.kept_anchors);
                let (moved, wrong_moved) = std::mem::take(&mut self.anchors.mover_placed);
                log::info!(
                    "impostor pictures: {taken} taken, {stale} with the pose of an earlier frame | anchored centres kept: {kept}, {wrong} not where their anchor puts them | anchors kept: {anchors}, {wrong_anchors} not what their wearer gives | placed from a mover: {moved}, {wrong_moved} not where the sync would put them"
                );
                self.picture_check = (0, 0, Some(Instant::now()));
            }
        }
        self.stats.avatars_hidden = imp_avatars.len();
        // (sorted by distance, ours first at -1)
        let within = |radius: f32| {
            let radius = radius.min(dd);
            if radius > 0.0 {
                avatars.partition_point(|(d, _)| *d < radius)
            } else {
                0
            }
        };
        self.stats.avatars_in_range = within(dd);
        let radius = self.avatar_count_radius;
        let (outer, inner) = if radius > 0.0 {
            (within(radius), within(radius - crate::settings::autotune::DISTANCE_MARGIN))
        } else {
            (0, 0)
        };
        self.stats.avatars_within = outer;
        self.stats.avatars_well_within = inner;
        self.stats.avatars_within_radius = radius;
        // every frame, not only with the probes: the crash report's last state
        // and the grid's viewer statistics read these too
        self.stats.avatars = AvatarCounts {
            total: avatars.len(),
            full: 0,
            full_in_view: 0,
            impostors: imp_avatars.len(),
            impostors_in_view: imp_avatars.iter().filter(|a| a.in_view).count(),
            pictured: plan.capture.len(),
            silhouettes: 0,
            loading: 0,
        };
        // A newly full wearer may have used preview levels for the card.
        // Recheck the outfit at the next sync even if the camera is still.
        let mut promoted = FastSet::default();
        // Reuse the view test needed for the avatar counts.
        for &(_, i) in &avatars {
            let mut st = 0;
            if self.too_complex.contains(&i) {
                self.stats.avatars.silhouettes += 1;
                st |= avatar_state::TOO_COMPLEX;
            }
            if self.loading.blocks(i, self.hide_loading) {
                self.stats.avatars.loading += 1;
                st |= avatar_state::LOADING;
            }
            if avatar_ok[i] {
                self.stats.avatars.full += 1;
                st |= avatar_state::FULL;
                if self.gpu[i].body_in_view(view) {
                    self.stats.avatars.full_in_view += 1;
                    if st == avatar_state::FULL && self.lod_lighten && self.impostors.focus != Some(i) {
                        self.check_seen_worn_band(i, view.eye, view.second.as_ref());
                    }
                }
            }
            if self.gpu[i].cull_state != st {
                if self.geometry_pressure >= 2 && st & avatar_state::FULL != 0 && self.gpu[i].cull_state & avatar_state::FULL == 0 {
                    promoted.insert(i);
                }
                self.gpu[i].cull_state = st;
                renderer.cull.objects.set(i, self.gpu[i].cull_object(i, self.anchors.of(i)));
            }
        }
        if !promoted.is_empty() {
            for (idx, _) in self.list_index.with(list_index::AVATAR_PART) {
                if self.gpu[idx].owner_avatar.is_some_and(|i| promoted.contains(&i)) {
                    self.sets.dirty.insert(idx);
                }
            }
        }
        let reflections = self.reflections;
        let refl_dist = dd.min(128.0);

        // objects visited here: all of them on the CPU path; with the GPU
        // lists the special ones, the usage slice, the selection, the
        // pictured impostors and, in debug, all
        // (not under the steps of the memory pressure)
        let boost_textures = self.textures.boosts();
        let usage_phase = (self.frame % 30) as usize;
        // Objects whose faces were built since the last frame have the size
        // of their textures on screen noted now rather than at their turn,
        // up to 30 frames away: a new texture is then asked for at the rank
        // and for the range that size calls for, not blindly. So do those
        // that a turn of the camera or a zoom has just made larger.
        if self.textures.follow_growth {
            self.growth_watch.look(
                renderer.cull.objects.entries(),
                view,
                |avatar| self.gpu.get(avatar).map(ObjGpu::sphere),
                &mut self.fresh_usage,
            );
        }
        let mut fresh = std::mem::take(&mut self.fresh_usage);
        let usage_due = |i: usize| i % 30 == usage_phase || fresh.contains(&i);
        // (looked for in all of them, for the photo's lens alone)
        let lens_lamps: Vec<usize> = if self.lens_lights && gpu_mode && by_index {
            let lamp = |(i, g): (usize, &ObjGpu)| (!g.hud && g.is_lamp(self.lod_fade.old_faces(i))).then_some(i);
            self.gpu.iter().enumerate().filter_map(lamp).collect()
        } else {
            Vec::new()
        };
        let mut visit = std::mem::take(&mut self.visit_tmp);
        visit.clear();
        if gpu_mode {
            let debug = debug_alpha.is_some() || pass_view;
            let selection = &self.selection_wire;
            let captured = |g: &ObjGpu, i: usize| !plan.capture.is_empty() && g.avatar(i).is_some_and(|a| plan.capture.contains_key(&a));
            // the poser's hovered part: its avatar and what it wears
            let posed = |g: &ObjGpu, i: usize| {
                (self.poser_part.is_some() && g.avatar(i) == self.poser_part)
                    || self
                        .fit_clip
                        .as_ref()
                        .is_some_and(|(avatars, _)| g.avatar(i).is_some_and(|a| avatars.contains(&a)))
            };
            if by_index {
                let marked = selection
                    .keys()
                    .chain(self.selection_contours.keys())
                    .chain(self.selection_faces.keys())
                    .chain(self.pattern_faces.keys())
                    .chain(&self.photo_marks)
                    .chain(&self.give_marks.1)
                    .chain(&self.beacon_highlights)
                    .chain(&lens_lamps)
                    .copied();
                let inspect = !plan.capture.is_empty() || self.poser_part.is_some() || self.fit_clip.is_some();
                self.list_index.visits(
                    usage_phase,
                    fresh.iter().copied(),
                    marked,
                    debug,
                    inspect.then_some(|i: usize| self.gpu.get(i).is_some_and(|g| captured(g, i) || posed(g, i))),
                    &mut visit,
                );
            } else {
                for (i, g) in self.gpu.iter().enumerate() {
                    if g.faces.is_empty() || g.hud {
                        continue;
                    }
                    let usage = usage_due(i);
                    if usage
                        || g.special
                        || debug
                        || selection.contains_key(&i)
                        || self.selection_contours.contains_key(&i)
                        || self.has_picks(i)
                        || self.photo_marks.contains(&i)
                        || self.give_marks.1.contains(&i)
                        || self.beacon_highlights.contains(&i)
                        || (self.lens_lights && g.is_lamp(self.lod_fade.old_faces(i)))
                        || captured(g, i)
                        || posed(g, i)
                    {
                        visit.push((i, usage));
                    }
                }
            }
        } else {
            visit.extend((0..self.gpu.len()).map(|i| (i, usage_due(i))));
        }
        fresh.clear();
        self.fresh_usage = fresh;
        let full = !gpu_mode;
        // While the objects fade at the draw distance (edge_fade.rs), the
        // blended and glowing faces these lists hold go a little past it, as
        // the GPU's bins do: one leaving faster than its fade keeps its glass
        // and glow until the rest of it is gone (each face's fade, from the
        // GPU's culling, thins them out: what is gone costs a draw, no pixel)
        let listed_distance = if gpu_mode && self.edge_fade.on {
            dd + 2.0 * aurora_render::gpu_cull::edge_margin(dd)
        } else {
            dd
        };
        let ctx = CullCtx {
            view,
            draw_distance: listed_distance,
            shadow_distance: shadow_dist,
            reflection_distance: refl_dist,
            shadows,
            reflections,
            shelter: full,
        };

        // objects in parallel
        let blend_casts = aurora_render::shadow_cull::blend_casts();
        // the mirror the last frame drew (as the flexible prims): only then,
        // and only on its side, are the blended faces gathered for it
        let mirror_plane = self.mirror_plane;
        let selection_wire = &self.selection_wire;
        let selection_faces = &self.selection_faces;
        let pattern_faces = &self.pattern_faces;
        let selection_contours = &self.selection_contours;
        let photo_marks = &self.photo_marks;
        let poser_part = self.poser_part;
        let fit_clip = self.fit_clip.as_ref();
        let give_marks = &self.give_marks.1;
        // the water's plane while the camera is above it: the blended
        // faces under it are drawn before the water (blend_order::water_sides)
        // (above the waves at the camera, as the frame takes it, the
        // renderer's `camera_water_level` and object.wgsl water_clip: by the
        // still water, a camera in a trough under it drew them as from under
        // the water, and see-through plants on the sea floor showed over
        // the waves, the human, 2026-12-01)
        let water_settings = renderer.water_effects();
        let under_water_plane = self.water.height.filter(|h| {
            !self.studio_visible
                && view.eye.z
                    >= self.lists.water_ground.camera_level(
                        view.eye.truncate(),
                        self.water_clock,
                        water_settings,
                        &self.lists.water_sea,
                        *h,
                    )
        });
        // how far enhanced water's waves move its surface off the plane
        // (the highest crest the sea stacks), when they are drawn
        let wave_band = if self.water_effects.geometry.is_some() {
            self.lists.water_sea.wind[3].max(0.0) + 0.3
        } else {
            0.0
        };
        let face_sort = blend_order::face_sort_enabled();
        // Tests and secondary cameras may not supply the texture-importance
        // direction. The near plane faces into the same view frustum.
        let alpha_forward = view
            .forward
            .try_normalize()
            .unwrap_or_else(|| view.planes[4].truncate().normalize_or_zero());
        struct Local {
            water_exclusion: Vec<DrawCmd>,
            opaque: Vec<DrawCmd>,
            opaque2: Vec<DrawCmd>,
            mask: Vec<DrawCmd>,
            mask2: Vec<DrawCmd>,
            blend: Vec<blend_order::BlendEntry>,
            /// Blended faces under the water, drawn before it.
            blend_under: Vec<blend_order::BlendEntry>,
            glow: Vec<DrawCmd>,
            glow_alpha: Vec<DrawCmd>,
            lens_lights: Vec<DrawCmd>,
            /// Draws of the avatars pictured for their impostor: (capture slot, draw).
            impostor: Vec<(usize, DrawCmd)>,
            /// Their blended faces, with what orders them in the picture.
            impostor_blend: Vec<(usize, blend_order::BlendEntry)>,
            debug_red: Vec<DrawCmd>,
            select_root: Vec<DrawCmd>,
            select_child: Vec<DrawCmd>,
            select_outline_root: Vec<DrawCmd>,
            select_outline_child: Vec<DrawCmd>,
            select_outline_prims: OutlinePrims,
            select_faces: Vec<DrawCmd>,
            select_pattern: Vec<DrawCmd>,
            part_faces: Vec<DrawCmd>,
            fit_garment: Vec<DrawCmd>,
            fit_body: Vec<DrawCmd>,
            part_skinned: usize,
            debug_blue: Vec<DrawCmd>,
            debug_green: Vec<DrawCmd>,
            debug_yellow: Vec<DrawCmd>,
            casters: Vec<ShadowCaster>,
            shelter: Vec<ShadowCaster>,
            refl: Vec<ShadowCaster>,
            refl_blend: Vec<blend_order::BlendEntry>,
            probe: Vec<ShadowCaster>,
            probe_blend: Vec<ShadowCaster>,
            visible: usize,
            usage: Vec<(Uuid, f32, bool, FaceOwner)>,
        }
        let new_local = || Local {
            water_exclusion: Vec::new(),
            opaque: Vec::new(),
            opaque2: Vec::new(),
            mask: Vec::new(),
            mask2: Vec::new(),
            blend: Vec::new(),
            blend_under: Vec::new(),
            glow: Vec::new(),
            glow_alpha: Vec::new(),
            lens_lights: Vec::new(),
            impostor: Vec::new(),
            impostor_blend: Vec::new(),
            debug_red: Vec::new(),
            select_root: Vec::new(),
            select_child: Vec::new(),
            select_outline_root: Vec::new(),
            select_outline_child: Vec::new(),
            select_outline_prims: OutlinePrims::default(),
            select_faces: Vec::new(),
            select_pattern: Vec::new(),
            part_faces: Vec::new(),
            fit_garment: Vec::new(),
            fit_body: Vec::new(),
            part_skinned: 0,
            debug_blue: Vec::new(),
            debug_green: Vec::new(),
            debug_yellow: Vec::new(),
            casters: Vec::new(),
            shelter: Vec::new(),
            refl: Vec::new(),
            refl_blend: Vec::new(),
            probe: Vec::new(),
            probe_blend: Vec::new(),
            visible: 0,
            usage: Vec::new(),
        };
        let parts = frame_par::fold_mut(&visit, LISTS_GRAIN, new_local, |l: &mut Local, &(idx, usage)| {
            let Some(g) = self.gpu.get(idx) else {
                return;
            };
            if g.faces.is_empty() || g.hud {
                return;
            }
            let face_owner = match g.avatar(idx) {
                None => FaceOwner::Scenery,
                Some(i) if Some(i) == self.agent_idx => FaceOwner::Own,
                Some(_) => FaceOwner::Resident,
            };
            if g.hidden {
                // left out of the photo, not of the scene: its textures held
                // as out of view, so that memory pressure lowers them like
                // any other out of view instead of down to nothing, and the
                // entire scene comes back as it was rather than reloading
                // all at once with the video memory full (#1374)
                if usage {
                    let px = texture_importance::texture_pixels(view, g.center, g.radius, false);
                    for f in g.faces.iter().filter(|f| f.pass != Pass::Hidden) {
                        note_face_usage(&mut l.usage, f, px, false, face_owner);
                    }
                }
                return;
            }
            let own_first_person = self
                .first_person
                .filter(|_| self.agent_idx.is_some() && g.avatar(idx) == self.agent_idx);
            if own_first_person == Some(false) {
                return;
            }
            // The exact placement written to the GPU, including this frame's
            // moving/worn anchor, without visiting the world's parent chain,
            // with the geometry whose faces it places.
            let placed = || {
                let record = renderer.records.get(g.faces.first()?.record)?;
                let mut model = Mat4::from_cols_array_2d(&record.model);
                if let Some(anchor) = record.anchor() {
                    model = Mat4::from_cols_array_2d(self.palettes.get(anchor as usize)?) * model;
                }
                let GeomState::Ready(geom) = &self.geoms.get(&g.geom?)?.state else {
                    return None;
                };
                Some((model, geom))
            };
            // avatar limit: far avatars and everything they wear are drawn
            // as impostors; pictured ones give their draws to the picture
            let avatar = g.avatar(idx);
            if let Some(a) = avatar.filter(|a| !avatar_ok.get(*a).copied().unwrap_or(true)) {
                // (too complex: its silhouette alone, without what it wears)
                if !avatar_far.get(a).copied().unwrap_or(false) || g.owner_avatar.is_some_and(|a| self.too_complex.contains(&a)) {
                    return;
                }
                if let Some(&slot) = plan.capture.get(&a) {
                    // its blended faces as the scene files them (below), the
                    // picture's eye and direction for the camera's
                    // (`impostors::add_blend`)
                    let rig = g.rig_order.filter(|_| g.rigged);
                    let center = rig.and_then(|r| self.gpu.get(r.skeleton as usize)).map_or(g.center, |s| s.center);
                    let (eye, forward) = plan
                        .captures
                        .get(slot)
                        .map_or((center, Vec3::ZERO), |c| (c.eye, impostors::forward(c)));
                    let shared = !face_sort || g.rigged;
                    let face_depth = (!shared && !g.is_avatar && g.faces.iter().any(|f| f.pass == Pass::Blend))
                        .then(placed)
                        .flatten()
                        .map(|(model, geom)| (blend_order::FaceDepth::new(model, eye, forward), geom));
                    for f in &g.faces {
                        match f.pass {
                            Pass::Hidden => {}
                            Pass::Blend => l.impostor_blend.push((
                                slot,
                                blend_order::BlendEntry {
                                    distance: blend_order::filed_at(
                                        eye,
                                        forward,
                                        shared,
                                        (center - eye).length(),
                                        || {
                                            face_depth.as_ref().and_then(|(depth, geom)| {
                                                geom.pick_faces.get(f.te_index as usize)?.as_ref().map(|face| depth.of(face.bounds))
                                            })
                                        },
                                        g.center,
                                    ),
                                    cmd: f.cmd,
                                    glow: f.glow,
                                    double_sided: f.two_sided,
                                    rigged: g.rigged,
                                    object: idx as u32,
                                    face: f.te_index,
                                    rig,
                                },
                            )),
                            _ => l.impostor.push((slot, f.cmd)),
                        }
                    }
                }
                if usage {
                    // its textures as fine as the picture shows them: without
                    // a size they stay at their coarsest level, and an avatar
                    // that was never among the nearest is a blur of colors
                    let (sc, sr) = g.sphere();
                    let in_view = view.sphere_visible(sc, sr);
                    let px = view.pixel_size(g.center, g.radius).min(impostors::picture_pixels(g.radius));
                    for f in g.faces.iter().filter(|f| f.pass != Pass::Hidden) {
                        note_face_usage(&mut l.usage, f, px, in_view, face_owner);
                    }
                }
                return;
            }
            let Some(ObjVis {
                sphere: (sc, sr),
                in_view,
                casts,
                reflects,
                probes,
                shelters,
            }) = object_visibility(
                g,
                idx,
                &ctx,
                |a| avatar_ok.get(a).copied().unwrap_or(true),
                |a| self.too_complex.contains(&a),
                |a| self.loading.blocks(a, self.hide_loading),
            )
            else {
                return;
            };
            if in_view {
                l.visible += 1;
            }
            // texture usage and blend order on the object's own bounds: its
            // textures as the Legacy Viewer sizes them, finer near the camera
            // and in the middle of the view
            let px = usage.then(|| texture_importance::texture_pixels(view, g.center, g.radius, in_view && boost_textures));
            // a rigged mesh's blended faces take their place among those of
            // its skeleton, by the skeleton's distance (`blend_order`)
            let rig = g.rig_order.filter(|_| g.rigged);
            let blend_center = rig.and_then(|r| self.gpu.get(r.skeleton as usize)).map_or(g.center, |s| s.center);
            let blend_d = (blend_center - view.eye).length();
            // Rigged meshes retain their attachment order. For ordinary faces,
            // use the exact placement written to the GPU (`placed`).
            let face_place = ((face_sort || under_water_plane.is_some())
                && in_view
                && !g.rigged
                && !g.is_avatar
                && g.faces.iter().any(|f| f.pass == Pass::Blend))
            .then(placed)
            .flatten();
            let face_depth = face_place
                .filter(|_| face_sort)
                .map(|(model, geom)| (blend_order::FaceDepth::new(model, view.eye, alpha_forward), geom));
            // the side of the water each face lies on, from its own height
            // where its vertices are known (`water_sides_of`)
            let face_height = face_place
                .filter(|_| under_water_plane.is_some())
                .map(|(model, geom)| (blend_order::FaceHeight::new(model), geom));
            let face_in_view =
                |f: &FaceDraw| in_view && !(own_first_person == Some(true) && (g.first_person_hidden || f.first_person_hidden));
            if in_view && let Some(&root) = selection_contours.get(&idx) {
                let solid = if root {
                    &mut l.select_outline_root
                } else {
                    &mut l.select_outline_child
                };
                g.collect_outline(
                    self.anchors.of(idx),
                    root,
                    self.selection_occlusion,
                    solid,
                    &mut l.select_outline_prims,
                    g.faces.iter().filter(|f| face_in_view(f)).map(|f| f.cmd.with_bounds(sc, sr)),
                );
            }
            let visible_contour = photo_marks.contains(&idx) || give_marks.contains(&idx);
            let wire = selection_wire.get(&idx);
            // the old level of a change of level of detail glows too, as
            // its faces below: each level over the pixels its fade keeps
            // (object.wgsl `glow_amount`). Without it a lamp's glow dims
            // where the old level still covers the new one (lod_fade.rs)
            for f in self.lod_fade.old_faces(idx) {
                // (a lamp too, for the lens's discs; a blended face shows its new
                // level at once)
                if self.lens_lights && face_in_view(f) && f.pass != Pass::Blend && f.is_light(g) {
                    l.lens_lights.push(f.cmd.with_bounds(sc, sr));
                }
                if f.glow && face_in_view(f) && f.pass != Pass::Blend && f.pass != Pass::Hidden {
                    let cmd = f.cmd.with_bounds(sc, sr);
                    if f.glow_pool {
                        l.glow_alpha.push(cmd);
                    } else {
                        l.glow.push(cmd);
                    }
                }
            }
            for f in &g.faces {
                // object sphere for the GPU occlusion test
                let in_view = face_in_view(f);
                let cmd = f.cmd.with_bounds(sc, sr);
                let pass = f.pass;
                // blended faces glow in their sorted place; hidden faces do not glow
                if f.glow && in_view && pass != Pass::Blend && pass != Pass::Hidden {
                    if f.glow_pool {
                        l.glow_alpha.push(cmd);
                    } else {
                        l.glow.push(cmd);
                    }
                }
                if self.lens_lights && in_view && f.is_light(g) {
                    l.lens_lights.push(cmd);
                }
                // debug "Show transparency" (renderDebugAlpha): blended,
                // masked and invisible faces in red, material masks in blue;
                // rigged faces only when asked (Firestorm sShowDebugAlphaRigged)
                if in_view && self.beacon_highlights.contains(&idx) {
                    l.debug_red.push(cmd);
                } else if let Some(rigged_too) = debug_alpha.filter(|_| in_view)
                    && (rigged_too || !(g.rigged || g.is_avatar))
                {
                    let material = f.pbr_alpha.is_some() || f.legacy_alpha.is_some();
                    match pass {
                        Pass::Blend | Pass::Hidden => l.debug_red.push(cmd),
                        Pass::Mask | Pass::MaskTwoSided if material => l.debug_blue.push(cmd),
                        Pass::Mask | Pass::MaskTwoSided => l.debug_red.push(cmd),
                        _ => {}
                    }
                }
                if pass_view && in_view {
                    match pass {
                        Pass::Opaque | Pass::OpaqueTwoSided => l.debug_green.push(cmd),
                        Pass::Mask | Pass::MaskTwoSided => l.debug_blue.push(cmd),
                        Pass::Blend => l.debug_red.push(cmd),
                        Pass::Hidden => l.debug_yellow.push(cmd),
                    }
                }
                if in_view {
                    match wire {
                        Some(true) => l.select_root.push(cmd),
                        Some(false) => l.select_child.push(cmd),
                        None => {}
                    }
                    if (visible_contour && pass != Pass::Hidden) || face_pattern::has_face(selection_faces, idx, f.te_index) {
                        l.select_faces.push(cmd);
                    }
                    if face_pattern::has_face(pattern_faces, idx, f.te_index) {
                        l.select_pattern.push(cmd);
                    }
                    // the poser's hovered part: the subject's body and what it
                    // wears (the shader keeps the part's own skinned
                    // triangles; an unrigged worn object is coverage alone,
                    // so the halo does not cross it)
                    if poser_part.is_some() && avatar == poser_part && pass != Pass::Hidden {
                        l.part_faces.push(cmd);
                        l.part_skinned += usize::from(g.rigged || g.is_avatar);
                    }
                    // the Fit lab's map: the garment, and the bodies that
                    // wear it (the system body and the rigged meshes worn)
                    if let Some((avatars, garments)) = fit_clip
                        && pass != Pass::Hidden
                        && avatar.is_some_and(|a| avatars.contains(&a))
                    {
                        if garments.contains(&idx) {
                            l.fit_garment.push(cmd);
                        } else if g.rigged || g.is_avatar {
                            l.fit_body.push(cmd);
                        }
                    }
                }
                if pass == Pass::Hidden {
                    // LLVolumeGeometryManager excludes attachments and rigged
                    // meshes from PASS_INVISIBLE. No ordinary depth or shadow.
                    if full && in_view && f.water_exclusion() && avatar.is_none() && !g.rigged {
                        l.water_exclusion.push(cmd);
                    }
                    continue;
                }
                if full {
                    // LLPipeline::renderShadow includes alpha-blended faces,
                    // rigged (fur, hair) or not (glass, foliage), with an
                    // alpha-tested shadow (fs_shadow)
                    if casts && (pass != Pass::Blend || g.rigged || g.is_avatar || blend_casts) {
                        l.casters.push(ShadowCaster {
                            cmd,
                            center: sc,
                            radius: sr,
                            alpha: pass.record_flags() != 0,
                            two_sided: f.two_sided,
                        });
                    }
                    // the rain's shelter map: blended faces too (glass keeps
                    // the rain off as well as tiles)
                    if shelters {
                        l.shelter.push(ShadowCaster {
                            cmd,
                            center: sc,
                            radius: sr,
                            alpha: pass.record_flags() != 0,
                            two_sided: f.two_sided,
                        });
                    }
                    if matches!(pass, Pass::Opaque | Pass::OpaqueTwoSided | Pass::Mask | Pass::MaskTwoSided) {
                        let c = ShadowCaster {
                            cmd,
                            center: sc,
                            radius: sr,
                            alpha: false,
                            two_sided: f.two_sided,
                        };
                        if reflects {
                            l.refl.push(c);
                        }
                        if probes && avatar.is_none() && g.skeleton_owner.is_none() {
                            l.probe.push(c);
                        }
                    }
                    if probes && pass == Pass::Blend && blend_casts && avatar.is_none() && g.skeleton_owner.is_none() {
                        l.probe_blend.push(ShadowCaster {
                            cmd,
                            center: sc,
                            radius: sr,
                            alpha: true,
                            two_sided: f.two_sided,
                        });
                    }
                }
                // the mirror's blended faces, in view or not (the CPU lists
                // hold every blended face, GPU culling or not: `is_special`)
                if reflects && pass == Pass::Blend && mirror_plane.is_some_and(|(p, n)| n.dot(sc - p) > -sr) {
                    l.refl_blend.push(blend_order::BlendEntry {
                        distance: if g.rigged { blend_d } else { (sc - view.eye).length() },
                        cmd,
                        glow: false,
                        double_sided: f.two_sided,
                        rigged: g.rigged,
                        object: idx as u32,
                        face: f.te_index,
                        rig,
                    });
                }
                if let Some(px) = px {
                    // (out of view too: what memory pressure may not
                    // lower a texture under, see `note_usage_away`)
                    note_face_usage(&mut l.usage, f, px, in_view, face_owner);
                }
                if !in_view {
                    continue;
                }
                match pass {
                    Pass::Blend => {
                        let entry = blend_order::BlendEntry {
                            distance: blend_order::filed_at(
                                view.eye,
                                alpha_forward,
                                !face_sort || g.rigged,
                                blend_d,
                                || {
                                    face_depth.as_ref().and_then(|(depth, geom)| {
                                        geom.pick_faces.get(f.te_index as usize)?.as_ref().map(|face| depth.of(face.bounds))
                                    })
                                },
                                g.center,
                            ),
                            cmd,
                            glow: f.glow,
                            double_sided: f.two_sided,
                            rigged: g.rigged,
                            object: idx as u32,
                            face: f.te_index,
                            rig,
                        };
                        let height = face_height.as_ref().and_then(|(height, geom)| {
                            geom.pick_faces
                                .get(f.te_index as usize)?
                                .as_ref()
                                .map(|face| height.of(face.bounds))
                        });
                        // (within the waves' band, on both sides: each half is
                        // cut at the waves' surface itself, object.wgsl
                        // water_clip)
                        let (after, before) = blend_order::water_sides_of(
                            sc.z,
                            sr + wave_band,
                            height.map(|(z, half)| (z, half + wave_band)),
                            under_water_plane,
                        );
                        if before {
                            l.blend_under.push(entry);
                        }
                        if after {
                            l.blend.push(entry);
                        }
                    }
                    _ if !full => {}
                    Pass::Opaque => l.opaque.push(cmd),
                    Pass::OpaqueTwoSided => l.opaque2.push(cmd),
                    Pass::Mask => l.mask.push(cmd),
                    Pass::MaskTwoSided => l.mask2.push(cmd),
                    Pass::Hidden => {}
                }
            }
        });
        let mut parts = parts.into_iter();
        let mut result = parts.next().unwrap_or_else(new_local);
        let rest = parts.as_slice();
        // Grow the main vectors once before appending chunks in visit order.
        // Include the additional blended faces appended just after the join.
        let extra_blend = self.banlines.cmds.len() + self.portals.cmds.len() + self.spinning_cat.cmds.len();
        result.opaque.reserve_exact(rest.iter().map(|p| p.opaque.len()).sum());
        result.opaque2.reserve_exact(rest.iter().map(|p| p.opaque2.len()).sum());
        result.mask.reserve_exact(rest.iter().map(|p| p.mask.len()).sum());
        result.mask2.reserve_exact(rest.iter().map(|p| p.mask2.len()).sum());
        result
            .blend
            .reserve_exact(rest.iter().map(|p| p.blend.len()).sum::<usize>() + extra_blend);
        result.blend_under.reserve_exact(rest.iter().map(|p| p.blend_under.len()).sum());
        result.casters.reserve_exact(rest.iter().map(|p| p.casters.len()).sum());
        result.shelter.reserve_exact(rest.iter().map(|p| p.shelter.len()).sum());
        result.refl.reserve_exact(rest.iter().map(|p| p.refl.len()).sum());
        result.probe.reserve_exact(rest.iter().map(|p| p.probe.len()).sum());
        result.usage.reserve_exact(rest.iter().map(|p| p.usage.len()).sum());
        // Terrain has its own lists. Object casters start empty after DrawLists::clear.
        debug_assert!(self.lists.shadow_casters.is_empty() && self.lists.shelter_casters.is_empty());
        for mut b in parts {
            let a = &mut result;
            a.water_exclusion.append(&mut b.water_exclusion);
            a.opaque.append(&mut b.opaque);
            a.opaque2.append(&mut b.opaque2);
            a.mask.append(&mut b.mask);
            a.mask2.append(&mut b.mask2);
            a.blend.append(&mut b.blend);
            a.blend_under.append(&mut b.blend_under);
            a.glow.append(&mut b.glow);
            a.glow_alpha.append(&mut b.glow_alpha);
            a.lens_lights.append(&mut b.lens_lights);
            a.impostor.append(&mut b.impostor);
            a.impostor_blend.append(&mut b.impostor_blend);
            a.debug_red.append(&mut b.debug_red);
            a.debug_blue.append(&mut b.debug_blue);
            a.debug_green.append(&mut b.debug_green);
            a.debug_yellow.append(&mut b.debug_yellow);
            a.select_root.append(&mut b.select_root);
            a.select_child.append(&mut b.select_child);
            a.select_outline_root.append(&mut b.select_outline_root);
            a.select_outline_child.append(&mut b.select_outline_child);
            a.select_outline_prims.append(&mut b.select_outline_prims);
            a.select_faces.append(&mut b.select_faces);
            a.select_pattern.append(&mut b.select_pattern);
            a.part_faces.append(&mut b.part_faces);
            a.fit_garment.append(&mut b.fit_garment);
            a.fit_body.append(&mut b.fit_body);
            a.part_skinned += b.part_skinned;
            a.casters.append(&mut b.casters);
            a.shelter.append(&mut b.shelter);
            a.refl.append(&mut b.refl);
            a.refl_blend.append(&mut b.refl_blend);
            a.probe.append(&mut b.probe);
            a.probe_blend.append(&mut b.probe_blend);
            a.visible += b.visible;
            a.usage.append(&mut b.usage);
        }
        self.visit_tmp = visit;
        self.lists.opaque = result.opaque;
        let positions = avatars.iter().filter_map(|&(distance, idx)| {
            if self.loading.mode != 1 || distance >= dd || !self.loading.deferred.contains(&idx) {
                return None;
            }
            let g = &self.gpu[idx];
            (!g.hidden && !g.unseen && !g.parcel_hidden && !g.rlva_hidden && !g.first_person_hidden).then_some(g.center)
        });
        self.lists.water_exclusion = result.water_exclusion;
        self.lists.opaque_two_sided = result.opaque2;
        self.lists.mask = result.mask;
        self.lists.mask_two_sided = result.mask2;
        self.loading_logos.append(renderer, &mut self.lists, view, positions);
        self.blend_tmp = result.blend;
        self.blend_tmp.extend(
            [
                (self.banlines.cmds.as_slice(), false, false),
                (self.portals.cmds.as_slice(), true, true),
                (self.spinning_cat.cmds.as_slice(), true, true),
            ]
            .into_iter()
            .flat_map(|(cmds, glow, double_sided)| {
                cmds.iter().map(move |(point, c)| blend_order::BlendEntry {
                    distance: if face_sort {
                        (*point - view.eye).dot(alpha_forward)
                    } else {
                        view.eye.distance(*point)
                    },
                    cmd: *c,
                    glow,
                    double_sided,
                    rigged: false,
                    object: u32::MAX,
                    face: 0,
                    rig: None,
                })
            }),
        );
        self.lists.blend_depth = blend_order::sort(&mut self.blend_tmp, blend_order::rigged_apart());
        blend_order::set_order(&mut self.lists);
        if self.lists.blend_depth_mode == aurora_render::RiggedBlendDepth::Exact {
            blend_order::nearest_first(&mut self.blend_tmp, self.lists.blend_depth);
        }
        let runs = match self.lists.blend_depth_mode {
            aurora_render::RiggedBlendDepth::Layers => blend_order::each_object,
            aurora_render::RiggedBlendDepth::Split => blend_order::rig_objects,
            _ => blend_order::rig_runs,
        };
        runs(&self.blend_tmp, self.lists.blend_depth, &mut self.lists.blend_depth_runs);
        if self.lists.blend_depth_mode == aurora_render::RiggedBlendDepth::Layers {
            blend_order::quiet_runs(&self.blend_tmp, &self.lists.blend_depth_runs, &mut self.lists.blend_depth_quiet);
        } else {
            self.lists.blend_depth_quiet.clear();
        }
        self.lists.blend.extend(self.blend_tmp.iter().map(|e| e.cmd));
        // under the water: back to front, the rigged first
        // (LLDrawPoolAlpha::renderPostDeferred: forwardRender(true), then
        // forwardRender()), all writing depth and without glow
        let mut under = result.blend_under;
        blend_order::sort(&mut under, true);
        self.lists.blend_under_water.extend(under.iter().map(|e| e.cmd));
        self.lists.blend_under_double_sided.extend(under.iter().map(|e| e.double_sided));
        self.lists.blend_glow.extend(self.blend_tmp.iter().map(|e| e.glow));
        self.lists.blend_double_sided.extend(self.blend_tmp.iter().map(|e| e.double_sided));
        self.lists.shadow_casters = result.casters;
        self.lists.shelter_casters = result.shelter;
        self.lists.reflection = result.refl;
        // the rigged first, in the Legacy Viewer's order and writing depth as
        // LLDrawPoolAlpha::forwardRender(true); the rest the mirror sorts
        let mut refl_blend = result.refl_blend;
        self.lists.reflection_blend_rigged = blend_order::sort(&mut refl_blend, true);
        self.lists.reflection_blend = refl_blend.iter().map(|e| e.cmd).collect();
        self.lists.probe = result.probe;
        self.lists.probe_blend = result.probe_blend;
        self.lists.glow = result.glow;
        self.lists.select_faces = result.select_faces;
        self.lists.select_pattern = result.select_pattern;
        self.lists.part_faces = result.part_faces;
        self.lists.fit_garment = result.fit_garment;
        self.lists.fit_body = result.fit_body;
        self.poser_part_skinned = result.part_skinned > 0;
        self.lists.glow_alpha = result.glow_alpha;
        self.lists.lens_lights = result.lens_lights;
        for (slot, cmd) in result.impostor {
            if let Some(c) = plan.captures.get_mut(slot) {
                c.opaque.push(cmd);
            }
        }
        impostors::add_blend(&mut plan.captures, result.impostor_blend);
        self.lists.impostor_captures = std::mem::take(&mut plan.captures);
        self.lists.impostor_sprites = std::mem::take(&mut plan.sprites);
        self.lists.debug_red = result.debug_red;
        self.lists.debug_blue = result.debug_blue;
        self.lists.debug_green = result.debug_green;
        self.lists.debug_yellow = result.debug_yellow;
        self.lists.select_root = result.select_root;
        self.lists.select_child = result.select_child;
        self.lists.select_outline_root = result.select_outline_root;
        self.lists.select_outline_child = result.select_outline_child;
        self.lists.select_outline_prims = result.select_outline_prims;
        if gpu_mode {
            self.lists.gpu = Some(GpuCullView {
                first_person: self.agent_idx.and_then(|own| self.first_person.map(|show| (own as u32, show))),
                planes: view.planes,
                eye: view.eye,
                draw_distance: dd,
                edge: self.edge_fade.next(dd, Instant::now()),
                shadow_distance: shadow_dist,
                reflection_distance: refl_dist,
                pixel_scale: view.screen_height / view.tan_half_fov.max(1e-6),
                shadows,
                reflections,
            });
            // counted by the GPU, a frame or two late
            self.stats.visible_objects = renderer.cull.last.visible_objects as usize;
        } else {
            self.stats.visible_objects = result.visible;
        }

        // texture usage: a thirtieth of the objects each frame, wants
        // recomputed once all were seen
        for (id, px, in_view, owner) in result.usage {
            match (in_view, owner) {
                (false, _) => self.textures.note_usage_away(&id, px),
                (true, FaceOwner::Scenery) => self.textures.note_scenery_usage(&id, px),
                (true, FaceOwner::Own) => self.textures.note_usage(&id, px),
                (true, FaceOwner::Resident) => self.textures.note_remote_usage(&id, px),
            }
        }
        if usage_phase == 0 {
            // LLTerrainMaterials::boost: TERRAIN_DECODE_PRIORITY = 2048²,
            // for every material map too. A 512 px cap loses terrain relief.
            // BOOST_TERRAIN is under BOOST_HIGH: the maximum texture
            // resolution chosen in Preferences still caps it.
            let px = terrain_surface::DECODE_PIXELS.min(self.textures.max_resolution() as f32);
            for r in self.regions.values() {
                for id in &r.surface.texture_ids {
                    self.textures.note_usage_fixed(id, px);
                }
            }
        }
        self.textures.recompute_wants_in_turns(usage_phase == 0);
        self.stats.cull_ms = t0.elapsed().as_secs_f32() * 1000.0;
    }

    /// Add the points of the studio's bokeh lights to the lists of the frame
    /// (after `build_lists`).
    pub fn add_bokeh_lights(&mut self, renderer: &mut Renderer, view: &CullView, glows: &[crate::snapshot::placed_lights::cloud::Glow]) {
        self.bokeh_lights.append(renderer, &mut self.lists, view, glows, self.lens_lights);
    }

    /// While the 3D drawing is paused, in place of `build_lists`' texture
    /// pass: the wants computed again on the same thirtieth of the frames,
    /// from the sizes on screen as the last drawn frames noted them. Gaming
    /// mode and the window paused behind give the textures' memory back
    /// there (`Background::drops_all`), the budget's steps go on, and a
    /// plain pause keeps what it showed (`recompute_wants_frozen`).
    pub fn paused_texture_wants(&mut self) {
        if self.frame.is_multiple_of(30) {
            self.textures.recompute_wants_frozen();
        }
    }

    /// The workers finished something that no frame has taken.
    fn results_wait(&self) -> bool {
        !self.job_rx.is_empty() || self.textures.results_wait()
    }

    /// Per-frame streaming work.
    pub fn stream(&mut self, renderer: &mut Renderer, net: &NetClient, world: &World, texture_budget: u64, frame: std::time::Duration) {
        use crate::frame_profile::Part;
        let t = Instant::now();
        let va = world.viewer_asset_url();
        let va = va.as_deref();
        self.textures.set_agent(&world.agent_id);
        // Sample before submitting this frame's requests. A continuous
        // supply of short texture jobs otherwise hides spare time on small pools.
        let spare_before =
            self.lod_lighten && self.meshes.after_load && self.meshes.held() > 0 && self.jobs.idle_workers() > 1 && !self.results_wait();
        self.textures.update(&self.jobs, &net.fetcher, va);
        self.textures.expect_pages(renderer);
        let t = self.parts.lap(Part::TexUpdate, t);
        let rig = self.avatar_lib.rig.clone();
        self.meshes.repair = self.lod_repair;
        self.meshes.budgets = lod_error_budgets(self.lod_factor, self.screen_height);
        self.meshes.worn_budgets = worn_error_budgets(self.lod_factor, self.screen_height);
        self.meshes.update(&self.jobs, &net.fetcher, va, &rig);
        self.anims.update(&self.jobs, &net.fetcher, va, &rig);
        self.sounds.fetch(&self.jobs, &net.fetcher, va);
        self.materials.update(&self.jobs, &net.fetcher, va);
        self.settings.update(&self.jobs, &net.fetcher, va);
        // (what arrived is counted by note_material_changes)
        self.legacy_mats.update(net.runtime(), &net.caps_http());
        self.note_material_changes();
        // All the asset streamers get first use of the job pool.
        self.hold_generated_levels(Instant::now(), spare_before, || renderer.settings_applied());
        let t = self.parts.lap(Part::Assets, t);
        for (idx, kind) in self.hair_record_sync.drain(..) {
            let geom = self.gpu.get(idx).and_then(|g| match &self.geoms.get(&g.geom?)?.state {
                GeomState::Ready(geom) => Some(geom.as_ref()),
                _ => None,
            });
            if let Some(g) = self.gpu.get_mut(idx) {
                g.hair_kind = kind;
                Self::set_hair_records(&mut self.skin_binds, &rig, renderer, g, geom);
            }
        }
        let dirty = self.skin_binds.take_dirty();
        renderer.set_skin_binds(self.skin_binds.list(), &dirty);
        let t = self.parts.lap(Part::Skin, t);
        let pages_before = renderer.textures.page_create_ms();
        // What the workers finished meanwhile leaves with this frame.
        self.textures
            .take_finished(frame.mul_f32(0.03).min(std::time::Duration::from_millis(1)));
        renderer.prepare_uploads(true, self.uploads_starved());
        self.textures.upload(renderer, &self.jobs, textures::UploadBudget::for_frame(frame));
        self.parts.add(Part::Pages, renderer.textures.page_create_ms() - pages_before);
        let t = self.parts.lap(Part::Upload, t);
        self.textures.maintain(renderer, &self.jobs, texture_budget);
        self.textures.travel(renderer, &self.jobs);
        let t = self.parts.lap(Part::Maintain, t);
        if self.last_diag.elapsed() > std::time::Duration::from_secs(30) {
            self.last_diag = std::time::Instant::now();
            let (ready, fetching, failed) = self.meshes.counts();
            let t = &self.textures.stats;
            let (lm_ready, lm_wait, lm_unknown) = self.legacy_mats.counts();
            let (gm_ready, gm_wait, gm_missing) = self.materials.counts();
            let (binds_used, binds_len) = self.skin_binds.counts();
            let pages = renderer.textures.pages_made();
            log::info!(
                "streaming: {} objects, meshes {ready} ready / {fetching} downloading / {failed} failed, skin bindings {binds_used} used of {binds_len}, textures {}/{} ({} with work, {} downloading, {} failing, uploads {} staged / {} direct, pages {} by the page thread / {} by the main thread), legacy materials {lm_ready} ready / {lm_wait} pending / {lm_unknown} unknown, glTF materials {gm_ready} ready / {gm_wait} pending / {gm_missing} missing, viewer asset cap {}",
                world.objects.len(),
                t.loaded,
                t.total,
                t.listed,
                t.fetching,
                t.failing,
                t.uploads_staged,
                t.uploads_direct,
                pages.threaded,
                pages.inline,
                if va.is_some() { "ok" } else { "MISSING" }
            );
            // textures in use that never loaded (they show the placeholder)
            for (id, state) in self.textures.stuck(8) {
                log::info!("  texture {id} not loaded: {state}");
            }
        }
        self.parts.lap(Part::Diag, t);
    }
}

impl Scene {
    /// Diagnostic after a teleport: what our avatar is drawn with (object,
    /// palette, animations resolved).
    pub fn own_avatar_diag(&mut self, world: &World, eye: Vec3) -> String {
        let me = world.agent_id;
        let Some(idx) = world.objects.index_of_uuid(&me) else {
            return "no avatar object".into();
        };
        let obj = world
            .objects
            .get(idx)
            .map(|o| format!("local id {}, position {:.1?}, parent {}", o.key.local_id, o.position, o.parent_id))
            .unwrap_or_default();
        let g = self.gpu.get(idx);
        let center = g.map(|g| g.center).unwrap_or(Vec3::ZERO);
        let near = center.distance(eye) < self.draw_distance + 32.0;
        let anims = world.animations_of(&me).to_vec();
        let mut missing = Vec::new();
        for signal in &anims {
            if self.anims.get(&signal.id).is_none() {
                missing.push(signal.id.to_string());
            }
        }
        format!(
            "{obj}; drawn center {center:.1?} (avatar {}, {} faces), eye {eye:.1?}, posed {near}, palette {:?}, animations {} ({} not loaded {:?})",
            g.is_some_and(|g| g.is_avatar),
            g.map_or(0, |g| g.faces.len()),
            self.palette_slots.get(&me),
            anims.len(),
            missing.len(),
            missing
        )
    }

    /// What the avatars wear and play (`avatar summary`, AURORA_PROFILE):
    /// one walk over the objects, every 10 s.
    pub fn avatar_sample(&self) -> AvatarSample {
        self.textures.log_loading_sample(self.loading.mode, self.loading.deferred.len());
        let mut s = AvatarSample {
            geometry_wait: self.sets.pending.len() + self.sets.parked_len(),
            ..AvatarSample::default()
        };
        let drawn_in_full = |owner: usize| {
            self.gpu
                .get(owner)
                .is_some_and(|a| a.cull_state & avatar_state::FULL != 0 && a.cull_state & avatar_state::TOO_COMPLEX == 0)
        };
        s.focus_full = self
            .impostors
            .focus
            .is_some_and(|i| drawn_in_full(i) && !self.loading.blocks(i, self.hide_loading));
        for g in &self.gpu {
            s.prepared += usize::from(!g.faces.is_empty());
            let Some(owner) = g.owner_avatar.filter(|_| !g.hud && !g.is_avatar) else {
                continue;
            };
            if Some(owner) == self.impostors.focus
                && let Some(GeomKey::Mesh { id, .. }) = g.wanted_geom
            {
                let source = Some(GeomKey::Mesh {
                    id,
                    lod: 3,
                    alt: self.meshes.variant_wanted(&id, 3, 0),
                });
                s.focus_meshes += 1;
                s.focus_high_requested += usize::from(g.wanted_geom == source);
                s.focus_high_bound += usize::from(g.geom == source);
            }
            let triangles: u64 = g.faces.iter().map(|f| u64::from(f.cmd.index_count / 3)).sum();
            let full = drawn_in_full(owner);
            s.attachments += 1;
            if full {
                s.attachments_full += 1;
                s.worn_triangles_full += triangles;
            }
            if g.rigged {
                s.rigged += 1;
                s.rigged_triangles += triangles;
                if full {
                    s.rigged_triangles_full += triangles;
                }
            }
        }
        for &c in self.avatar_complexity.values() {
            s.complexity_total += u64::from(c);
            s.complexity_max = s.complexity_max.max(c);
        }
        s.complexity_known = self.avatar_complexity.len();
        for m in self.motions.values() {
            s.animations += m.motion_count();
            s.animations_max = s.animations_max.max(m.motion_count());
        }
        s
    }

    /// Shared by the pose pass and the next frame's first-pose budget. What
    /// the second camera saw last frame is posed too: past the main camera's
    /// range, it is still drawn there (`object_visibility`), and stood still.
    /// Any of its parts counts: they are drawn each for its own sphere, the
    /// root of an animated object out of the picture or not.
    fn can_pose_remote(&self, world: &World, owner: &Uuid, idx: usize, eye: Vec3) -> bool {
        let range = self.draw_distance + 32.0;
        let second = self.last_cull.as_ref().filter(|v| v.second.is_some());
        let seen = |v: &CullView, i: usize| {
            self.gpu.get(i).is_some_and(|g| {
                let (c, r) = g.sphere();
                second_within(v, c, r, range)
            })
        };
        let near = |g: &ObjGpu| {
            g.center.distance(eye) < range
                || second.is_some_and(|v| seen(v, idx) || animesh::members(&world.objects, idx).iter().any(|&i| seen(v, i)))
        };
        (!self.drawing_paused && self.gpu.get(idx).is_none_or(near)) || self.watched.contains(owner) || self.recorded(world, idx)
    }

    /// Evaluate skeleton poses of every palette owner near the camera; the
    /// sync of the same frame uploads their joint palettes
    /// (`update_anchors`). Only our avatar reports timed animation stops
    /// to the simulator (LLVOAvatarSelf::requestStopMotion).
    pub fn update_poses(&mut self, world: &mut World, eye: Vec3, now: Instant) -> Vec<Uuid> {
        self.loading.pose_eye = eye;
        let mut completed = Vec::new();
        // free palettes of owners that disappeared
        if self.last_palette_gc.elapsed().as_secs_f32() > 2.0 {
            self.last_palette_gc = now;
            let gone: Vec<Uuid> = self
                .palette_slots
                .keys()
                .filter(|id| {
                    world
                        .objects
                        .index_of_uuid(id)
                        .is_none_or(|i| Self::skeleton_owner(world, i).is_none_or(|p| p.0 != **id))
                })
                .copied()
                .collect();
            for id in gone {
                world.avatar_models.remove(&id);
                if let Some(slot) = self.palette_slots.remove(&id) {
                    self.palette_free.push(slot);
                }
            }
            // Revisit headers kept for faces that were still being drawn
            // during the last sweep, even if no new skeleton left.
            self.palette_retired = !self.palette_free.is_empty();
        }
        self.stats.posed = 0;
        self.foot_scope.support_frames = 0;
        self.stats.skeletons_rebuilt = 0;
        let n = self.palette_count as usize * anim::PALETTE_JOINTS;
        self.posed_now.clear();
        if n == 0 {
            // Sync can consume attachment changes before palettes return.
            for skeleton in self.skeletons.values_mut() {
                skeleton.recheck = true;
            }
            world.avatar_poses.clear();
            world.avatar_models.clear();
            return completed;
        }
        if self.palettes.len() != n {
            self.palettes.resize(n, Mat4::IDENTITY.to_cols_array_2d());
        }
        let rig = self.avatar_lib.rig.clone();
        // gather work: (slot, anims)
        let mut work = std::mem::take(&mut self.pose_work);
        let mut shape_dz: Vec<(Uuid, f32)> = Vec::new();
        let mut posed: Vec<(Uuid, usize)> = Vec::new();
        // Only a held impostor without a cached skeleton needs an
        // exception when retaining poses by the owners with a height.
        let mut held_without_shape = Vec::new();
        let every_frame = impostors::pose_every_frame();
        let mut owners = std::mem::take(&mut self.pose_owners);
        owners.extend(self.palette_slots.iter().map(|(k, v)| (*k, *v)));
        self.chest_decode_cache.drain();
        self.mark_changed_skeletons(world);
        for (owner, slot) in owners.drain(..) {
            let Some(idx) = world.objects.index_of_uuid(&owner) else {
                continue;
            };
            if Self::skeleton_owner(world, idx).is_none_or(|p| p.0 != owner) {
                continue;
            }
            // A loading logo needs neither a pose nor a motion
            // controller. This includes animated meshes worn by the avatar.
            let deferred =
                !self.loading.deferred.is_empty() && Self::wearer_avatar(world, idx).is_some_and(|(id, a)| self.loading.skips_pose(&id, a));
            // Our animation stops drive simulator state even when the camera
            // is looking elsewhere (in particular the pre-jump -> jump).
            // While the drawing is paused, the others wait as the far ones
            // do: their animations start and stop with the network's
            // messages, and they are posed from where these are once the
            // world is drawn again (Firestorm leaves an avatar it does not
            // draw, never ours, to a hidden update of its motions,
            // LLVOAvatar::updateCharacter).
            let paused = self.pause_all_skeletons
                || self.paused_skeletons.contains(&owner)
                || (owner == world.agent_id && self.ik_edit.active)
                || self.ik_edit_others.get(&owner).is_some_and(|edit| edit.active);
            if deferred || (owner != world.agent_id && !self.can_pose_remote(world, &owner, idx, eye)) {
                // a pause that starts or ends while it is not posed (an Inspect
                // window closed after the camera left it) takes effect now, so
                // that the time after the release is not counted as paused.
                // Aurora's own choice: its avatars out of range run on with the
                // clock, so a released one does too. Firestorm clears a pause
                // only in a normal update (LLCharacter::updateMotions), so its
                // avatar released while hidden goes on from the frozen pose
                // once drawn again.
                if let Some(motions) = self.motions.get_mut(&owner) {
                    // with the rate and playback mode of now, as the posed path below
                    motions.set_time_factor(
                        anim::effective_animation_speed(self.animation_speed, self.slow_motion_animations, owner == world.agent_id),
                        now,
                    );
                    motions.set_synchronized(self.synchronize_animations);
                    motions.set_paused(paused, now);
                }
                continue;
            }
            // where it looks (LLHUDEffectLookAt::update / calcTargetPosition)
            let (target, ahead) = world.look_at.gaze_of(owner, world.agent_id);
            let photo_look = world.look_at.photo.at(owner, world.agent_id).is_some();
            use crate::world::lookat::Gaze;
            // (mode, target): 0 follows the target (None: straight ahead),
            // 1 cleared: the head motion stops, the eyes keep their point,
            // 2 ahead: the head motion stops too, the eyes come back ahead
            let look = match crate::world::lookat::gaze(target, ahead) {
                Gaze::Unknown => Some((0, None)),
                Gaze::Ahead => Some((2, None)),
                Gaze::Cleared => Some((1, None)),
                Gaze::At(t) => match (self.look_target_pos(world, owner, &t, now), self.head_world(world, &owner, now)) {
                    (Some(tp), Some(head)) => {
                        let rot = Self::object_transform(world, idx, now, 0).map(|x| x.1).unwrap_or(Quat::IDENTITY);
                        let d = rot.inverse() * (tp - head);
                        d.is_finite().then_some((0, Some(d)))
                    }
                    _ => None,
                },
            };
            let control = world.objects.get(idx).is_some_and(|o| !o.is_avatar());
            let point = if owner == world.agent_id {
                Some(world.point_at.own.target)
            } else {
                world.point_at.remote.get(&owner).copied()
            };
            let point = point.filter(|t| t.kind != 0).and_then(|t| {
                let target = self.look_target_pos(world, owner, &t, now)?;
                let (root, rot, _) = Self::object_transform(world, idx, now, 0)?;
                let point = rot.inverse() * (target - root);
                point.is_finite().then_some(point)
            });
            let mut motions = self.motions.remove(&owner).unwrap_or_else(|| {
                if control {
                    Box::new(anim::Controller::for_control_avatar())
                } else {
                    Box::default()
                }
            });
            motions.control = control;
            motions.point = point;
            let model =
                Self::object_transform(world, idx, now, 0).map(|(p, q, _)| anchors::skeleton_model(world, &self.meshes, idx, p, q, 1.0));
            if let Some(model) = model {
                world.avatar_models.insert(owner, model);
            }
            motions.poser = self.poser.get(&owner).zip(model).map(|(pose, model)| (pose.clone(), model));
            motions.sitting = !control && world.objects.get(idx).is_some_and(|o| o.parent_id != 0);
            // (the import window's copy follows its player's own clock)
            let preview = if owner == world.agent_id && !self.ik_edit.active {
                world.animation_preview_clock
            } else {
                world.copy_clock(&owner)
            };
            let pose_now = preview.map_or(now, |(_, _, sample)| sample);
            motions.set_preview_clock(preview.map(|(id, start, _)| (Some(id), start)));
            motions.set_time_factor(
                anim::effective_animation_speed(self.animation_speed, self.slow_motion_animations, owner == world.agent_id),
                now,
            );
            motions.set_synchronized(self.synchronize_animations);
            // The static layer freezes the displayed pose, while normal motion
            // clocks keep running so Stop restores the current animation phase.
            motions.set_paused(paused, now);
            motions.ik.edit = if owner == world.agent_id {
                self.ik_edit.clone()
            } else {
                self.ik_edit_others.get(&owner).cloned().unwrap_or_default()
            };
            motions.ground = self.grounding_frame(world, idx, now);
            motions.legacy_ground = self.legacy_grounding_frame(world, idx, now);
            motions.aurora_feet = self.ground_avatar_feet;
            motions.look_over_animations = photo_look;
            motions.look_glance = if photo_look { world.look_at.photo.glance } else { 0.0 };
            // (LiveMesh's bend shows on the Fit lab's mannequins too)
            motions.preview_bend = if owner == world.agent_id || world.is_mannequin(&owner) {
                self.preview_bend
            } else {
                anim::PreviewBend::default()
            };
            // Dynamic ground sit shapes everyone's ground sits (with or
            // without Aurora feet); our automatic ground hover sends our own
            // sit's height.
            let dynamic = self.ground_sit_height;
            let server = owner == world.agent_id && world.hover_height_available() && world.hover_height.ground_automatic();
            motions.sit_height = (dynamic || server).then(|| crate::settings::ground_sit_limit(self.ground_sit_max_height));
            motions.sit_limbs = dynamic;
            motions.sit_server = server;
            motions.sit_experimental = dynamic && self.ground_sit_experimental_limbs;
            motions.sit_frame = if (server || dynamic) && motions.ground.is_none() {
                self.ground_sit_frame(world, idx, now)
            } else {
                None
            };
            match look {
                Some((1, _)) => motions.look_cleared = true,
                Some((2, _)) => {
                    motions.look_cleared = true;
                    motions.look = None;
                }
                Some((0, None)) => {
                    motions.look_cleared = false;
                    motions.look = None;
                }
                Some((_, Some(d))) => {
                    motions.look_cleared = false;
                    motions.look = Some(d);
                }
                Some(_) | None => {}
            }
            let anims = &mut self.anims;
            if motions.control {
                let playing = self.object_signals.entry(owner).or_default().update(world, idx);
                motions.sync(playing, now, |id| anims.get(id));
            } else {
                let mut playing;
                let signals = if owner == world.agent_id
                    && world.animation_preview_clock.is_none()
                    && let Some(preview) = self.movement_preview
                {
                    playing = world.animations_of(&owner).to_vec();
                    playing.push(preview);
                    playing.as_slice()
                } else {
                    world.animations_of(&owner)
                };
                let male = self.avatar_lib.shape_params.is_male(world.visual_params(&owner).unwrap_or(&[]));
                let stopped = motions.sync_avatar(signals, male, pose_now, |id| anims.get(id));
                if owner == world.agent_id {
                    completed.extend(stopped);
                }
            }
            // an impostor keeps its last pose until its picture is nearly
            // due (impostors.rs); its animations above still start and stop
            // on time
            if !every_frame
                && motions.poser.is_none()
                && !self.portals.planes.contains_key(&idx)
                && owner != world.agent_id
                && !self.watched.contains(&owner)
                && !self.recorded(world, idx)
                && world.avatar_poses.contains_key(&owner)
                && let Some(a) = self.far_avatars.get(&idx)
                && let Some(&at) = self.posed_at.get(&owner)
                && self.impostors.pose_can_wait(a, eye, at, now)
            {
                if let Some(s) = self.skeletons.get(&owner) {
                    let animated = if control || motions.sitting {
                        0.0
                    } else {
                        motions.body_size_dz(&rig, &s.base)
                    };
                    shape_dz.push((owner, s.shape_dz + animated));
                } else {
                    held_without_shape.push(owner);
                }
                self.motions.insert(owner, motions);
                continue;
            }
            let (base, dz) = match self.skeletons.get_mut(&owner).filter(|s| {
                !s.recheck
                    && !s.reindex
                    && !s.appendages.pending_mesh
                    && !s.hair.pending_mesh
                    && !self.chest_decode_cache.ready_to_refit(&s.hair_waiting)
                    && now.duration_since(s.at).as_secs_f32() < skeleton_max_age(&owner)
            }) {
                Some(s) if s.appearance_gen == world.appearance_generation(&owner) => (s.base.clone(), s.shape_dz),
                // Only the visual parameters move during an appearance
                // interpolation. mark_changed_skeletons already checked
                // both owners of each touched object and every new skin.
                // Keep the original deadline for the next full traversal.
                Some(s) if !control && s.members.first() == Some(&idx) && world.shape_tweens.shown(&owner).is_some() => {
                    let inputs = SkeletonInputs {
                        reuse_shape: false,
                        signature: s.signature,
                        at: s.at,
                        members: std::mem::take(&mut s.members),
                        bindings: std::mem::take(&mut s.bindings),
                        overrides: std::mem::take(&mut s.overrides),
                    };
                    self.rebuild_shape(world, owner, idx, world.appearance_generation(&owner), inputs, now)
                }
                _ => self.skeleton_of(world, owner, idx, now),
            };
            // A standing root follows the body measured at the last
            // animation change, animated leg joints included (#6044): a
            // feral AO that moves them stands as high in other viewers. A
            // seated root keeps the seat's offset (`skeleton_of`).
            let dz = if control || motions.sitting {
                dz
            } else {
                dz + motions.body_size_dz(&rig, &base)
            };
            shape_dz.push((owner, dz));
            for frame in [&mut motions.ground, &mut motions.legacy_ground].into_iter().flatten() {
                let previous = world.avatar_shape_dz.get(&owner).copied().unwrap_or(0.0);
                frame.to_world.w_axis.z += dz - previous;
                frame.sole_height = self.grounding_sole_height(world, owner);
            }
            let physics = self.physics_job(world, owner, idx, control, eye, now);
            self.foot_scope.support_frames += usize::from(motions.ground.is_some());
            work.push((slot as usize, motions, base, owner, pose_now, physics));
            posed.push((owner, slot as usize));
            self.posed_now.insert(idx);
        }
        self.pose_owners = owners;
        self.stats.posed = work.len();
        let grounded: Vec<usize> = work
            .iter()
            // a ground sit without foot placement casts from its own sit frame
            .filter(|w| w.1.support_frame().is_some())
            .filter_map(|w| world.objects.index_of_uuid(&w.3))
            .collect();
        self.update_foot_support(world, &grounded, now);
        // Keep the scene available for read-only support traces on pose workers.
        let mut pal = std::mem::take(&mut self.palettes);
        let mut chunks: Vec<Option<&mut [[[f32; 4]; 4]]>> = pal.chunks_mut(anim::PALETTE_JOINTS).map(Some).collect();
        let mut next = std::mem::take(&mut self.attachment_poses);
        if next.len() < work.len() {
            next.resize_with(work.len(), Vec::new);
        }
        let mut jobs: Vec<_> = work
            .iter_mut()
            .zip(&mut next)
            .filter_map(|(w, dst)| {
                dst.clear();
                chunks.get_mut(w.0).and_then(|c| c.take()).map(|c| (c, w, dst))
            })
            .collect();
        let neutral_owner = (self.neutral_pose_test == Some(true)).then_some(world.agent_id);
        let studio_pose = if world.avatar_studio {
            self.studio_pose
        } else {
            crate::avatar_studio::Pose::Animated
        };
        let studio_ground = world
            .avatar_models
            .get(&world.agent_id)
            .copied()
            .map(|model| (model, model.transform_point3(world.avatar_lib.pelvis).z + self.studio_floor_offset));
        let physics_rig = self.physics_rig.clone();
        // the animation editor's couple partner drawn where it moved them
        // (`World::couple_shift`), in their skeleton's space
        let couple_local = world.couple_partner.and_then(|id| {
            let model = *world.avatar_models.get(&id)?;
            let shift = world.couple_shift(id, model)?;
            Some((id, model.inverse() * shift * model))
        });
        let support_rays = hover::SupportRays::new(&self.pick, &self.gpu, self.anchors.members().len());
        frame_par::for_each_mut(
            &mut jobs,
            POSES_GRAIN,
            |(chunk, (_, motions, base, owner, pose_now, physics), dst)| {
                // (the anchors after the joints are the sync's)
                for m in chunk.iter_mut().take(anim::ANCHOR_BASE).skip(rig.len()) {
                    *m = Mat4::IDENTITY.to_cols_array_2d();
                }
                if let Some(soft) = chunk.get_mut(anim::AVATAR_SOFT_DEFORM) {
                    soft[3][3] = 0.0;
                }
                // (the ground-sit frame serves a ground sit when foot placement
                // has no frame; foot placement still needs `ground`)
                let frame = motions.support_frame();
                let native_frame = motions.legacy_ground;
                motions.evaluate_with_support(
                    &rig,
                    *pose_now,
                    Some(base),
                    chunk,
                    |point| frame.and_then(|frame| self.ground_surface(world, frame, point, now, &support_rays)),
                    |point| native_frame.and_then(|frame| self.legacy_ground_surface(world, frame, point)),
                );
                let mut ran_physics = false;
                if motions.poser.is_none()
                    && let (Some(job), Some(physics_rig)) = (physics.as_mut(), physics_rig.as_deref())
                {
                    let sd = job.params.soft_deform();
                    let need_body_contacts =
                        job.params.behaviors().iter().any(Option::is_some) || sd.breasts > 0.0 || sd.belly > 0.0 || sd.butt > 0.0;
                    let contacts = if job.update && job.mode == body_physics::Mode::Enhanced && need_body_contacts {
                        physics_rig
                            .enhanced()
                            .map(|erig| self.gather_soft_tissue_contacts(world, *owner, job.root, erig, &rig, base, chunk, now))
                            .unwrap_or_default()
                    } else {
                        Default::default()
                    };
                    let appendage_contacts = if job.update && job.mode == body_physics::Mode::Enhanced && job.appendages.has_any() {
                        physics_rig
                            .enhanced()
                            .map(|erig| {
                                let sim_probes = job.state.appendage_sim_probes();
                                self.gather_appendage_contacts(
                                    world,
                                    *owner,
                                    job.wearer_id,
                                    job.root,
                                    erig,
                                    chunk,
                                    &job.appendages,
                                    sim_probes,
                                    now,
                                )
                            })
                            .unwrap_or_default()
                    } else {
                        Default::default()
                    };
                    let hair_contacts = if job.update && job.mode == body_physics::Mode::Enhanced && job.hair.has_any() {
                        physics_rig
                            .enhanced()
                            .map(|erig| {
                                let sim_probes = job.state.hair_sim_probes();
                                self.gather_hair_contacts(
                                    world,
                                    *owner,
                                    job.wearer_id,
                                    job.root,
                                    erig,
                                    &rig,
                                    base,
                                    chunk,
                                    &job.hair,
                                    sim_probes,
                                    now,
                                )
                            })
                            .unwrap_or_default()
                    } else {
                        Default::default()
                    };
                    skin_binds::save_pelvic_pose(&rig, chunk);
                    job.run(physics_rig, &rig, base, now, chunk, contacts, &appendage_contacts, &hair_contacts);
                    ran_physics = true;
                }
                if neutral_owner == Some(*owner) {
                    let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
                    for (dst, matrix) in chunk.iter_mut().zip(neutral) {
                        *dst = matrix.to_cols_array_2d();
                    }
                    ran_physics = false;
                }
                if let Some((_, local)) = couple_local.filter(|(id, _)| id == owner) {
                    shift_display_pose(local, chunk);
                    shift_display_pose(local, &mut chunk[anim::AVATAR_PELVIC_POSE..anim::AVATAR_JEWELRY]);
                }
                if *owner == world.agent_id {
                    avatar_studio::write_inspection_pose(&rig, base, studio_pose, studio_ground, chunk);
                    if studio_pose != crate::avatar_studio::Pose::Animated {
                        ran_physics = false;
                    }
                    if world.avatar_studio {
                        let model = studio_ground.map(|(model, _)| model);
                        avatar_studio::lift_display_pose(model, self.studio_hover_height, chunk);
                        avatar_studio::lift_display_pose(
                            model,
                            self.studio_hover_height,
                            &mut chunk[anim::AVATAR_PELVIC_POSE..anim::AVATAR_JEWELRY],
                        );
                    }
                }
                if ran_physics && let (Some(job), Some(physics_rig)) = (physics.as_mut(), physics_rig.as_deref()) {
                    // Physics moves the fitted volumes before the local body is
                    // skinned. Hair and skin pressure use the same posed cage.
                    if *owner == world.agent_id {
                        let source = job.hair.body_cage.as_ref().filter(|_| job.update);
                        job.state.pose_body(physics_rig, source, chunk);
                    }
                    job.state.write_soft_deform(physics_rig, &rig, base, &job.params, chunk);
                    job.state
                        .write_hair_deform(physics_rig, &rig, base, &job.hair, job.skel_to_world, chunk);
                    if *owner == world.agent_id {
                        let h = anim::AVATAR_HAIR_PHYSICS;
                        job.hair.live_surface = None;
                        if job.update
                            && chunk[h][3][3] == aurora_render::AVATAR_HAIR_MARK
                            && chunk[h + 63][3][3] > 0.5
                            && chunk[h + 62][3][3] > 0.5
                            && let Some(cage) = job.state.posed_body()
                        {
                            let collar = job.hair.body_map.as_ref().map_or(&[][..], |map| map.collar.as_ref());
                            job.hair.live_surface = cage.hair_surface(chunk, collar);
                        }
                    }
                } else {
                    skin_binds::save_pelvic_pose(&rig, chunk);
                    hair_physics::HairPhysics::clear_palette(chunk);
                }
                // a moment of a strobe's recording: the pose as it was drawn
                if let Some(kept) = self.replay.as_ref().and_then(|replay| replay.skeleton(owner)) {
                    for (joint, kept) in chunk.iter_mut().take(anim::ANCHOR_BASE).zip(&kept.joints) {
                        *joint = *kept;
                    }
                }
                // After every correction, while this worker still has the
                // palette hot. Attachment points are in the default pose.
                dst.extend(
                    chunk
                        .iter_mut()
                        .take(rig.len())
                        .zip(&rig.default_world_inv)
                        .map(|(m, inv)| skin_binds::checked_pose(m) * *inv),
                );
            },
        );
        drop(jobs);
        drop(chunks);
        self.palettes = pal;
        for (slot, motions, _, owner, _, physics) in work.drain(..) {
            if owner == world.agent_id {
                world.ik_edit_base.clone_from(&motions.ik.edit_base);
                let h = slot * anim::PALETTE_JOINTS + anim::AVATAR_HAIR_PHYSICS;
                let live = physics
                    .as_ref()
                    .and_then(|job| job.hair.live_surface.as_ref())
                    .filter(|_| self.palettes[h][3][3] == aurora_render::AVATAR_HAIR_MARK);
                if let Some(skeleton) = self.skeletons.get_mut(&owner) {
                    skeleton.hair.live_surface = live.cloned();
                }
                if let Some(surface) = live {
                    self.palettes[h + 64][3][3] = self.skin_binds.write_live_surface(surface, &rig) as f32;
                }
            }
            self.motions.insert(owner, motions);
            if let Some(job) = physics {
                self.physics.insert(owner, job.state);
            }
        }
        self.pose_work = work;
        self.update_avatar_colliders(world, &posed, now);
        for (owner, _) in &posed {
            self.posed_at.insert(*owner, now);
        }
        let slots = &self.palette_slots;
        self.posed_at.retain(|id, _| slots.contains_key(id));
        self.motions.retain(|id, _| slots.contains_key(id));
        self.physics.retain(|id, _| slots.contains_key(id));
        self.hair_wind_exposure.retain(|id, _| slots.contains_key(id));
        self.skin_binds.retain_body_maps(|id| slots.contains_key(id));
        self.object_signals.retain(|id, _| slots.contains_key(id));
        // joint matrices for the attachments (rest -> posed, skeleton space)
        world.avatar_shape_dz.clear();
        world.avatar_shape_dz.extend(shape_dz);
        // Every newly posed owner has a height. Only a held impostor
        // without a cached skeleton can have a pose without one.
        world
            .avatar_poses
            .retain(|id, _| world.avatar_shape_dz.contains_key(id) || held_without_shape.contains(id));
        self.skeletons
            .retain(|id, _| world.avatar_poses.contains_key(id) || world.avatar_shape_dz.contains_key(id));
        if self.skeleton_member_of.len() > 4 * self.skeletons.values().map(|s| s.members.len()).sum::<usize>() + 1024 {
            let skeletons = &self.skeletons;
            self.skeleton_member_of.retain(|_, owner| skeletons.contains_key(owner));
        }
        // only the skeletons posed this frame are uploaded (the others
        // keep their last pose), by the sync: with the anchors of what they
        // wear, which need their owner's place in this frame
        self.posed_slots.clear();
        self.posed_slots.extend(posed.iter().map(|p| p.1));
        for ((owner, slot), matrices) in posed.into_iter().zip(&mut next) {
            if matrices.is_empty() && !rig.default_world_inv.is_empty() {
                continue;
            }
            if owner == world.agent_id {
                // the lift this stored pose carries, for the editors' `Frame`
                world.avatar_studio_lift = if world.avatar_studio { self.studio_hover_height } else { 0.0 };
            }
            let dst = world.avatar_poses.entry(owner).or_insert_with(|| {
                // The allocation frame may already have uploaded the rest
                // pose. Start motion history at the first evaluated pose.
                self.palette_fresh.push(slot);
                Vec::new()
            });
            std::mem::swap(dst, matrices);
        }
        // A group of impostors can wake together after many frames with
        // just one job. Size the spare buffers by the poses still resident,
        // including held ones, and release excess storage after departures.
        let residents = world.avatar_poses.len();
        if next.len() > residents * 2 + 16 {
            next.truncate(residents);
        }
        self.attachment_poses = next;
        completed
    }
}

/// An avatar's head as a lens sees it, in the world: mHead, the way the
/// face looks (the head's X axis) and the joints of its two eyes, left
/// then right (None on a skeleton without them).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub head: Vec3,
    pub forward: Vec3,
    pub eyes: Option<(Vec3, Vec3)>,
}

impl Scene {
    /// World position of an avatar's head as posed last frame.
    pub fn head_world(&self, world: &World, id: &Uuid, now: Instant) -> Option<Vec3> {
        if world.avatar_studio && *id == world.agent_id && self.studio_pose != crate::avatar_studio::Pose::Animated {
            return self.joint_world(world, id, "mHead", now);
        }
        let idx = world.objects.index_of_uuid(id)?;
        let (p, r, _) = Self::object_transform(world, idx, now, 0)?;
        Some(match self.motions.get(id).and_then(|c| c.head_pos()) {
            Some(h) => p + r * (h - world.avatar_lib.pelvis),
            None => p + r * Vec3::new(0.0, 0.0, 0.65),
        })
    }

    /// An avatar's head as a lens sees it (`Face`), as posed last frame.
    pub fn face_world(&self, world: &World, id: &Uuid, now: Instant) -> Option<Face> {
        let head = self.head_world(world, id, now)?;
        let idx = world.objects.index_of_uuid(id)?;
        let (p, r, _) = Self::object_transform(world, idx, now, 0)?;
        if world.avatar_studio && *id == world.agent_id && self.studio_pose != crate::avatar_studio::Pose::Animated {
            let eyes = self
                .joint_world(world, id, "mEyeLeft", now)
                .zip(self.joint_world(world, id, "mEyeRight", now));
            return Some(Face {
                head,
                forward: r * Vec3::X,
                eyes,
            });
        }
        let motion = self.motions.get(id);
        let eyes = motion.and_then(|c| c.eyes_each()).map(|(left, right)| {
            let place = |e: Vec3| p + r * (e - world.avatar_lib.pelvis);
            (place(left), place(right))
        });
        let forward = r * motion.and_then(|c| c.head_rot()).unwrap_or(Quat::IDENTITY) * Vec3::X;
        Some(Face { head, forward, eyes })
    }

    /// The point between an avatar's eyes, animated (`anim::Controller::eyes_pos`),
    /// else its head (`head_world`).
    pub fn eyes_world(&self, world: &World, id: &Uuid, now: Instant) -> Option<Vec3> {
        if world.avatar_studio && *id == world.agent_id && self.studio_pose != crate::avatar_studio::Pose::Animated {
            return self
                .joint_world(world, id, "mEyeLeft", now)
                .zip(self.joint_world(world, id, "mEyeRight", now))
                .map(|(left, right)| (left + right) * 0.5)
                .or_else(|| self.head_world(world, id, now));
        }
        let idx = world.objects.index_of_uuid(id)?;
        let (p, r, _) = Self::object_transform(world, idx, now, 0)?;
        match self.motions.get(id).and_then(|c| c.eyes_pos()) {
            Some(e) => Some(p + r * (e - world.avatar_lib.pelvis)),
            None => self.head_world(world, id, now),
        }
    }

    /// The animated left system eye relative to the avatar root, before its
    /// world transform: the mouselook camera's eye point
    /// (`anim::Controller::camera_eye_pos`, LLVOAvatar::mHeadOffset), never
    /// the Bento eyes of a mesh head, which the look-at line follows
    /// (`eyes_world`). Camera placement can then apply the hover-camera
    /// preference directly.
    pub fn eyes_offset(&self, world: &World, id: &Uuid) -> Option<Vec3> {
        Some(self.motions.get(id)?.camera_eye_pos()? - world.avatar_lib.pelvis)
    }

    /// The animated point between the eyes relative to the avatar root,
    /// before its world transform: the standing mouselook eye of "Attach the
    /// camera between the eyes" (`FrameInput::eye_midpoint`).
    pub fn eyes_midpoint_offset(&self, world: &World, id: &Uuid) -> Option<Vec3> {
        Some(self.motions.get(id)?.eyes_pos()? - world.avatar_lib.pelvis)
    }

    /// The head joint as last posed, relative to the avatar root (as
    /// `eyes_offset`).
    pub fn head_offset(&self, world: &World, id: &Uuid) -> Option<Vec3> {
        Some(self.motions.get(id)?.head_pos()? - world.avatar_lib.pelvis)
    }

    /// A posed skeleton joint's displacement from the avatar's own shaped
    /// rest pose, in avatar-local space: only what animation moves. The
    /// shape and the joint offsets of worn meshes are part of the rest pose,
    /// so a still avatar of any shape gives zero.
    pub fn joint_offset(&self, world: &World, id: &Uuid, name: &str) -> Option<Vec3> {
        let rig = &world.avatar_lib.rig;
        let joint = *rig.names.get(name)?;
        let skeleton = self.skeletons.get(id)?;
        let neutral = skeleton.neutral_joints.get_or_init(|| {
            let base = &skeleton.base;
            rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale)
                .iter()
                .map(|m| m.w_axis.truncate())
                .collect()
        });
        // An animation that keys the pelvis drops a mesh pelvis override:
        // the still reference follows the evaluation's rule.
        let still = match self.motions.get(id) {
            Some(controller) => controller.still_joint(rig, neutral, joint)?,
            None => *neutral.get(joint)?,
        };
        // A palette matrix maps the default rig's rest to the posed joint.
        let rest = rig.default_world_inv[joint].inverse().w_axis.truncate();
        let posed = world.avatar_poses.get(id)?.get(joint)?.transform_point3(rest);
        Some(posed - still)
    }

    /// Stable name tag above the avatar root, also used for click depth.
    /// Its height includes shape, mesh offsets and translation deformers;
    /// neither body/head rotations nor animation bobbing move the anchor.
    pub fn name_tag_anchor(&self, id: &Uuid, root: Vec3) -> Vec3 {
        let height = self.motions.get(id).and_then(|c| c.name_tag_height).map_or(1.05, |h| h + 0.2);
        root + Vec3::Z * height
    }

    /// Last rendered shape/pose, including mesh joint overrides, for framing.
    pub fn joint_world(&self, world: &World, id: &Uuid, name: &str, now: Instant) -> Option<Vec3> {
        let index = world.objects.index_of_uuid(id)?;
        let (position, rotation, _) = Self::object_transform(world, index, now, 0)?;
        let rig = &world.avatar_lib.rig;
        let joint = *rig.names.get(name)?;
        let rest = rig.default_world_inv[joint].inverse().w_axis.truncate();
        let posed = world
            .avatar_poses
            .get(id)
            .and_then(|pose| pose.get(joint))
            .map(|delta| delta.transform_point3(rest))
            .unwrap_or(rest);
        Some(position + rotation * (posed - world.avatar_lib.pelvis))
    }

    /// How a resident stands now, from their posed bones (shape, mesh
    /// overrides, hover and animation included); None out of the scene.
    pub fn stance(&self, world: &World, id: &Uuid, now: Instant) -> Option<Stance> {
        let at = |name| self.joint_world(world, id, name, now);
        Some(Stance::of(
            at("mPelvis")?,
            at("mChest")?,
            at("mNeck")?,
            at("mSkull")?,
            [at("mAnkleLeft")?, at("mAnkleRight")?],
        ))
    }

    pub fn preview_pose(&self, avatar: &Uuid) -> (Vec<Quat>, Vec<Vec3>) {
        self.motions.get(avatar).map(|motion| motion.preview_pose()).unwrap_or_default()
    }

    /// Where a look-at target is (LLHUDEffectLookAt::calcTargetPosition).
    pub fn look_target_pos(&self, world: &World, source: Uuid, t: &crate::world::lookat::Target, now: Instant) -> Option<Vec3> {
        use crate::world::lookat::{FREELOOK, MOUSELOOK};
        let off = t.offset.as_vec3();
        match t.object {
            Some(obj) => {
                let idx = world.objects.index_of_uuid(&obj)?;
                let o = world.objects.get(idx)?;
                let (p, r, hud) = Self::object_transform(world, idx, now, 0)?;
                if o.is_avatar() {
                    // Preserve the default for a self-target that carries no offset.
                    let off = if obj == source && off.length_squared() < 1e-4 {
                        crate::world::lookat::SELF_STARE.as_vec3()
                    } else {
                        off
                    };
                    // MOUSELOOK / FREELOOK: a world-space direction
                    let rot = if matches!(t.kind, MOUSELOOK | FREELOOK) {
                        Quat::IDENTITY
                    } else {
                        r
                    };
                    Some(self.head_world(world, &obj, now)? + rot * off)
                } else {
                    (!hud).then(|| p + r * off)
                }
            }
            None => {
                let (mx, my) = world.main_origin()?;
                Some(Vec3::new(
                    (t.offset.x - mx as f64) as f32,
                    (t.offset.y - my as f64) as f32,
                    t.offset.z as f32,
                ))
            }
        }
    }

    /// The cached rest skeleton of `owner`, as last built by `skeleton_of`.
    pub(crate) fn skeleton_base(&self, owner: &Uuid) -> Option<Arc<anim::SkeletonBase>> {
        self.skeletons.get(owner).map(|skeleton| skeleton.base.clone())
    }

    /// Rest skeleton of an avatar (or animesh) and the vertical offset of
    /// its pelvis from the object position:
    /// - the shape (visual parameters of its last appearance),
    /// - joint positions imposed by the rigged meshes it wears
    ///   (LLVOAvatar::addAttachmentOverridesForObject: the translation of each
    ///   alternate inverse bind matrix is the joint's local position; with
    ///   lock_scale_if_joint_position the joint keeps its default scale),
    /// - LLVOAvatar::updateRootPositionAndRotation: standing/ground-sit roots
    ///   use body size and shape hover. Adjustable hover is applied live by
    ///   object_transform_in, outside this cache (also while seated), and
    ///   the body change of animated joints by the pose loop
    ///   (`anim::Controller::body_size_dz`).
    ///
    /// Joint overrides never cross a control-avatar boundary. Rebuild when
    /// topology, skin metadata or appearance changes, including late assets.
    fn skeleton_of(&mut self, world: &World, owner: Uuid, owner_idx: usize, now: Instant) -> (Arc<anim::SkeletonBase>, f32) {
        let members = animesh::members(&world.objects, owner_idx);
        use std::hash::{Hash, Hasher};
        let mut signature = std::collections::hash_map::DefaultHasher::new();
        for &i in &members {
            if let Some(o) = world.objects.get(i) {
                (o.full_id, o.pcode, o.parent_id, o.extra.extended_mesh_flags).hash(&mut signature);
                let root = Self::attachment_root(world, i);
                let named_pelvic = root.is_some_and(|r| r.pelvic);
                if let Some(g) = self.gpu.get(i)
                    && !g.hud
                    && g.rigged
                    && g.skeleton_owner == Some(owner)
                    && g.named_pelvic != named_pelvic
                    && Self::wearer_avatar(world, i).is_some_and(|(id, _)| id == owner)
                {
                    self.attachment_rebind.push((i, o.full_id));
                }
                if let Some(s) = o.visual_volume().sculpt.filter(|s| s.is_mesh()) {
                    (root.and_then(|r| r.hair), named_pelvic).hash(&mut signature);
                    s.texture.hash(&mut signature);
                    if let Some(view) = self.meshes.view(&s.texture) {
                        view.bytes.held().hash(&mut signature);
                        if let Some(skin) = view.skin {
                            (Arc::as_ptr(&skin) as usize).hash(&mut signature);
                        }
                    }
                    if let Some(g) = self.gpu.get(i) {
                        let visible =
                            !g.hud && (g.faces.is_empty() || g.faces.iter().any(|f| f.pass != Pass::Hidden && !f.fully_transparent()));
                        let has_alpha = g.faces.iter().any(|f| matches!(f.pass, Pass::Blend | Pass::Mask));
                        let face_mask = if root.and_then(|r| r.hair) == Some(true) {
                            hair_hidden_faces(o, Some(g))
                        } else {
                            hidden_draw_faces(g)
                        };
                        let mesh = g
                            .geom
                            .and_then(|key| self.geom_ready(&key).map(|geom| (key, geom.joint_bounds.len())));
                        (visible, has_alpha, face_mask, mesh, hair_chest::body_faces(g)).hash(&mut signature);
                    }
                }
            }
        }
        let signature = signature.finish();
        self.note_skeleton_members(owner, &members);
        let generation = world.appearance_generation(&owner);
        // Keep the IDs of missing skins too. An object can arrive several
        // frames before its mesh header. Link order and duplicate copies
        // do not affect the priority of a joint override.
        let bindings = &mut self.skeleton_bindings;
        bindings.clear();
        bindings.extend(members.iter().filter_map(|&i| {
            let mesh = world.objects.get(i)?.visual_volume().sculpt.filter(|s| s.is_mesh())?;
            Some((mesh.texture, self.meshes.skin_revision(&mesh.texture)))
        }));
        bindings.sort_unstable();
        bindings.dedup();

        let mut verified = now;
        let mut overrides = joint_overrides::Resolved::default();
        let mut reuse_shape = false;
        let mut same_bindings = false;
        let bindings = if let Some(s) = self.skeletons.get_mut(&owner) {
            same_bindings = s.bindings == *bindings;
            if same_bindings {
                // Checking a shape edit early must not postpone the
                // periodic walk. On expiry renew only the verification.
                if now.duration_since(s.at).as_secs_f32() < skeleton_max_age(&owner) {
                    verified = s.at;
                }
                let (seated, values) = skeleton_shape(world, owner, owner_idx);
                reuse_shape = s.seated == seated && s.values == values;
                // An appearance update can reuse the same shape bytes. A reinserted
                // attachment can have the same mesh in a new object slot. Reuse
                // the rest pose separately from the slot-indexed wearable fits.
                if reuse_shape
                    && s.appearance_gen == generation
                    && s.members == members
                    && s.signature == Some(signature)
                    && !self.chest_decode_cache.ready_to_refit(&s.hair_waiting)
                {
                    s.at = verified;
                    s.recheck = false;
                    return (s.base.clone(), s.shape_dz);
                }
            }
            overrides = std::mem::take(&mut s.overrides);
            std::mem::replace(bindings, std::mem::take(&mut s.bindings))
        } else {
            std::mem::take(bindings)
        };
        if !same_bindings {
            let rig = &self.avatar_lib.rig;
            let mut candidates = joint_overrides::JointOverrides::new(rig);
            for &(mesh, _) in &bindings {
                if let Some(skin) = self.meshes.skin(&mesh) {
                    candidates.add(rig, mesh, skin);
                }
            }
            overrides.update(rig, &candidates);
        }
        let inputs = SkeletonInputs {
            reuse_shape,
            signature: Some(signature),
            at: verified,
            members,
            bindings,
            overrides,
        };
        self.rebuild_shape(world, owner, owner_idx, generation, inputs, now)
    }

    fn rebuild_shape(
        &mut self,
        world: &World,
        owner: Uuid,
        owner_idx: usize,
        generation: u64,
        inputs: SkeletonInputs,
        now: Instant,
    ) -> (Arc<anim::SkeletonBase>, f32) {
        let SkeletonInputs {
            reuse_shape,
            signature,
            at,
            members,
            bindings,
            overrides,
        } = inputs;
        let rig = self.avatar_lib.rig.clone();
        let (seated, values) = skeleton_shape(world, owner, owner_idx);
        let avatar = seated.is_some();
        let cached = self.skeletons.get_mut(&owner).filter(|_| reuse_shape);
        let mut physics = None;
        // One standard wearable supplies both solvers. Rebuild both views
        // when an appearance or editor preview changes, including a cached rig.
        let mut enhanced_params = None;
        let shape = if let Some(previous) = cached.as_deref().filter(|s| s.appearance_gen == generation) {
            physics = previous.physics.clone();
            enhanced_params = previous.enhanced_params.clone();
            None
        } else if avatar {
            let params = &self.avatar_lib.shape_params;
            let (s, effective) = params.shape_and_weights(values, &rig);
            if let Some(physics_rig) = &self.physics_rig {
                physics = body_physics::Params::from_lookup(physics_rig, effective, s.male).map(Arc::new);
                enhanced_params = physics.as_deref().map(|p| Arc::new(p.for_enhanced()));
            }
            Some(s)
        } else {
            None
        };
        let (base, shape_dz, neutral_root_height, neutral_body_height, pelvis_to_foot, hover, neutral_joints);
        if let Some(previous) = cached {
            base = previous.base.clone();
            shape_dz = previous.shape_dz;
            neutral_root_height = previous.neutral_root_height;
            neutral_body_height = previous.neutral_body_height;
            pelvis_to_foot = previous.pelvis_to_foot;
            hover = previous.neutral_shape_hover;
            neutral_joints = std::mem::take(&mut previous.neutral_joints);
        } else {
            self.stats.skeletons_rebuilt += 1;
            let (mut local_pos, mut scale);
            (local_pos, scale, hover) = match shape {
                Some(s) => (s.local_pos, s.scale, s.hover),
                None => (rig.local_pos.clone(), rig.scale.clone(), 0.0),
            };
            // Server baking derives the standing agent size from the wearables,
            // before local mesh joint overrides; it never sees those mesh assets.
            neutral_body_height = if avatar {
                shape::body_size(&rig, &local_pos, &scale).1
            } else {
                0.0
            };
            overrides.apply(&rig, &mut local_pos, &mut scale);
            (shape_dz, neutral_root_height, pelvis_to_foot) = if avatar {
                let (pelvis_to_foot, height) = shape::body_size(&rig, &local_pos, &scale);
                let standing = hover + overrides.pelvis_fixup - (0.5 * height - pelvis_to_foot);
                // Neutral geometry and the physical centre share one coordinate
                // frame, including arbitrary mesh pelvis translations. Seating
                // changes only the live rendered root, never this standing model.
                (
                    if seated == Some(true) { 0.0 } else { standing },
                    local_pos[rig.pelvis].z - standing,
                    pelvis_to_foot,
                )
            } else {
                (overrides.pelvis_fixup, 0.0, 0.0)
            };
            base = Arc::new(anim::SkeletonBase { local_pos, scale });
            neutral_joints = std::sync::OnceLock::new();
        }
        let appendages = if let Some(cached) = self
            .skeletons
            .get(&owner)
            .filter(|s| s.appearance_gen == generation && s.signature == signature && !s.appendages.pending_mesh)
            .map(|s| s.appendages)
        {
            cached
        } else {
            self.physics_rig
                .as_deref()
                .and_then(|pr| pr.enhanced())
                .and_then(|erig| erig.appendages.as_ref())
                .map(|arig| {
                    let mut entries: Vec<(Arc<aurora_assets::SkinInfo>, Option<Arc<GpuGeom>>)> = Vec::new();
                    for &i in &members {
                        let Some(o) = world.objects.get(i) else {
                            continue;
                        };
                        if !o.visual_volume().is_mesh() {
                            continue;
                        }
                        let g_opt = self.gpu.get(i);
                        if let Some(g) = g_opt
                            && (g.hud || (!g.faces.is_empty() && !g.faces.iter().any(|f| f.pass != Pass::Hidden && !f.fully_transparent())))
                        {
                            continue;
                        }
                        if let Some(mesh) = o.visual_volume().sculpt
                            && let Some(skin) = self.meshes.meta(&mesh.texture).and_then(|m| m.skin)
                        {
                            let geom = g_opt.and_then(|g| g.geom).and_then(|k| self.geom_ready(&k));
                            if !Self::named_pelvic(world, i)
                                && !geom
                                    .as_deref()
                                    .is_some_and(|g| skin_binds::pelvic_accessory(&rig, &skin, &g.joint_bounds))
                            {
                                entries.push((skin, geom));
                            }
                        }
                    }
                    appendage_physics::AppendageGeometry::measure(
                        arig,
                        &rig,
                        &base,
                        entries
                            .iter()
                            .map(|(skin, geom)| (skin.as_ref(), geom.as_deref().map(|g| g.joint_bounds.as_slice()))),
                    )
                })
                .unwrap_or_default()
        };
        let mut previous_hair = None;
        let (hair, hair_sig, hair_lods, hair_waiting) =
            if avatar && let Some(hrig) = self.physics_rig.as_deref().and_then(|pr| pr.enhanced()).and_then(|erig| erig.hair) {
                let system_part_hidden = |part_name: &str| {
                    self.avatar_lib.parts.iter().find(|p| p.name == part_name).is_none_or(|part| {
                        self.gpu
                            .get(owner_idx)
                            .is_some_and(|g| g.is_avatar && g.bom_mask & (1u64 << part.bake_te.min(63)) != 0)
                            || world.worn_bake_texture(owner_idx, part.bake_te) == Some(avatar::IMG_INVISIBLE)
                    })
                };
                let system_upper_hidden = system_part_hidden("upper");
                let system_lower_hidden = system_part_hidden("lower");
                use std::hash::{Hash, Hasher};
                let mut hair_hasher = std::collections::hash_map::DefaultHasher::new();
                (generation, system_upper_hidden, system_lower_hidden, owner == world.agent_id).hash(&mut hair_hasher);
                // Hash rest-pose transforms of hair/body joints so mesh joint overrides
                // still invalidate hair/body fitting without depending on unrelated wearables.
                for j in [
                    Some(hrig.pelvis),
                    Some(hrig.head),
                    hrig.skull,
                    hrig.pec_l,
                    hrig.pec_r,
                    hrig.elbow_l,
                    hrig.elbow_r,
                    hrig.wrist_l,
                    hrig.wrist_r,
                ]
                .into_iter()
                .chain(hrig.body_bones)
                .flatten()
                {
                    if let Some(p) = base.local_pos.get(j) {
                        p.to_array().map(f32::to_bits).hash(&mut hair_hasher);
                    }
                    if let Some(sc) = base.scale.get(j) {
                        sc.to_array().map(f32::to_bits).hash(&mut hair_hasher);
                    }
                }
                let mut needs_hair_rebuild = false;
                let mut cur_hair_lods: Vec<(usize, u8)> = Vec::new();
                // Use the same skin-only selection for cache invalidation, the
                // neutral surface and the local, per-frame triangle projection.
                let legacy_body = if system_upper_hidden || system_lower_hidden {
                    self.legacy_hair_body(world, &members)
                } else {
                    None
                };
                let mut chest_candidates = Vec::new();
                for &i in &members {
                    let Some(o) = world.objects.get(i) else {
                        continue;
                    };
                    if o.is_avatar() || !o.visual_volume().is_mesh() {
                        continue;
                    }
                    let g_opt = self.gpu.get(i);
                    if let Some(g) = g_opt
                        && (g.hud || (!g.faces.is_empty() && !g.faces.iter().any(|f| f.pass != Pass::Hidden && !f.fully_transparent())))
                    {
                        continue;
                    }
                    let mesh_id = o.visual_volume().sculpt.map(|m| m.texture);
                    let is_system_skin = g_opt.is_some_and(|g| g.faces.iter().any(|f| f.layer.and_then(|l| l.bake).is_some()));
                    let skin = mesh_id
                        .and_then(|id| self.meshes.meta(&id).and_then(|meta| meta.skin))
                        .filter(|s| !s.joint_names.is_empty());
                    let (named_hair, unrigged_to_head) = self.attachment_hair_context(world, i, None);
                    if Self::named_pelvic(world, i) {
                        needs_hair_rebuild |= g_opt.is_some_and(|g| g.hair_kind != hair_physics::HairKind::None);
                        continue;
                    }
                    if named_hair == Some(true) {
                        let hair_lod = g_opt.and_then(|g| g.geom).and_then(|k| {
                            self.geom_ready(&k).map(|_| match k {
                                GeomKey::Mesh { lod, .. } => lod,
                                _ => 0,
                            })
                        });
                        cur_hair_lods.push((i, hair_lod.unwrap_or(0)));
                        (
                            1u8,
                            i,
                            mesh_id,
                            skin.as_ref().map(|s| Arc::as_ptr(s) as usize),
                            g_opt.map(|g| g.hair_kind as u8),
                            is_system_skin,
                            hair_lod.is_some(),
                            hair_hidden_faces(o, g_opt),
                            unrigged_to_head.map(|m| m.to_cols_array().map(f32::to_bits)),
                        )
                            .hash(&mut hair_hasher);
                    } else {
                        if named_hair.is_none() {
                            let geom = g_opt.and_then(|g| g.geom).and_then(|k| self.geom_ready(&k));
                            if hair_physics::classify_hair_attachment(
                                true,
                                is_system_skin,
                                skin.as_deref(),
                                geom.as_deref().map(|g| g.joint_bounds.as_slice()),
                                unrigged_to_head.is_some(),
                            ) != hair_physics::HairKind::None
                            {
                                needs_hair_rebuild = true;
                            }
                        }
                        if g_opt.is_some_and(|g| g.hair_kind != hair_physics::HairKind::None) {
                            needs_hair_rebuild = true;
                        }
                        if let Some(mesh_id) = mesh_id
                            && let Some(g) = g_opt
                            && let Some(body_root) = Self::hair_body_root(world, i)
                            && let Some(hidden_faces) = hair_chest::body_mask(g, Some(body_root) == legacy_body)
                            && let Some(skin) = skin
                            && skin
                                .joint_names
                                .iter()
                                .any(|joint| hair_chest::is_body_collision_joint(joint.as_str()))
                        {
                            let finest_lod = self
                                .meshes
                                .view(&mesh_id)
                                .and_then(|view| self.chest_decode_cache.finest_lod(mesh_id, owner == world.agent_id, &view));
                            let geom = g.geom.and_then(|k| self.geom_ready(&k));
                            let fallback_ready = finest_lod.is_none() && geom.is_some();
                            (
                                2u8,
                                i,
                                mesh_id,
                                Arc::as_ptr(&skin) as usize,
                                finest_lod,
                                hidden_faces,
                                fallback_ready,
                            )
                                .hash(&mut hair_hasher);
                            chest_candidates.push((mesh_id, skin, geom, hidden_faces));
                        }
                    }
                }
                let hair_sig = hair_hasher.finish();
                let cached_hair = self.skeletons.get_mut(&owner).and_then(|s| {
                    if needs_hair_rebuild || s.appearance_gen != generation || s.hair.pending_mesh {
                        return None;
                    }
                    if s.hair_sig == hair_sig {
                        previous_hair = s.previous_hair.take();
                        return (hair_lods_cover(&s.hair_lods, &cur_hair_lods) && !self.chest_decode_cache.ready_to_refit(&s.hair_waiting))
                            .then(|| (s.hair.clone(), s.hair_lods.clone(), s.hair_waiting.clone()));
                    }
                    if owner != world.agent_id || !s.hair.has_any() || !s.hair_waiting.is_empty() {
                        return None;
                    }
                    // Two distance bands can alternate on successive redraws near
                    // a threshold. Keep one other complete fit for the wearer.
                    let hit = s.previous_hair.take().and_then(|f| f.restore(hair_sig, &cur_hair_lods));
                    previous_hair = Some(Box::new(PreviousHairFit {
                        signature: s.hair_sig,
                        lods: std::mem::take(&mut s.hair_lods),
                        hair: std::mem::take(&mut s.hair),
                    }));
                    hit.map(|fit| (fit.hair, fit.lods, Vec::new()))
                });
                if let Some((mut cached, prev_lods, waiting)) = cached_hair {
                    if let Some(map) = cached.body_map.as_deref()
                        && (cached.body_map_base.is_none() || self.skin_binds.body_map_base(&owner) != cached.body_map_base)
                    {
                        let packed = map.pack_skin_binds();
                        cached.body_map_base = Some(self.skin_binds.set_body_map(owner, &packed, &rig));
                    }
                    (cached, hair_sig, prev_lods, waiting)
                } else {
                    let mut hair_entries: Vec<(
                        hair_physics::HairKind,
                        Option<Arc<aurora_assets::SkinInfo>>,
                        Option<Arc<GpuGeom>>,
                        Option<Mat4>,
                        u64,
                    )> = Vec::new();
                    let mut any_streaming = false;
                    for &i in &members {
                        let Some(o) = world.objects.get(i) else {
                            continue;
                        };
                        if o.is_avatar() || !o.visual_volume().is_mesh() {
                            continue;
                        }
                        let g_opt = self.gpu.get(i);
                        if let Some(g) = g_opt
                            && (g.hud || (!g.faces.is_empty() && !g.faces.iter().any(|f| f.pass != Pass::Hidden && !f.fully_transparent())))
                        {
                            continue;
                        }
                        let is_system_skin = g_opt.is_some_and(|g| g.faces.iter().any(|f| f.layer.and_then(|l| l.bake).is_some()));
                        let mesh_id = o.visual_volume().sculpt.map(|m| m.texture);
                        let skin = mesh_id
                            .and_then(|id| self.meshes.meta(&id).and_then(|meta| meta.skin))
                            .filter(|s| !s.joint_names.is_empty());
                        let geom = g_opt.and_then(|g| g.geom).and_then(|k| self.geom_ready(&k));
                        let (named_hair, unrigged_to_head) = self.attachment_hair_context(world, i, None);
                        if Self::named_pelvic(world, i) {
                            if g_opt.is_some_and(|g| g.hair_kind != hair_physics::HairKind::None) {
                                self.hair_record_sync.push((i, hair_physics::HairKind::None));
                            }
                            continue;
                        }
                        let candidate = hair_physics::classify_hair_attachment(
                            true,
                            is_system_skin,
                            skin.as_deref(),
                            geom.as_deref().map(|g| g.joint_bounds.as_slice()),
                            unrigged_to_head.is_some(),
                        );
                        if named_hair == Some(true) && geom.is_none() {
                            any_streaming = true;
                        }
                        let kind = if named_hair == Some(true) {
                            candidate
                        } else {
                            hair_physics::HairKind::None
                        };
                        if g_opt.is_some_and(|g| g.hair_kind != kind) {
                            self.hair_record_sync.push((i, kind));
                        }
                        if kind != hair_physics::HairKind::None {
                            let hidden = hair_hidden_faces(o, g_opt);
                            if !geom.as_ref().is_some_and(|g| hair_physics::all_hair_hidden(&g.pick_faces, hidden)) {
                                hair_entries.push((kind, skin, geom, unrigged_to_head, hidden));
                            }
                        }
                        if named_hair.is_none() && candidate != hair_physics::HairKind::None {
                            self.queue_hair_name(world, i, now);
                        }
                    }
                    let mut measured = hair_physics::HairGeometry::measure(
                        &hrig,
                        &rig,
                        &base,
                        hair_entries
                            .iter()
                            .map(|(kind, skin, geom, to_h, hidden)| hair_physics::HairMeshInput {
                                kind: *kind,
                                skin: skin.as_deref(),
                                joint_bounds: geom.as_deref().map(|g| g.joint_bounds.as_slice()),
                                pick_faces: geom.as_deref().map(|g| g.pick_faces.as_slice()),
                                unrigged_to_head: *to_h,
                                hidden_faces: *hidden,
                            }),
                    );
                    let mut waiting_for = Vec::new();
                    if measured.has_any() || (owner == world.agent_id && !chest_candidates.is_empty()) {
                        let mut chest_meshes: Vec<(
                            Arc<aurora_assets::SkinInfo>,
                            Option<Arc<GpuGeom>>,
                            Option<Arc<hair_chest::SampledChestMesh>>,
                            u64,
                        )> = Vec::with_capacity(chest_candidates.len());
                        for (mesh_id, skin, geom, hidden_faces) in chest_candidates {
                            let mut sampled = None;
                            let mut waiting = false;
                            if let Some(view) = self.meshes.view(&mesh_id)
                                && let Some(lod) = self.chest_decode_cache.finest_lod(mesh_id, owner == world.agent_id, &view)
                            {
                                let (cached, w) =
                                    self.chest_decode_cache
                                        .get_or_spawn(mesh_id, lod, owner == world.agent_id, view, &self.jobs);
                                sampled = cached;
                                waiting = w;
                                if waiting {
                                    waiting_for.push((mesh_id, lod, owner == world.agent_id));
                                }
                            }
                            if geom.is_some() || sampled.is_some() {
                                chest_meshes.push((skin, geom, sampled, hidden_faces));
                            } else if !waiting {
                                any_streaming = true;
                            }
                        }
                        let sys_params = world.visual_params(&owner).unwrap_or(&[]);
                        let system_upper = (!system_upper_hidden).then(|| (self.avatar_lib.as_ref(), sys_params));
                        let system_lower = (!system_lower_hidden).then(|| (self.avatar_lib.as_ref(), sys_params));
                        if measured.has_any() && (!chest_meshes.is_empty() || system_upper.is_some() || system_lower.is_some()) {
                            let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
                            let fit = hair_chest::fit_body_surfaces(
                                &hrig,
                                &rig,
                                &neutral,
                                chest_meshes.iter().map(|(skin, geo, sampled, hidden)| hair_chest::ChestMeshInput {
                                    skin: skin.as_ref(),
                                    // Joint bounds span all faces, including any
                                    // strap that shares a draw mesh with skin.
                                    bounds: geo
                                        .as_deref()
                                        .filter(|g| g.pick_faces.len() == hidden.count_zeros() as usize)
                                        .map_or(&[], |g| g.joint_bounds.as_slice()),
                                    faces: None,
                                    sampled: sampled.as_deref(),
                                    hidden_faces: *hidden,
                                }),
                                system_upper,
                                system_lower,
                            );
                            measured.pec_fit = fit.pecs;
                            measured.wall_fit = fit.wall;
                            measured.limb_fit = fit.limbs;
                            if let Some(map) = fit.body_map {
                                let packed = map.pack_skin_binds();
                                measured.body_map_base = Some(self.skin_binds.set_body_map(owner, &packed, &rig));
                                measured.body_map = Some(map);
                            }
                        }
                        if owner == world.agent_id && !chest_meshes.is_empty() {
                            measured.body_cage = body_proxy::BodyCage::collect(
                                &rig,
                                chest_meshes.iter().filter_map(|(skin, geom, decoded, hidden)| {
                                    if geom
                                        .as_deref()
                                        .is_some_and(|g| skin_binds::pelvic_accessory(&rig, skin, &g.joint_bounds))
                                    {
                                        return None;
                                    }
                                    Some((skin.as_ref(), decoded.as_deref()?, *hidden))
                                }),
                            );
                        }
                    }
                    if any_streaming {
                        measured.pending_mesh = true;
                    }
                    if owner == world.agent_id {
                        log::info!(
                            "hair physics: {} mesh(es), active_mask={:#08b}, max_len={:.2} m, body_map={}, pending={}",
                            hair_entries.len(),
                            measured.active_mask,
                            measured.max_length,
                            measured.body_map.is_some(),
                            measured.pending_mesh
                        );
                    }
                    (measured, hair_sig, cur_hair_lods, waiting_for)
                }
            } else {
                (hair_physics::HairGeometry::default(), 0, Vec::new(), Vec::new())
            };
        // The scheduled skeleton refresh may coincide with a zoom. Keep
        // the size from the previous view, even across a shape tween.
        let (worn_band, mut saved) = self
            .skeletons
            .get_mut(&owner)
            .map(|s| (s.worn_band, std::mem::take(&mut s.values)))
            .unwrap_or_default();
        values.clone_into(&mut saved);
        self.skeletons.insert(
            owner,
            AvatarSkeleton {
                signature,
                at,
                appearance_gen: generation,
                seated,
                values: saved,
                bindings,
                overrides,
                recheck: false,
                reindex: false,
                base: base.clone(),
                shape_dz,
                neutral_root_height,
                neutral_body_height,
                pelvis_to_foot,
                neutral_shape_hover: hover,
                neutral_joints,
                worn_band,
                members,
                physics,
                enhanced_params,
                appendages,
                hair,
                hair_sig,
                hair_lods,
                hair_waiting,
                previous_hair,
            },
        );
        (base, shape_dz)
    }

    /// Names are required for activation, so resolve unknown eligible roots in
    /// small batches using the same full-properties request as Inspect.
    pub(crate) fn take_hair_name_requests(&mut self, world: &World, now: Instant) -> HashMap<aurora_net::RegionHandle, Vec<u32>> {
        let mut batches = HashMap::new();
        if self.hair_name_requests.is_empty() || now < self.next_hair_name_batch {
            return batches;
        }
        self.next_hair_name_batch = now + std::time::Duration::from_secs(1);
        let mut ready = Vec::new();
        self.hair_name_requests.retain(|id, retry| {
            let Some(AttachmentRoot {
                object: root, hair: None, ..
            }) = world.objects.index_of_uuid(id).and_then(|idx| Self::attachment_root(world, idx))
            else {
                return false;
            };
            if &root.full_id != id || root.is_client_preview() {
                return false;
            }
            if now >= *retry {
                ready.push((*retry, *id, root.key));
            }
            true
        });
        ready.sort_unstable_by_key(|&(retry, id, _)| (retry, id));
        for (_, id, key) in ready.into_iter().take(4) {
            batches.entry(key.region).or_insert_with(Vec::new).push(key.local_id);
            self.hair_name_requests.insert(id, now + std::time::Duration::from_secs(30));
        }
        batches
    }

    fn queue_hair_name(&mut self, world: &World, idx: usize, now: Instant) {
        if let Some(AttachmentRoot {
            object: root, hair: None, ..
        }) = Self::attachment_root(world, idx)
            && !root.is_client_preview()
        {
            self.hair_name_requests.entry(root.full_id).or_insert(now);
        }
    }

    pub(crate) fn on_hair_object_properties(&mut self, world: &mut World, properties: &[aurora_net::build::ObjectProps]) {
        for property in properties {
            // A missing name on a lightweight reply does not settle the full request.
            if !property.full && property.name.trim().is_empty() {
                continue;
            }
            let Some(idx) = world.objects.index_of_uuid(&property.object_id) else {
                continue;
            };
            let Some(AttachmentRoot {
                idx: root_idx,
                object: root,
                ..
            }) = Self::attachment_root(world, idx)
            else {
                continue;
            };
            if root_idx != idx {
                continue;
            }
            let named = Some(crate::world::objects::is_hair_attachment_name(&property.name));
            self.hair_name_requests.remove(&property.object_id);
            let pelvic = crate::world::objects::is_pelvic_attachment_name(&property.name);
            if root.named_hair == named && root.named_pelvic == pelvic {
                continue;
            }
            if let Some(root) = world.objects.get_mut_untracked(idx) {
                root.named_hair = named;
                root.named_pelvic = pelvic;
            }
            if let Some((wearer, _)) = Self::wearer_avatar(world, idx)
                && let Some(cache) = self.skeletons.get_mut(&wearer)
            {
                // Pose updates can already have consumed the object's scene-change flags.
                cache.hair.pending_mesh = true;
            }
        }
    }

    fn named_pelvic(world: &World, idx: usize) -> bool {
        Self::attachment_root(world, idx).is_some_and(|root| root.pelvic)
    }

    fn attachment_root(world: &World, idx: usize) -> Option<AttachmentRoot<'_>> {
        let root_idx = world.objects.linkset_root(idx);
        let root = world.objects.get(root_idx)?;
        let wearer = world.objects.get(world.objects.parent_of(root)?)?;
        if !wearer.is_avatar() {
            return None;
        }
        // The inventory item is the name the wearer sees. Peers can use the object's
        // properties once the simulator has supplied them; an unknown name stays off.
        let inventory_name = (wearer.full_id == world.agent_id)
            .then(|| root.attachment_item_id())
            .flatten()
            .and_then(|id| world.inventory.items.get(&id))
            .map(|item| item.name.as_str());
        let pelvic = root.named_pelvic || inventory_name.is_some_and(crate::world::objects::is_pelvic_attachment_name);
        let hair = inventory_name
            .map(crate::world::objects::is_hair_attachment_name)
            .or(root.named_hair);
        Some(AttachmentRoot {
            idx: root_idx,
            object: root,
            hair,
            pelvic,
        })
    }

    fn hair_body_root(world: &World, idx: usize) -> Option<usize> {
        let root = Self::attachment_root(world, idx)?;
        (root.hair != Some(true) && !root.pelvic).then_some(root.idx)
    }

    fn attachment_hair_context(&self, world: &World, idx: usize, anchor_model: Option<Mat4>) -> (Option<bool>, Option<Mat4>) {
        let Some(AttachmentRoot {
            idx: root_idx,
            object: cur,
            hair: named,
            ..
        }) = Self::attachment_root(world, idx)
        else {
            return (Some(false), None);
        };
        let Some(o) = world.objects.get(idx) else {
            return (Some(false), None);
        };
        let point = cur.attachment_point();
        let head_joint = self.avatar_lib.rig.names.get("mHead").copied();
        let to_head = if let Some(ap) = self.avatar_lib.attach_points.get(&point)
            && !ap.hud
            && head_joint.is_some()
            && ap.joint == head_joint
        {
            let head_ap = Mat4::from_rotation_translation(ap.rotation, ap.local_position);
            let local_m = anchor_model.unwrap_or_else(|| {
                let root_m = Mat4::from_rotation_translation(cur.rotation, draw_limits::attachment_offset(cur.position));
                if root_idx == idx {
                    root_m * Mat4::from_scale(o.scale)
                } else {
                    root_m * Mat4::from_scale_rotation_translation(o.scale, o.rotation, o.position)
                }
            });
            Some(head_ap * local_m)
        } else {
            None
        };
        (named, to_head)
    }

    /// The weights of the body physics' driven parameters of an avatar at
    /// its last pose (the system body's live morphs, live_morphs.rs).
    fn physics_driven(&self, id: &Uuid, out: &mut Vec<(i32, f32)>) {
        out.clear();
        if let Some(state) = self.physics.get(id)
            && let (Some(params), Some(rig)) = (
                self.skeletons.get(id).and_then(|s| s.params_for(state.is_enhanced())),
                self.physics_rig.as_deref(),
            )
        {
            state.driven_weights(rig, params, out);
        }
    }

    /// Collision volume offsets of an avatar's body physics at its last pose
    /// (demo log).
    pub fn body_physics_offsets(&self, id: &Uuid) -> Vec<(usize, Vec3)> {
        let mut out = Vec::new();
        if let Some(state) = self.physics.get(id)
            && let (Some(params), Some(rig)) = (
                self.skeletons.get(id).and_then(|s| s.params_for(state.is_enhanced())),
                self.physics_rig.as_deref(),
            )
        {
            state.offsets(rig, params, &mut out);
        }
        out
    }

    fn physics_mode(&self, world: &World, scope_id: Uuid) -> Option<body_physics::Mode> {
        let own = scope_id == world.agent_id;
        let friend = !own && world.social.friends.iter().any(|f| f.id == scope_id);
        let exception = world.physics_exceptions.get(&scope_id).copied().unwrap_or(0);
        self.body_physics.mode_for(own, friend, exception)
    }

    /// The body physics of an avatar this frame (body_physics.rs): None, and
    /// its motions forgotten, when it wears none or the physics are off. An
    /// avatar too small on screen for the detail setting keeps its last
    /// shape.
    fn physics_job(&mut self, world: &World, owner: Uuid, idx: usize, control: bool, eye: Vec3, now: Instant) -> Option<PhysicsJob> {
        // Worn animesh tails/ears inherit their wearer's physics scope; unworn animesh stay rigid.
        let scope_id = if control { Self::wearer_avatar(world, idx)?.0 } else { owner };
        let own = scope_id == world.agent_id;
        let mode = self.physics_mode(world, scope_id);
        let enhanced = mode == Some(body_physics::Mode::Enhanced);
        let mut appendages = self.skeletons.get(&owner).map(|s| s.appendages).unwrap_or_default();
        let parts = self.body_physics.parts;
        if parts.ears <= 0.0 {
            appendages.ear_l = Default::default();
            appendages.ear_r = Default::default();
        }
        if parts.tail <= 0.0 {
            appendages.tail = Default::default();
        }
        let hair = if control || parts.hair <= 0.0 {
            let mut geometry = hair_physics::HairGeometry::default();
            if !control && enhanced && own {
                geometry.body_cage = self.skeletons.get(&owner).and_then(|s| s.hair.body_cage.clone());
            }
            geometry
        } else {
            self.skeletons.get(&owner).map(|s| s.hair.clone()).unwrap_or_default()
        };
        let params = if self.physics_rig.is_none() || mode.is_none() {
            None
        } else if control {
            (enhanced && appendages.has_any()).then(|| Arc::new(body_physics::Params::appendages_only(false)))
        } else {
            self.skeletons
                .get(&owner)
                .and_then(|s| s.params_for(enhanced).cloned())
                .or_else(|| {
                    (enhanced && (appendages.has_any() || hair.has_any())).then(|| {
                        let male = self.avatar_lib.shape_params.is_male(world.visual_params(&owner).unwrap_or(&[]));
                        Arc::new(body_physics::Params::appendages_only(male))
                    })
                })
        };
        let root = params.as_ref().and_then(|_| Self::object_transform(world, idx, now, 0));
        let (Some(params), Some(mode), Some((position, rotation, _))) = (params, mode, root) else {
            self.physics.remove(&owner);
            return None;
        };
        let update = self
            .body_physics
            .updates(own || self.watched.contains(&scope_id), position.distance(eye));
        let mut state = self.physics.remove(&owner).unwrap_or_else(|| body_physics::BodyPhysics::new(now));
        state.set_mode_and_strength(mode, self.body_physics.strength);
        if !update {
            state.hold();
        }
        let ground_z = if enhanced && (appendages.has_any() || hair.has_any()) {
            world.ground_height(position)
        } else {
            None
        };
        let hair_wind = self.body_physics.hair_wind;
        let wind_world = if enhanced && hair.has_any() && update && hair_wind > 0.0 {
            let head_probe = position + Vec3::Z * 0.95;
            let exposure = match self.hair_wind_exposure.get(&owner).copied() {
                Some((exp, next_check)) if now < next_check => exp,
                _ => {
                    let covered = self.covered_above(world, head_probe, 64.0);
                    let exp = if covered { 0.0 } else { 1.0 };
                    self.hair_wind_exposure
                        .insert(owner, (exp, now + std::time::Duration::from_millis(500)));
                    exp
                }
            };
            let raw_wind = world
                .regions
                .values()
                .find_map(|region| {
                    let offset = world.region_offset(region.handle)?;
                    let local = head_probe - offset;
                    (local.x >= 0.0
                        && local.y >= 0.0
                        && local.x < region.heightmap.size_x as f32
                        && local.y < region.heightmap.size_y as f32)
                        .then(|| region.wind.velocity(local, region.heightmap.size_x as f32))
                })
                .unwrap_or_else(|| {
                    world
                        .main_region
                        .and_then(|h| world.regions.get(&h))
                        .map_or(Vec3::ZERO, |r| r.wind.velocity(head_probe, r.heightmap.size_x as f32))
                });
            if raw_wind.is_finite() {
                (raw_wind * exposure).clamp_length_max(6.5) * hair_wind
            } else {
                Vec3::ZERO
            }
        } else {
            Vec3::ZERO
        };
        let skel_to_world = self.avatar_skeleton_to_world(world, owner, (position, rotation));
        Some(PhysicsJob {
            state,
            params,
            wearer_id: scope_id,
            root: (position, rotation),
            skel_to_world,
            mode,
            strength: self.body_physics.strength,
            strengths: self.body_physics.parts,
            update,
            appendages,
            hair,
            ground_z,
            wind_world,
        })
    }

    /// Tools.ResyncAnimations: every resident and control avatar restarts on
    /// our screen only, with one shared instant for the whole scene.
    pub fn resync_animations(&mut self, now: Instant) {
        use rayon::prelude::*;
        self.motions.par_iter_mut().for_each(|(_, motions)| motions.resync_animations(now));
    }

    /// Give `to` the joint positions `from` holds (`anim::Controller::
    /// hold_positions`): the AO window's preview copy takes our deformers.
    pub fn share_held_positions(&mut self, from: &Uuid, to: &Uuid) {
        let Some((held, pelvis)) = self.motions.get(from).map(|c| c.held_positions()) else {
            return;
        };
        if let Some(copy) = self.motions.get_mut(to) {
            copy.hold_positions((&held, pelvis));
        }
    }

    /// "Reset skeleton" of an avatar or an animated object
    /// (LLVOAvatar::resetSkeleton): the rest skeleton is built again from
    /// the shape and the worn meshes on the next frame, and the pose held
    /// from finished motions goes; `animations` also restarts the motions
    /// (`anim::Controller::reset_pose`). Local only: what the others see of
    /// our avatar goes through the ViewerEffect (app/reset_skeleton.rs).
    pub fn reset_skeleton(&mut self, owner: Uuid, animations: bool) {
        self.skeletons.remove(&owner);
        if let Some(motions) = self.motions.get_mut(&owner) {
            motions.reset_pose(animations);
        }
    }

    /// Note which objects a skeleton is made of (its previous members that
    /// left are forgotten).
    fn note_skeleton_members(&mut self, owner: Uuid, members: &[usize]) {
        if let Some(s) = self.skeletons.get_mut(&owner) {
            if s.members == members {
                if !s.reindex {
                    return;
                }
            } else {
                for i in &s.members {
                    if self.skeleton_member_of.get(i) == Some(&owner) {
                        self.skeleton_member_of.remove(i);
                    }
                }
            }
            s.reindex = false;
        }
        for &i in members {
            if let Some(previous) = self.skeleton_member_of.insert(i, owner)
                && previous != owner
                && let Some(s) = self.skeletons.get_mut(&previous)
            {
                // A held wearer can get this whole subtree back before
                // its next pose. Its member list will look unchanged.
                s.recheck = true;
                s.reindex = true;
            }
        }
    }

    /// Poses run before the sync takes the object changes. Keep each
    /// invalidation until the next evaluation, even if an impostor holds
    /// its pose for several frames. Unrelated mesh arrivals need no walk
    /// of the attachment trees.
    fn mark_changed_skeletons(&mut self, world: &World) {
        let changed = &mut self.meshes.changed_meta;
        if !changed.is_empty() {
            for s in self.skeletons.values_mut().filter(|s| !s.recheck) {
                s.recheck = if changed.len() < s.bindings.len() {
                    changed
                        .iter()
                        .any(|id| s.bindings.binary_search_by_key(id, |&(mesh, _)| mesh).is_ok())
                } else {
                    s.bindings.iter().any(|(id, _)| changed.contains(id))
                };
            }
            changed.clear();
        }
        // A reparenting can change both owners' overrides.
        for &idx in world.objects.skeleton_changes().chain(&world.objects.removed_slots) {
            if let Some(owner) = self.skeleton_member_of.get(&idx)
                && let Some(s) = self.skeletons.get_mut(owner)
            {
                s.recheck = true;
            }
            if let Some((owner, _)) = Self::skeleton_owner(world, idx)
                && let Some(s) = self.skeletons.get_mut(&owner)
            {
                s.recheck = true;
            }
        }
    }
}

/// One skeleton's pose of the frame: palette slot, motions, rest skeleton,
/// owner, pose clock and body physics.
type PoseWork = (
    usize,
    Box<anim::Controller>,
    Arc<anim::SkeletonBase>,
    Uuid,
    Instant,
    Option<PhysicsJob>,
);

/// One avatar's body physics, run with its pose.
struct PhysicsJob {
    state: body_physics::BodyPhysics,
    params: Arc<body_physics::Params>,
    /// Wearer avatar UUID (`owner` for avatars, wearer for worn animesh).
    wearer_id: Uuid,
    /// The avatar's place in the world (its skeleton's origin).
    root: (Vec3, Quat),
    /// Exact skeleton-space -> world-space transform (`avatar_skeleton_to_world`).
    skel_to_world: Mat4,
    mode: body_physics::Mode,
    strength: f32,
    strengths: body_physics::PartStrengths,
    update: bool,
    appendages: appendage_physics::AppendageGeometry,
    hair: hair_physics::HairGeometry,
    ground_z: Option<f32>,
    wind_world: Vec3,
}

impl PhysicsJob {
    /// Advance the motions with the joints just posed, then move the
    /// collision volumes of the pose.
    #[allow(clippy::too_many_arguments)]
    fn run(
        &mut self,
        physics_rig: &body_physics::PhysicsRig,
        rig: &anim::Rig,
        base: &anim::SkeletonBase,
        now: Instant,
        palette: &mut [[[f32; 4]; 4]],
        contacts: enhanced_physics::ExternalContacts,
        appendage_contacts: &appendage_physics::AppendageContacts,
        hair_contacts: &hair_physics::HairContacts,
    ) {
        self.state.set_part_strengths(self.strengths);
        self.state.set_mode_and_strength(self.mode, self.strength);
        if self.update {
            self.state.update_frame_with_appendages(
                self.mode,
                self.strength,
                physics_rig,
                rig,
                base,
                &self.params,
                now,
                self.root,
                self.skel_to_world,
                palette,
                contacts,
                &self.appendages,
                appendage_contacts,
                &self.hair,
                hair_contacts,
                self.ground_z,
                self.wind_world,
            );
        }
        // Reuse the collision volume scratch on the worker that poses
        // this avatar. A nested evaluation gets its own empty buffer.
        thread_local! {
            static OFFSETS: std::cell::Cell<Vec<(usize, Vec3)>> = const { std::cell::Cell::new(Vec::new()) };
        }
        let mut offsets = OFFSETS.take();
        self.state.offsets(physics_rig, &self.params, &mut offsets);
        body_physics::apply(rig, &offsets, palette);
        if let Some((chest, poses)) = self.state.pec_poses(physics_rig, &self.params) {
            body_physics::apply_pec_poses(chest, &poses, palette);
        }
        self.state.apply_appendages(physics_rig, &self.appendages, palette);
        OFFSETS.set(offsets);
    }
}

/// Only real avatars have appearance parameters and a seated offset.
/// The parameters may come from an edit, mannequin or interpolation.
fn skeleton_shape(world: &World, owner: Uuid, owner_idx: usize) -> (Option<bool>, &[u8]) {
    match world.objects.get(owner_idx).filter(|o| o.is_avatar()) {
        Some(o) => (Some(o.parent_id != 0), world.visual_params(&owner).unwrap_or(&[])),
        None => (None, &[]),
    }
}

/// The attachment inputs to one rest skeleton, unchanged between
/// interpolation steps until a dependency changes or expires.
struct SkeletonInputs {
    reuse_shape: bool,
    signature: Option<u64>,
    at: Instant,
    members: Vec<usize>,
    bindings: Vec<(Uuid, u64)>,
    overrides: joint_overrides::Resolved,
}

// Draw records omit transparent faces, so their order does not identify
// the corresponding texture entries in the original mesh.
fn hidden_draw_faces(g: &ObjGpu) -> u64 {
    g.faces
        .iter()
        .filter(|f| f.te_index < 64 && (f.pass == Pass::Hidden || f.fully_transparent()))
        .fold(0, |mask, f| mask | (1u64 << f.te_index))
}

// A style switch can hide every face without changing the mesh ID.
fn hair_hidden_faces(o: &Object, gpu: Option<&ObjGpu>) -> u64 {
    let from_draws = gpu.map_or(0, hidden_draw_faces);
    (0..aurora_prim::te::MAX_TES.min(64))
        .filter(|&i| {
            let face = o.visual_texture_face(i);
            (face.color[3] < 0.004 || face.texture == aurora_prim::te::TRANSPARENT_TEXTURE) && o.visual_material(i).is_none()
        })
        .fold(from_draws, |mask, i| mask | (1u64 << i))
}

fn hair_lods_cover(fitted: &[(usize, u8)], current: &[(usize, u8)]) -> bool {
    current
        .iter()
        .all(|&(idx, lod)| fitted.iter().any(|&(i, level)| i == idx && level >= lod))
}

struct PreviousHairFit {
    signature: u64,
    lods: Vec<(usize, u8)>,
    hair: hair_physics::HairGeometry,
}

impl PreviousHairFit {
    fn restore(mut self, signature: u64, lods: &[(usize, u8)]) -> Option<Self> {
        if self.signature != signature || !hair_lods_cover(&self.lods, lods) {
            return None;
        }
        // The wearer has a single GPU slot. The other fit could have
        // overwritten it at the same address. Re-upload on a cache hit.
        self.hair.body_map_base = None;
        // Keep the rest cage. Its last posed surface belongs to an older frame.
        self.hair.live_surface = None;
        Some(self)
    }
}

/// Cached rest skeleton of one skeleton owner.
struct AvatarSkeleton {
    signature: Option<u64>,
    /// Sorted unique mesh IDs with skin revisions, including pending skins.
    bindings: Vec<(Uuid, u64)>,
    /// None for a control avatar, otherwise whether attached to a seat.
    seated: Option<bool>,
    /// Actual appearance bytes used by shape, hover and body physics.
    values: Vec<u8>,
    overrides: joint_overrides::Resolved,
    recheck: bool,
    /// A different skeleton claimed at least one of our object slots.
    reindex: bool,
    at: Instant,
    appearance_gen: u64,
    base: Arc<anim::SkeletonBase>,
    shape_dz: f32,
    /// Neutral pelvis minus the standing rendered root offset.
    neutral_root_height: f32,
    /// Shape-only body height, before mesh overrides, as used by server baking.
    neutral_body_height: f32,
    /// Pelvis-to-foot after mesh joint overrides: the joints
    /// `LLAvatarAppearance::computeBodySize` reads for `@adjustheight`.
    pelvis_to_foot: f32,
    neutral_shape_hover: f32,
    /// Joint positions of `base` with no animation, filled on first use by
    /// the third-person body-part camera (`Scene::joint_offset`), so it is
    /// computed once per shape or mesh-override change, not every frame.
    neutral_joints: std::sync::OnceLock<Vec<Vec3>>,
    /// Last projected size band of the rigged outfit, shared by its parts.
    worn_band: Option<u8>,
    /// Objects whose shape or meshes went into it (see `skeleton_member_of`).
    members: Vec<usize>,
    /// Body physics its appearance asks for (body_physics.rs).
    physics: Option<Arc<body_physics::Params>>,
    /// Same wearable with bounded Enhanced motion.
    enhanced_params: Option<Arc<body_physics::Params>>,
    /// Measured lengths and active links of visible worn Bento ears and tail.
    appendages: appendage_physics::AppendageGeometry,
    /// Measured 6-zone geometry of visible worn rigged or Skull-attached hair.
    hair: hair_physics::HairGeometry,
    /// Signature of only the hair/chest/joint inputs that produced `hair`, so
    /// unrelated attachments (blinking eyes, jewelry, shoes) and camera LOD
    /// swaps never trigger redundant hair or chest-fit rebuilds.
    hair_sig: u64,
    /// Best (highest) render LOD each hair attachment was measured at, so
    /// zooming the camera out never shrinks or re-measures hair geometry.
    hair_lods: Vec<(usize, u8)>,
    /// Hair waits for the specific torso samples missing from this fit.
    hair_waiting: Vec<ChestKey>,
    previous_hair: Option<Box<PreviousHairFit>>,
}

/// Background-decoded strided vertex samples for worn chest/torso meshes,
/// keyed by `(mesh_uuid, lod_level, local detail)` so high-LOD zlib decompression never
/// stalls the main thread or repeats across avatars / camera LOD changes.
type ChestKey = (Uuid, usize, bool);
type ChestSample = Option<Arc<hair_chest::SampledChestMesh>>;

struct ChestDecodeCache {
    entries: FastMap<ChestKey, (ChestSample, u64)>,
    pending: FastSet<ChestKey>,
    tx: crossbeam_channel::Sender<(ChestKey, ChestSample)>,
    rx: crossbeam_channel::Receiver<(ChestKey, ChestSample)>,
    clock: u64,
}

impl Default for ChestDecodeCache {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            entries: Default::default(),
            pending: Default::default(),
            tx,
            rx,
            clock: 0,
        }
    }
}

impl ChestDecodeCache {
    const CAPACITY: usize = 512;

    // The renderer can release the compressed LOD while the collision
    // sample is still resident. Use the same choice for hashing and fitting.
    fn finest_lod(&self, id: Uuid, local: bool, view: &meshes::MeshView) -> Option<usize> {
        [3, 2, 1].into_iter().find(|&lod| {
            view.header.lods[lod].is_some_and(|range| {
                view.bytes.section(range).is_some() || self.entries.get(&(id, lod, local)).is_some_and(|(data, _)| data.is_some())
            })
        })
    }

    // Batch this avatar's loads. Unrelated completions must not cause
    // a fresh measurement of every hair vertex and another torso fit.
    fn ready_to_refit(&self, waiting: &[ChestKey]) -> bool {
        !waiting.is_empty() && waiting.iter().all(|key| !self.pending.contains(key))
    }

    fn lookup(&mut self, key: ChestKey) -> Option<ChestSample> {
        let (sample, age) = self.entries.get_mut(&key)?;
        self.clock += 1;
        *age = self.clock;
        Some(sample.clone())
    }

    fn drain(&mut self) {
        while let Ok((key, sampled)) = self.rx.try_recv() {
            self.pending.remove(&key);
            // Clearing all samples at capacity makes avatars waiting for
            // one mesh request their other meshes again on the next fit.
            // Reserve up to 64 recent slots for the local wearer's links.
            if self.entries.len() >= Self::CAPACITY {
                let protect_local = !key.2 && self.entries.keys().filter(|k| k.2).take(65).count() <= 64;
                if let Some((&old, _)) = self.entries.iter().min_by_key(|(k, (_, age))| (protect_local && k.2, *age)) {
                    self.entries.remove(&old);
                }
            }
            self.clock += 1;
            self.entries.insert(key, (sampled, self.clock));
        }
    }

    fn get_or_spawn(
        &mut self,
        id: Uuid,
        lod: usize,
        local: bool,
        view: meshes::MeshView,
        jobs: &Jobs,
    ) -> (Option<Arc<hair_chest::SampledChestMesh>>, bool) {
        let key = (id, lod, local);
        if let Some(cached) = self.lookup(key) {
            return (cached, false);
        }
        if self.pending.insert(key) {
            let tx = self.tx.clone();
            jobs.execute(move || {
                let sampled = view
                    .header
                    .lods
                    .get(lod)
                    .and_then(|r| *r)
                    .and_then(|r| view.bytes.section(r))
                    .and_then(|section| aurora_assets::decode_mesh_lod(section).ok())
                    .map(|faces| Arc::new(hair_chest::SampledChestMesh::decoded(&faces, local)));
                let _ = tx.send((key, sampled));
            });
        }
        (None, true)
    }
}

impl AvatarSkeleton {
    fn params_for(&self, enhanced: bool) -> Option<&Arc<body_physics::Params>> {
        if enhanced {
            self.enhanced_params.as_ref()
        } else {
            self.physics.as_ref()
        }
    }
}

/// A face `rebuild_faces` omits (LL's PASS_ALPHA_INVISIBLE): a zero
/// texture-entry alpha. A glTF material ignores the texture entry's color
/// (LLVolumeGeometryManager::genDrawInfo): its faces are always built and
/// `FaceDraw::fully_transparent` decides.
fn te_invisible(o: &Object, face: usize) -> bool {
    o.visual_texture_face(face).color[3] < 0.004 && o.visual_material(face).is_none()
}

/// Whether a legacy material's "emissive mask" applies to a face whose
/// texture-entry alpha is `te_alpha`. A transparent face (alpha below
/// 0.999) takes the alpha pass with the blend shader whatever the
/// material's mode, so its texture alpha is opacity again, not glow:
/// LLVolumeGeometryManager::genDrawInfo (`blinn_phong_transparent` sends
/// the face to PASS_ALPHA) and LLVolumeGeometryManager::registerFace (the
/// shader mask of PASS_ALPHA is DIFFUSE_ALPHA_MODE_BLEND's), llvovolume.cpp.
/// The click pick keeps the material's mode (`legacy_alpha`) and Alt-focus
/// keeps the face's clear texels (`flags::PICK_IGNORES_ALPHA`), as
/// LLVOVolume::lineSegmentIntersect ignores the face's alpha there.
fn emissive_mask_applies(diffuse_alpha_mode: u8, te_alpha: f32) -> bool {
    diffuse_alpha_mode == legacy_mat::alpha_mode::EMISSIVE && te_alpha >= 0.999
}

fn classify(f: &FaceDraw, tex_alpha: AlphaKind) -> Pass {
    // fully transparent face, or the transparent texture (unused layers of
    // mesh heads and bodies): nothing to draw. A blended legacy material
    // that glares still shows its reflections there, as materialF.glsl
    // draws it (#1420): the "shine" layers of heads and eyes.
    if f.fully_transparent() || (f.base_slot == aurora_render::textures::TRANSPARENT && f.pbr_alpha.is_none() && !f.glares_when_blended()) {
        return Pass::Hidden;
    }
    // A system body part: the avatar pool decides, not the texture alone.
    // The body is never blended, whatever the alpha of its bake; hair,
    // eyelashes and skirt are blended where their bake is, and alpha-tested
    // like the body.
    match f.system {
        Some(SystemPart::Body) => return if tex_alpha == AlphaKind::Opaque { Pass::Opaque } else { Pass::Mask },
        Some(SystemPart::Transparent) => {
            return match tex_alpha {
                AlphaKind::Opaque => Pass::Opaque,
                AlphaKind::Mask => Pass::Mask,
                AlphaKind::Blend => Pass::Blend,
            };
        }
        None => {}
    }
    let two = f.two_sided;
    match f.pbr_alpha {
        Some(0) => return if two { Pass::OpaqueTwoSided } else { Pass::Opaque },
        Some(1) => return Pass::Blend,
        Some(2) => return if two { Pass::MaskTwoSided } else { Pass::Mask },
        _ => {}
    }
    if f.te_alpha < 0.999 {
        return Pass::Blend;
    }
    // alpha mode chosen by the creator (legacy material) wins over detection
    let opaque = if two { Pass::OpaqueTwoSided } else { Pass::Opaque };
    match f.legacy_alpha {
        Some(legacy_mat::alpha_mode::NONE) | Some(legacy_mat::alpha_mode::EMISSIVE) => return opaque,
        Some(legacy_mat::alpha_mode::BLEND) => {
            return if tex_alpha == AlphaKind::Opaque { opaque } else { Pass::Blend };
        }
        Some(legacy_mat::alpha_mode::MASK) => return if two { Pass::MaskTwoSided } else { Pass::Mask },
        _ => {}
    }
    match tex_alpha {
        AlphaKind::Opaque => {
            if two {
                Pass::OpaqueTwoSided
            } else {
                Pass::Opaque
            }
        }
        AlphaKind::Mask => {
            if two {
                Pass::MaskTwoSided
            } else {
                Pass::Mask
            }
        }
        AlphaKind::Blend => Pass::Blend,
    }
}

/// Where a resident's body is ([`Scene::stance`]), in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stance {
    /// The middle of their chest.
    pub chest: Vec3,
    /// Under them, as low as their lowest foot.
    pub feet: Vec3,
    /// From there to the top of their head (m).
    pub height: f32,
}

impl Stance {
    fn of(pelvis: Vec3, chest: Vec3, neck: Vec3, skull: Vec3, ankles: [Vec3; 2]) -> Stance {
        // (against the default skeleton, whose ankle is 7 cm over its sole
        // and whose chest bone is at the foot of the ribs, 25 cm under the
        // neck's)
        let scale = (chest.distance(neck) / 0.25).clamp(0.2, 5.0);
        let sole = ankles[0].z.min(ankles[1].z) - 0.07 * scale;
        let top = skull.z.max(neck.z) + 0.12 * scale;
        Stance {
            chest: chest.lerp(neck, 0.5),
            feet: pelvis.with_z(sole),
            // (lying down: something to go round still)
            height: (top - sole).max(0.5 * scale),
        }
    }
}

#[cfg(test)]
mod lens_cull_tests {
    use super::*;
    use glam::Vec2;

    /// What a point of the lens sees at each side of its picture is listed, though the
    /// middle does not see it: it is blurred into the picture from outside.
    #[test]
    fn a_lens_sees_beside_the_view() {
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(0.6, 1.5, 0.1);
        let eye = Vec3::new(3.0, -2.0, 1.5);
        let view = glam::camera::rh::view::look_at_mat4(eye, Vec3::new(9.0, 4.0, 1.0), Vec3::Z);
        let (radius, focus) = (0.05, 2.0);
        let middle = CullView::new(proj * view, eye, 1350.0, 0.6);
        let lens = middle.through_lens(radius, focus);
        let at = |vp: Mat4, side: Vec2, z: f32| vp.inverse().project_point3(side.extend(0.1 / z));
        let mut beside = 0;
        for k in 0..32 {
            let by = Vec2::from_angle(k as f32 * 0.7) * radius;
            let (v, p, _) = crate::snapshot::true_lens::aim(view, proj, focus, by);
            for z in [0.3, 1.0, 2.0, 5.0, 40.0, 2000.0] {
                for side in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
                    let seen = at(p * v, side * 0.999, z);
                    assert!(lens.sphere_visible(seen, 0.0), "{z} m, {side}");
                    beside += usize::from(!middle.sphere_visible(seen, 0.0));
                }
            }
        }
        assert!(beside > 100, "{beside}");
        // and little more
        for side in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
            assert!(!lens.sphere_visible(at(proj * view, side * 1.25, 40.0), 0.0), "{side}");
        }
    }
}

#[cfg(test)]
mod stance_tests {
    use super::*;

    #[test]
    fn the_chest_follows_the_bones_and_the_feet_the_lowest_foot() {
        // the default skeleton, a metre up and leaning forward
        let up = Vec3::Z;
        let stand = |lean: f32| {
            let at = |x: f32, z: f32| Vec3::new(10.0 + x, 20.0, z) + up;
            Stance::of(
                at(0.0, 1.067),
                at(lean, 1.356),
                at(lean * 2.0, 1.607),
                at(lean * 2.0, 1.762),
                [at(0.0, 0.067), at(0.3, 0.4)],
            )
        };
        let s = stand(0.0);
        assert!((s.chest - Vec3::new(10.0, 20.0, 2.48)).length() < 0.01, "{s:?}");
        assert!(
            (s.feet - Vec3::new(10.0, 20.0, 1.0)).length() < 0.01 && (s.height - 1.88).abs() < 0.02,
            "{s:?}"
        );
        assert!((stand(0.2).chest.x - 10.3).abs() < 1e-4);
        // lying on the ground
        let flat = Vec3::new(1.0, 2.0, 0.2);
        let lying = Stance::of(
            flat,
            flat + Vec3::X * 0.3,
            flat + Vec3::X * 0.55,
            flat + Vec3::X * 0.7,
            [flat - Vec3::X; 2],
        );
        assert!(lying.height >= 0.5 && lying.chest.z == 0.2);
    }
}

#[cfg(test)]
mod layer_rank_tests {
    use super::*;

    const IDS: [Uuid; 5] = [Uuid::nil(), Uuid::from_u128(1), Uuid::from_u128(6), Uuid::from_u128(7), Uuid::max()];
    const PASSES: [Pass; 6] = [
        Pass::Opaque,
        Pass::OpaqueTwoSided,
        Pass::Mask,
        Pass::MaskTwoSided,
        Pass::Blend,
        Pass::Hidden,
    ];

    fn rank(skin: bool, id: &Uuid, pass: Pass) -> u32 {
        rigged_layer_rank(RiggedLayer::new(skin.then_some(9), id), pass)
    }

    #[test]
    fn every_rank_fits_and_stays_with_its_object() {
        for id in IDS {
            for pass in PASSES {
                for skin in [false, true] {
                    let r = rank(skin, &id, pass);
                    assert!(r <= flags::LAYER_RANK_MAX, "{id} {pass:?} skin {skin}: {r}");
                    // the same object keeps its rank on every rebuild
                    assert_eq!(rank(skin, &id, pass), r);
                }
            }
        }
    }

    #[test]
    fn the_skin_stays_under_every_worn_layer_of_its_pass_or_above() {
        // #3054: an opaque or masked skin under every layer; a blended skin
        // still under the blended layers
        for skin_id in IDS {
            for skin_pass in PASSES {
                for id in IDS {
                    for pass in PASSES {
                        let over = pass == Pass::Blend || skin_pass != Pass::Blend;
                        if over {
                            assert!(
                                rank(false, &id, pass) > rank(true, &skin_id, skin_pass),
                                "{pass:?} layer {id} over {skin_pass:?} skin {skin_id}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_masked_or_blended_layer_covers_an_opaque_one() {
        // the Legacy Viewer's passes: opaque, then masked, then blended (#3654)
        for under in IDS {
            for over in IDS {
                for opaque in [Pass::Opaque, Pass::OpaqueTwoSided] {
                    for later in [Pass::Mask, Pass::MaskTwoSided, Pass::Blend] {
                        assert!(
                            rank(false, &over, later) > rank(false, &under, opaque),
                            "{later:?} {over} / {under}"
                        );
                    }
                }
                for mask in [Pass::Mask, Pass::MaskTwoSided] {
                    assert!(rank(false, &over, Pass::Blend) > rank(false, &under, mask), "{over} / {under}");
                }
            }
        }
    }

    #[test]
    fn a_blended_bake_covers_the_opaque_and_masked_faces_it_lies_on() {
        // #3461: an add-on's own opaque skin (face 0) and its AUX3 channel
        // (face 1, blended), two faces of one object lying on each other
        let aux3 = avatar::BAKES[10].2;
        let skin = avatar::bake_slot_for(&aux3).is_some();
        assert!(skin);
        for id in IDS {
            for under in [Pass::Opaque, Pass::OpaqueTwoSided, Pass::Mask, Pass::MaskTwoSided] {
                assert!(rank(skin, &id, Pass::Blend) > rank(false, &id, under), "{id} over {under:?}");
                // and the body's skin drawn opaque or masked, as before
                assert!(rank(skin, &id, Pass::Blend) > rank(true, &id, under));
            }
        }
    }

    #[test]
    fn an_opaque_aux_bake_covers_the_add_on_face_it_lies_on() {
        // #3461, opaque case: a universal layer filling AUX3 leaves the bake
        // with no alpha, so the add-on's AUX3 face (face 1) is drawn opaque
        // over its own opaque skin (face 0)
        for (slot, name, bake) in avatar::BAKES {
            for id in IDS {
                let layer = RiggedLayer::for_texture(&bake, &id);
                assert_eq!(layer.bake, Some(slot as u8), "{name}");
                let overlay = ["aux1", "aux2", "aux3"].contains(&name);
                assert_eq!(layer.overlay, overlay, "{name}");
                for pass in [Pass::Opaque, Pass::OpaqueTwoSided, Pass::Mask, Pass::MaskTwoSided] {
                    let r = rigged_layer_rank(layer, pass);
                    if overlay {
                        for under in [Pass::Opaque, Pass::OpaqueTwoSided] {
                            assert!(r > rank(false, &id, under), "{name} {pass:?} over {under:?}");
                        }
                        // still under the blended layers
                        assert!(r < rank(false, &id, Pass::Blend), "{name} {pass:?}");
                        // and, opaque, under the masked ones, which are drawn
                        // later and pass an equal depth
                        if matches!(pass, Pass::Opaque | Pass::OpaqueTwoSided) {
                            for over in IDS {
                                assert!(r <= rank(false, &over, Pass::Mask), "{name} {pass:?} under a masked {over}");
                            }
                        }
                    } else {
                        // the body's own skin, an asymmetric one's left limbs
                        // included, stays under every layer (#3054)
                        assert_eq!(r, 0, "{name} {pass:?}");
                    }
                }
            }
        }
        // a face with its own texture is no bake
        let own = RiggedLayer::for_texture(&Uuid::from_u128(42), &IDS[1]);
        assert!(own.bake.is_none() && !own.overlay);
    }

    #[test]
    fn a_rigged_face_takes_the_rank_of_the_pass_it_gets() {
        // a bake whose alpha arrives after the face was built (reclassify_slots)
        let id = Uuid::from_u128(7);
        let mut face = super::tests::test_face(Pass::Hidden, false);
        face.layer = Some(RiggedLayer::new(Some(9), &id));
        assert_eq!(face_layer_rank(&face, false), Some(0));
        face.pass = Pass::Blend;
        assert_eq!(face_layer_rank(&face, false), Some(5));
        // a HUD's face keeps its record's rank; an object's blended face its
        // number's (stacked_layer_rank)
        face.layer = None;
        face.te_index = 3;
        assert_eq!(face_layer_rank(&face, false), None);
        assert_eq!(face_layer_rank(&face, true), Some(3));
    }

    #[test]
    fn a_later_blended_face_lies_over_the_earlier_ones() {
        // the four layers of a mesh eye: faces 1, 2, 3 and 6
        let ranks = [1u8, 2, 3, 6].map(|face| stacked_layer_rank(Pass::Blend, face));
        assert!(ranks.windows(2).all(|pair| pair[0] < pair[1]), "{ranks:?}");
        // a prim has up to nine faces: the last two share the highest rank
        assert_eq!(stacked_layer_rank(Pass::Blend, 8), flags::LAYER_RANK_MAX);
        assert_eq!(stacked_layer_rank(Pass::Blend, 0), 0);
    }

    #[test]
    fn the_other_passes_keep_the_depth_they_have() {
        // a blended face must still pass the depth of an opaque or masked
        // face it lies on (#3059): those are never brought nearer
        for pass in [Pass::Opaque, Pass::OpaqueTwoSided, Pass::Mask, Pass::MaskTwoSided, Pass::Hidden] {
            for face in 0..9 {
                assert_eq!(stacked_layer_rank(pass, face), 0, "{pass:?} face {face}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shape being replaced is waited for wherever the new one may reach,
    /// though the one still drawn does not reach there.
    #[test]
    fn a_shape_to_come_counts_where_it_may_reach() {
        let (world, mut scene, front, _) = super::picking::tests::scene_with_two_objects();
        let (center, radius) = Scene::world_ball(&world, front).expect("a prim of the region");
        assert!((radius - 0.5 * 3f32.sqrt()).abs() < 1e-4, "its size, whatever its shape");
        // drawn cut, on the far side of a line its whole box crosses
        let line = center.x;
        let past = |c: Vec3, r: f32| c.x + r > line;
        let g = &mut scene.gpu[front];
        g.center = center - Vec3::X * 0.3;
        g.radius = 0.2;
        assert!(!past(g.center, g.radius));
        g.geom = Some(GeomKey::Prim { hash: 1, lod: 3 });
        g.wanted_geom = Some(GeomKey::Prim { hash: 2, lod: 3 });
        assert!(Scene::next_shape_over(&world, front, g, past));
        assert!(
            !Scene::next_shape_over(&world, front, g, |c, r| c.x + r > line + 1.0),
            "out of its reach"
        );
        // another level of the same shape is that shape
        g.wanted_geom = Some(GeomKey::Prim { hash: 1, lod: 2 });
        assert!(!Scene::next_shape_over(&world, front, g, past));
    }

    /// The main camera 40 m off, the second camera 1.2 m before the head
    /// with the face framing's 30° lens, looking at it (camera/second.rs).
    pub(super) fn far_main_with_close_second() -> CullView {
        use glam::camera::rh::{proj::directx::perspective_infinite_reverse, view::look_to_mat4};
        let fov = 60f32.to_radians();
        let eye = Vec3::new(40.0, 0.0, 1.5);
        let main_vp = perspective_infinite_reverse(fov, 1.5, 0.1) * look_to_mat4(eye, Vec3::NEG_X, Vec3::Z);
        let second_eye = Vec3::new(-1.2, 0.0, 1.6);
        let second_fov = 30f32.to_radians();
        let view = look_to_mat4(second_eye, Vec3::X, Vec3::Z);
        let proj = perspective_infinite_reverse(second_fov, 0.75, 0.05);
        CullView::new(main_vp, eye, 1080.0, fov)
            .with_texture_camera(Vec3::NEG_X, 1.5, false)
            .with_second(view, proj, second_eye, second_fov, [360, 480])
    }

    #[test]
    fn the_second_camera_keeps_the_detail_of_what_it_sees_close() {
        let v = far_main_with_close_second();
        let s = v.second.expect("second view");
        // the narrow lens wants more detail than its distance alone
        assert!(s.lod_scale < 0.5 && s.lod_scale > 0.4, "{}", s.lod_scale);
        assert!(s.forward.distance(Vec3::X) < 1e-4, "{}", s.forward);
        let head = Vec3::new(0.0, 0.0, 1.6);
        let r = sync_plan::AVATAR_LOD_RADIUS;
        let fov = 60f32.to_radians();
        // #6890: the main camera alone dropped the outfit below the high level
        assert!(lod_for(r, head.distance(v.eye), 2.0, fov) < 3);
        let d = detail_distance(v.eye, v.second.as_ref(), head, r);
        assert!((d - 1.2 * s.lod_scale).abs() < 1e-4, "{d}");
        assert_eq!(lod_for(r, d, 2.0, fov), 3);
        // the size on screen: the larger of the two views
        let mut alone = v;
        alone.second = None;
        assert_eq!(detail_distance(alone.eye, None, head, r), head.distance(v.eye));
        assert!(v.pixel_size(head, 0.15) > 10.0 * alone.pixel_size(head, 0.15));
        // behind the second camera: the main camera's distance and size
        let behind = Vec3::new(-6.0, 0.0, 1.6);
        assert!(v.second_sees(behind, 0.2).is_none());
        assert_eq!(detail_distance(v.eye, v.second.as_ref(), behind, 0.2), behind.distance(v.eye));
        assert_eq!(v.pixel_size(behind, 0.2), alone.pixel_size(behind, 0.2));
        // still listed as seen by either view
        assert!(v.sphere_visible(head, 0.2));
    }

    #[test]
    fn the_second_camera_counts_for_a_body_posed_far_from_its_root() {
        let v = far_main_with_close_second();
        let second = v.second.as_ref();
        // the root behind the second camera, its head carried before it
        let root = Vec3::new(-6.0, 0.0, 1.6);
        let posed = Some((Vec3::new(-2.5, 0.0, 1.6), 4.0));
        let main = root.distance(v.eye);
        assert_eq!(worn_distance(v.eye, second, root, None), main);
        let s = v.second.unwrap();
        assert_eq!(worn_distance(v.eye, second, root, posed), root.distance(s.eye) * s.lod_scale);
        // a posed body out of its view too, and no second camera
        assert_eq!(worn_distance(v.eye, second, root, Some((root, 1.0))), main);
        assert_eq!(worn_distance(v.eye, None, root, posed), main);
    }

    #[test]
    fn a_portrait_second_picture_resized_makes_every_level_due() {
        use glam::camera::rh::{proj::directx::perspective_infinite_reverse, view::look_to_mat4};
        let main = far_main_with_close_second();
        let eye = Vec3::new(-1.2, 0.0, 1.6);
        let fov = 30f32.to_radians();
        let second = |size: [u32; 2]| {
            let aspect = size[0] as f32 / size[1] as f32;
            let v = main.with_second(
                look_to_mat4(eye, Vec3::X, Vec3::Z),
                perspective_infinite_reverse(fov, aspect, 0.05),
                eye,
                fov,
                size,
            );
            v.second.expect("second view")
        };
        // a portrait picture widened from 0.85 to 0.95: same vertical cone,
        // a wider frustum
        let (narrow, wide) = (second([340, 400]), second([380, 400]));
        assert_eq!(narrow.cos_half_fov, wide.cos_half_fov);
        assert_ne!(narrow.lens, wide.lens);
        let mut w = super::lod_watch::LodWatch::default();
        w.advance(main.eye, Some((eye, narrow.lod_scale, narrow.lens)), 2.0, 1.0, 0.5);
        w.watch(7, 50.0);
        w.advance(main.eye, Some((eye, wide.lod_scale, wide.lens)), 2.0, 1.0, 0.5);
        assert_eq!(w.pop_due(), Some(7));
    }

    #[test]
    fn a_second_lens_wider_than_the_main_one_keeps_its_own_distance() {
        use glam::camera::rh::{proj::directx::perspective_infinite_reverse, view::look_to_mat4};
        // the main lens zoomed to 10°, the second camera's body framing at 40°
        let main_fov = 10f32.to_radians();
        let eye = Vec3::new(40.0, 0.0, 1.5);
        let main = CullView::new(
            perspective_infinite_reverse(main_fov, 1.5, 0.1) * look_to_mat4(eye, Vec3::NEG_X, Vec3::Z),
            eye,
            1080.0,
            main_fov,
        );
        let second_eye = Vec3::new(-2.5, 0.0, 1.6);
        let fov = 40f32.to_radians();
        let v = main.with_second(
            look_to_mat4(second_eye, Vec3::X, Vec3::Z),
            perspective_infinite_reverse(fov, 0.75, 0.05),
            second_eye,
            fov,
            [360, 480],
        );
        assert_eq!(v.second.expect("second view").lod_scale, 1.0);
        // never coarser than the second camera's own distance asks for
        let c = Vec3::new(0.0, 0.0, 1.6);
        let d = detail_distance(v.eye, v.second.as_ref(), c, 0.1);
        assert_eq!(d, c.distance(second_eye));
        assert!(lod_for(0.1, d, 2.0, main_fov) >= lod_for(0.1, c.distance(second_eye), 2.0, fov));
    }

    #[test]
    fn what_the_second_camera_sees_is_posed_past_the_main_range() {
        let (mut world, mut scene, front, _) = super::picking::tests::scene_with_two_objects();
        let view = far_main_with_close_second();
        let owner = Uuid::from_u128(7);
        let region = world.objects.get(front).expect("front").key.region;
        // 40 m from the main camera, past the 32 m kept over the distance
        scene.draw_distance = 4.0;
        scene.gpu[front].center = Vec3::new(0.0, 0.0, 1.6);
        scene.gpu[front].radius = 0.5;
        assert!(!scene.can_pose_remote(&world, &owner, front, view.eye), "no second camera");
        scene.last_cull = Some(view);
        assert!(scene.can_pose_remote(&world, &owner, front, view.eye));
        scene.gpu[front].center = Vec3::new(-6.0, 0.0, 1.6);
        assert!(!scene.can_pose_remote(&world, &owner, front, view.eye), "behind it");
        // an animated object (demo.rs `animesh_objects`): its root out of the
        // picture, a child in it
        for o in crate::demo::animesh_objects(Uuid::from_u128(1)) {
            world.objects.upsert(region, o);
        }
        let index = |local: u32| world.objects.iter().find(|(_, o)| o.key.local_id == local).expect("demo object").0;
        let (root, child) = (index(9201), index(9202));
        scene.gpu.resize_with(scene.gpu.len().max(root.max(child) + 1), Default::default);
        scene.gpu[root].center = Vec3::new(-6.0, 0.0, 1.6);
        scene.gpu[child].center = Vec3::new(-6.0, 0.0, 1.6);
        assert!(!scene.can_pose_remote(&world, &owner, root, view.eye), "all of it behind");
        scene.gpu[child].center = Vec3::new(0.0, 0.0, 1.6);
        assert!(scene.can_pose_remote(&world, &owner, root, view.eye), "its child");
        scene.gpu[front].center = Vec3::new(0.0, 0.0, 1.6);
        scene.drawing_paused = true;
        assert!(!scene.can_pose_remote(&world, &owner, front, view.eye), "nothing is drawn");
    }

    #[test]
    fn the_second_camera_keeps_what_it_sees_past_the_main_draw_distance() {
        let v = far_main_with_close_second();
        let head = Vec3::new(0.0, 0.0, 1.6);
        // #6890: the main camera 40 m off with a draw distance of 32 m cut
        // our avatar's attachments from the lists the second camera draws
        assert!(head.distance(v.eye) - 0.2 > 32.0);
        assert!(second_within(&v, head, 0.2, 32.0));
        // behind the second camera, or past its own draw distance: cut
        assert!(!second_within(&v, Vec3::new(-6.0, 0.0, 1.6), 0.2, 32.0));
        assert!(!second_within(&v, Vec3::new(40.0, 0.0, 1.6), 0.2, 32.0));
        let mut alone = v;
        alone.second = None;
        assert!(!second_within(&alone, head, 0.2, 32.0));
    }
    use aurora_net::NetEvent;

    /// The sun's cascades leave out a caster for its sphere alone: only what
    /// the sphere holds whole may say so (`object_flags::BOUNDED`).
    #[test]
    fn only_what_its_sphere_holds_is_bounded() {
        use aurora_render::gpu_cull::object_flags;
        let (id, hash, lod) = (Uuid::nil(), 1, 3);
        for (key, kept) in [
            (GeomKey::Prim { hash, lod }, true),
            (GeomKey::Sculpt { hash, lod }, true),
            (GeomKey::SculptPlaceholder { hash, lod, part: 0 }, true),
            (GeomKey::Mesh { id, lod, alt: 0 }, true),
            (GeomKey::Flexible { id, hash, lod }, false),
            (GeomKey::Tree { species: 0, lod }, false),
            (GeomKey::Grass { id, hash }, false),
            (GeomKey::AvatarPart(0), false),
        ] {
            assert_eq!(key.keeps_its_shape(), kept, "{key:?}");
        }
        let object = |bounded: bool| ObjGpu {
            faces: vec![test_face(Pass::Opaque, false)],
            bounded,
            ..Default::default()
        };
        let anchor = anchors::AnchorRef {
            wearer: 0,
            slot: 0,
            matrix: 7,
        };
        let posed = |count: u32| anchors::Posed {
            boxes: 0,
            count,
            binds: 0,
            rest: [0.0, 0.0, 0.0, 2.0],
        };
        let is = |g: &ObjGpu, anchor| g.cull_object(0, anchor).flags & object_flags::BOUNDED != 0;
        assert!(is(&object(true), None) && is(&object(true), Some(anchor)));
        assert!(!is(&object(false), None) && !is(&object(false), Some(anchor)));
        let mut avatar = object(true);
        avatar.is_avatar = true;
        assert!(!is(&avatar, None));
        // a rigged mesh: only as the GPU poses its boxes
        let mut rigged = object(true);
        rigged.rigged = true;
        assert!(!is(&rigged, None) && !is(&rigged, Some(anchor)));
        rigged.posed = Some(posed(0));
        assert!(!is(&rigged, Some(anchor)));
        rigged.posed = Some(posed(3));
        assert!(is(&rigged, Some(anchor)) && !is(&rigged, None));
        // nothing drawn
        assert!(!is(
            &ObjGpu {
                bounded: true,
                ..Default::default()
            },
            None
        ));
    }

    #[test]
    fn another_level_is_the_same_shape_and_another_asset_is_not() {
        let (a, b) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        let mesh = |id, lod, alt| GeomKey::Mesh { id, lod, alt };
        assert!(mesh(a, 3, 0).same_shape(mesh(a, 1, 2)));
        assert!(!mesh(a, 3, 0).same_shape(mesh(b, 3, 0)));
        assert!(GeomKey::Prim { hash: 7, lod: 0 }.same_shape(GeomKey::Prim { hash: 7, lod: 3 }));
        assert!(!GeomKey::Prim { hash: 7, lod: 0 }.same_shape(GeomKey::Prim { hash: 8, lod: 0 }));
        // (the sphere shown while a sculpt's map is missing is that sculpt)
        assert!(GeomKey::SculptPlaceholder { hash: 7, lod: 0, part: 0 }.same_shape(GeomKey::Sculpt { hash: 7, lod: 2 }));
        // for a picture, a shape is still to come while nothing is drawn,
        // another shape is, or the sphere stands in for a sculpt
        let sculpt = GeomKey::Sculpt { hash: 7, lod: 2 };
        assert!(GeomKey::shape_to_come(None, Some(sculpt)));
        assert!(GeomKey::shape_to_come(
            Some(GeomKey::SculptPlaceholder { hash: 7, lod: 0, part: 0 }),
            Some(sculpt)
        ));
        assert!(!GeomKey::shape_to_come(Some(GeomKey::Sculpt { hash: 7, lod: 0 }), Some(sculpt)));
        assert!(GeomKey::shape_to_come(Some(mesh(a, 3, 0)), Some(mesh(b, 3, 0))));
        assert!(!GeomKey::shape_to_come(Some(mesh(a, 3, 0)), Some(mesh(a, 1, 2))));
        assert!(!GeomKey::shape_to_come(Some(sculpt), None));
        assert!(!GeomKey::Prim { hash: 7, lod: 0 }.same_shape(mesh(a, 0, 0)));
    }

    /// The generated levels of a mesh are given the error that is
    /// `LOD_REPAIR_PIXELS` on screen where `lod_for` starts to draw them.
    #[test]
    fn generated_levels_are_sized_for_the_distance_they_appear_at() {
        let budgets = lod_error_budgets(2.0, 1080.0);
        // a coarser level is drawn smaller: more room
        assert!(budgets[0] > budgets[1] && budgets[1] > budgets[2] && budgets[2] > budgets[3]);
        // the lighter high level: from the high level's bound up to
        // `HIGH_LIGHT_BAND` times larger on screen, never without a size
        let fov = 60f32.to_radians();
        let far: Vec<bool> = [40.0, 9.0, 4.0, 1.0, 0.0].map(|d| high_far(1.0, d, 2.0, fov)).to_vec();
        assert_eq!(far, [false, true, true, false, false]);
        assert_eq!(lod_for(1.0, 9.0, 2.0, fov), 3);
        assert!(!high_far(0.0, 5.0, 2.0, fov) && !high_far(f32::NAN, 5.0, 2.0, fov));
        assert!((budgets[3] * HIGH_LIGHT_BAND - budgets[2]).abs() < budgets[2] * 0.01);
        // the lighter versions: from the largest size down to half of it,
        // down to half again, then down to the medium level, each with
        // twice the error of the one before
        let band = |d: f32| high_band(1.0, d, 2.0, fov, false, None);
        let bands: Vec<u8> = [40.0, 12.0, 9.0, 6.0, 4.0, 3.0, 1.0, 0.0].map(band).to_vec();
        assert_eq!(bands, [0, 0, 3, 3, 2, 1, 0, 0]);
        for slot in 4..BUDGETS {
            assert!((budgets[slot] - budgets[slot - 1] * 2.0).abs() < budgets[slot - 1] * 0.01, "{slot}");
        }
        assert!(budgets[BUDGETS - 1] < budgets[2]);
        // where a version starts to be drawn (the nearest), its error is at
        // most the pixel budget on screen (less for the first ones: `lod_for`
        // pulls the near distances in)
        let focal = 1080.0 / (2.0 * 30f32.to_radians().tan());
        for b in 1..=HIGH_BANDS {
            let start = (1..4000).map(|i| i as f32 * 0.01).find(|d| band(*d) == b).expect("a distance");
            let pixels = budgets[2 + usize::from(b)] * 2.0 / start * focal;
            let least = if b == 1 { 0.4 } else { 0.6 };
            assert!(
                pixels <= LOD_REPAIR_PIXELS * 1.02 && pixels > LOD_REPAIR_PIXELS * least,
                "{b}: {pixels} px at {start} m"
            );
        }
        // the layout of before, to compare: two versions under 750 pixels
        assert_eq!([9.0f32, 4.0, 3.0].map(|d| band_of_tan(lod_tan(1.0, d, 2.0, fov), 2)), [2, 1, 0]);
        assert_eq!(band_of_tan(Some(0.3), 1), 1);
        // a screen 2,160 high keeps the pixel budget of the largest version
        let tall = lod_error_budgets(2.0, 2160.0);
        assert!((tall[3] * 2.0 - budgets[3]).abs() < budgets[3] * 0.01);
        // the medium level of an object 2 m across comes in where `lod_for` leaves the high one
        let first = (1..4000)
            .map(|i| i as f32 * 0.01)
            .find(|d| lod_for(1.0, *d, 2.0, 60f32.to_radians()) < 3)
            .expect("a distance");
        let pixels = 2.0 / first * 1080.0 / (2.0 * 30f32.to_radians().tan());
        assert!(
            (LOD_REPAIR_PIXELS / pixels - budgets[2]).abs() < budgets[2] * 0.05,
            "{pixels} px, {}",
            budgets[2]
        );
        // a taller screen and a lower factor show the levels larger
        assert!(lod_error_budgets(2.0, 2160.0)[2] < budgets[2]);
        assert!(lod_error_budgets(1.0, 1080.0)[2] < budgets[2]);
        assert!(lod_error_budgets(4.0, 1080.0)[2] > budgets[2]);
        // within its bounds whatever the view
        for (factor, height) in [(0.0, 0.0), (f32::NAN, 1080.0), (100.0, 1e9), (4.0, 1.0), (2.0, f32::NAN)] {
            for budget in lod_error_budgets(factor, height) {
                assert!((MIN_LOD_ERROR..=0.05).contains(&budget), "{factor} {height}: {budget}");
            }
            for metres in worn_error_budgets(factor, height) {
                assert!((0.0001..=0.1).contains(&metres), "{factor} {height}: {metres}");
            }
        }
    }

    /// What an avatar wears takes its level from the size of the avatar:
    /// its generated levels are given `LOD_REPAIR_PIXELS` of the avatar, in
    /// metres, and the lighter version of its high level is drawn from
    /// `WORN_NEAR`, sized for an eye `WORN_REACH` closer.
    #[test]
    fn worn_meshes_are_sized_for_their_avatar() {
        let fov = 60f32.to_radians();
        let radius = sync_plan::AVATAR_LOD_RADIUS;
        let metres = worn_error_budgets(2.0, 1080.0);
        assert!(metres[0] > metres[1] && metres[1] > metres[2] && metres[2] > metres[3]);
        // a metre is this many pixels at a metre
        let focal = 1080.0 / (2.0 * 30f32.to_radians().tan());
        // the medium level comes in where `lod_for` leaves the high one
        let first = (1..8000)
            .map(|i| i as f32 * 0.01)
            .find(|d| lod_for(radius, *d, 2.0, fov) < 3)
            .expect("a distance");
        assert!((20.0..24.0).contains(&first), "{first}");
        let pixels = metres[2] / first * focal;
        assert!((pixels - LOD_REPAIR_PIXELS).abs() < 0.03, "{pixels} px at {first} m");
        // the lighter high level: under half a millimetre a pixel up close
        let pixels = metres[3] / (WORN_NEAR - WORN_REACH) * focal;
        assert!((pixels - LOD_REPAIR_PIXELS).abs() < 1e-3, "{pixels} px");
        assert!((0.0005..0.0008).contains(&metres[3]), "{}", metres[3]);
        // drawn from `WORN_NEAR` on, where `high_far` waits for the avatar
        // to be smaller; as uploaded in a close-up
        let near = Some(WORN_NEAR);
        let far = |near| [1.0, 2.4, 2.6, 5.0, 9.0, 10.0, 20.0].map(|d| high_band(radius, d, 2.0, fov, true, near));
        assert_eq!(far(near), [0, 0, 1, 2, 2, 3, 3]);
        assert!(!high_far(radius, 3.5, 2.0, fov) && high_far(radius, 4.0, 2.0, fov));
        assert_eq!(high_band(1.0, 9.0, 2.0, fov, false, near), 3);
        // the coarser versions: sized for the distances they start at
        for band in 2..=HIGH_BANDS {
            let start = WORN_NEAR * f32::from(1u8 << (band - 1));
            let pixels = metres[2 + usize::from(band)] / (start - WORN_REACH) * focal;
            assert!((pixels - LOD_REPAIR_PIXELS).abs() < 1e-3, "{band}: {pixels} px");
            assert!(metres[2 + usize::from(band)] > metres[1 + usize::from(band)]);
        }
        // the last one comes before the medium level
        assert!(WORN_NEAR * f32::from(1u8 << (HIGH_BANDS - 1)) < first);
        // the settings move that distance, or give the close-up up; the
        // coarser versions keep theirs
        assert_eq!(far(Some(4.0)), [0, 0, 0, 2, 2, 3, 3]);
        assert_eq!(far(Some(*WORN_NEAR_BOUNDS.start())), [1, 1, 1, 2, 2, 3, 3]);
        assert_eq!(far(None), [1, 1, 1, 2, 2, 3, 3]);
        assert_eq!(far(Some(15.0)), [0, 0, 0, 0, 0, 0, 3]);
        assert!(WORN_NEAR_BOUNDS.contains(&WORN_NEAR));
        assert_eq!(high_band(1.0, 9.0, 2.0, fov, false, None), 3);
        assert_eq!(high_band(1.0, f32::NAN, 2.0, fov, false, None), 0);
        // a zoom brings the avatar closer
        assert!(!worn_far(5.0, 20f32.to_radians(), near) && worn_far(5.0, 40f32.to_radians(), near));
        assert!(!worn_far(f32::NAN, fov, near) && !worn_far(5.0, f32::NAN, near) && !worn_far(0.0, fov, near));
        assert!(!worn_far(5.0, fov, Some(f32::NAN)) && worn_far(0.0, fov, None));
        // a taller screen shows more
        assert!(worn_error_budgets(2.0, 2160.0)[3] < metres[3]);
        assert!(worn_error_budgets(4.0, 1080.0)[2] > metres[2]);
    }

    #[test]
    fn dense_skin_products_cover_the_used_prefix_across_faces() {
        let face = |vertex_count| {
            Some(MeshAlloc {
                vertex_count,
                vertex_offset: 0,
                index_count: 3,
                index_offset: 0,
            })
        };
        let bound = |joint| animesh::JointBounds {
            joint,
            min: Vec3::ZERO,
            max: Vec3::ONE,
        };
        let mut geom = GpuGeom {
            faces: vec![face(32768), None],
            min: Vec3::ZERO,
            max: Vec3::ONE,
            joint_bounds: vec![bound(2)],
            pick_faces: Vec::new(),
        };
        assert_eq!(geom.prepared_joints(206), None);
        geom.faces.push(face(32768));
        assert_eq!(geom.prepared_joints(206), Some(3));
        assert_eq!(geom.prepared_joints(2), None);
        geom.joint_bounds = vec![bound(0)];
        assert_eq!(geom.prepared_joints(1), Some(1));
        geom.joint_bounds = vec![bound(255), bound(0)];
        assert_eq!(geom.prepared_joints(256), Some(256));
        assert_eq!(geom.prepared_joints(257), None);
        geom.joint_bounds = vec![bound(0), bound(10), bound(6)];
        assert_eq!(geom.prepared_joints(206), Some(11));
        geom.faces = vec![face(1024)];
        assert_eq!(geom.prepared_joints(206), Some(11));
        assert_eq!(geom.prepared_joints(12), Some(11));
        geom.joint_bounds.push(bound(205));
        assert_eq!(geom.prepared_joints(206), None);
        geom.faces = vec![face(206 * 48)];
        assert_eq!(geom.prepared_joints(206), Some(206));
        geom.joint_bounds.clear();
        assert_eq!(geom.prepared_joints(12), None);
    }

    /// At exit the geometries are let go, not freed on the main thread (the
    /// count would fall back to the test's own copy).
    #[test]
    fn the_scene_lets_go_of_its_geometries_at_exit() {
        let mut scene = Scene::new(std::env::temp_dir(), Arc::new(AvatarLibrary::load()));
        let geom = Arc::new(GpuGeom {
            faces: vec![None],
            min: Vec3::ZERO,
            max: Vec3::ONE,
            joint_bounds: Vec::new(),
            pick_faces: Vec::new(),
        });
        scene.geom_insert(
            GeomKey::Mesh {
                id: Uuid::from_u128(0x2894),
                lod: 0,
                alt: 0,
            },
            GeomState::Ready(geom.clone()),
        );
        assert_eq!(Arc::strong_count(&geom), 2);
        scene.leak_at_exit();
        drop(scene);
        assert_eq!(Arc::strong_count(&geom), 2, "left behind, not freed");
    }

    #[test]
    fn hud_damping_distance_does_not_use_the_world_camera() {
        let mut scene = Scene::new(std::env::temp_dir(), Arc::new(AvatarLibrary::load()));
        scene.gpu.push(ObjGpu {
            hud: true,
            center: Vec3::ZERO,
            ..Default::default()
        });
        for eye in [Vec3::new(2.0, 0.0, 0.0), Vec3::new(200.0, 200.0, 4000.0)] {
            scene.last_cull = Some(CullView::new(Mat4::IDENTITY, eye, 1080.0, 1.0));
            assert_eq!(scene.drawable_damping_view(0).unwrap().distance_squared, 1.0);
        }
        scene.gpu[0].hud = false;
        scene.last_cull = Some(CullView::new(Mat4::IDENTITY, Vec3::X * 2.003, 1080.0, 1.0));
        assert_eq!(scene.drawable_damping_view(0).unwrap().distance_squared, 4.0);
    }

    #[test]
    fn transparent_drawables_keep_their_spatial_visibility_for_damping() {
        // LLDrawable::isVisible / LLPipeline::stateSort mark the spatial
        // entry/group visible before classifying its faces. An alpha-zero
        // prim can still carry visible children, particles or floating text.
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        scene.last_cull = Some(CullView::new(Mat4::IDENTITY, Vec3::NEG_Z * 4.0, 1080.0, 1.0));
        scene.gpu.push(ObjGpu {
            center: Vec3::Z * 0.5,
            radius: 0.2,
            built_faces: 3,
            ..Default::default()
        });
        assert!(scene.gpu[0].faces.is_empty(), "transparent geometry has no draw records");
        assert!(scene.drawable_damping_view(0).unwrap().visible);
        scene.gpu[0].center.x = 10.0;
        assert!(!scene.drawable_damping_view(0).unwrap().visible, "outside the view");
        scene.gpu[0].center.x = 0.0;
        scene.gpu[0].hidden = true;
        assert!(!scene.drawable_damping_view(0).unwrap().visible, "explicitly hidden");
        scene.gpu[0].hidden = false;
        scene.gpu[0].parcel_hidden = true;
        assert!(!scene.drawable_damping_view(0).unwrap().visible, "hidden parcel");
    }

    #[test]
    fn a_transparent_root_keeps_its_drawable_transition_through_the_scene() {
        let avatars = Arc::new(AvatarLibrary::load());
        let mut world = World::new(avatars.clone());
        let mut fixture = None;
        for event in crate::demo::events() {
            if let NetEvent::ObjectUpdates { handle, objects } = &event
                && fixture.is_none()
            {
                fixture = objects
                    .iter()
                    .find(|o| o.parent_id == 0 && o.pcode == 9)
                    .cloned()
                    .map(|o| (*handle, o));
            }
            world.apply(event);
        }
        let (region, mut report) = fixture.expect("demo volume");
        report.local_id = 9_100_001;
        report.full_id = Uuid::from_u128(9_100_001);
        report.position = Vec3::Z * 0.5;
        report.rotation = Quat::IDENTITY;
        report.scale = Vec3::new(0.2967051, 0.2967051, 0.16);
        report.velocity = Vec3::ZERO;
        report.acceleration = Vec3::ZERO;
        report.angular_velocity = Vec3::ZERO;
        let start = Instant::now();
        let root = world.objects.upsert_at(region, report.clone(), Some(start), start);
        let mut child_report = report.clone();
        child_report.local_id += 1;
        child_report.full_id = Uuid::from_u128(9_100_002);
        child_report.parent_id = report.local_id;
        child_report.position = Vec3::X * 0.1;
        let child = world.objects.upsert_at(region, child_report.clone(), Some(start), start);
        let origin = Scene::object_transform(&world, root, start, 0).unwrap().0;
        let mut scene = Scene::new(Default::default(), avatars);
        scene.gpu.resize_with(world.objects.slots.len(), Default::default);
        scene.gpu[root] = ObjGpu {
            center: origin,
            radius: 0.2245,
            built_faces: 3,
            ..Default::default()
        };
        scene.last_cull = Some(CullView::new(
            Mat4::from_scale(Vec3::splat(0.1)) * Mat4::from_translation(-origin),
            origin - Vec3::Z * 4.13,
            1080.0,
            1.0,
        ));

        // The live trace: a 1.5292969 m horizontal report with zero motion,
        // a 16.604 ms render step, then a terse physical fall 45 ms later.
        // Include rotation/scale to exercise their shared visibility gate.
        let old_size = report.scale;
        report.position.y += 1.5292969;
        report.rotation = Quat::from_rotation_z(0.5);
        report.scale *= 1.5;
        world.objects.upsert_at(region, report.clone(), Some(start), start);
        let dt = 0.016604;
        let k = 1.0 - 2.0_f32.powf(-dt / 0.06);
        world.objects.damp_drawables(dt, |_| false, |idx| scene.drawable_damping_view(idx));
        let expected_rotation = Quat::from_xyzw(0.0, 0.0, k * (0.25_f32).sin(), 1.0 + k * ((0.25_f32).cos() - 1.0)).normalize();
        let expected_position = origin + Vec3::Y * (1.5292969 * k);
        let shown = Scene::object_transform(&world, root, start, 0).unwrap();
        assert!(
            shown.0.distance(expected_position) < 1e-4,
            "transition snapped: {:?}",
            shown.0 - origin
        );
        assert!(shown.1.angle_between(expected_rotation) < 1e-3);
        assert!(
            world
                .objects
                .get(root)
                .unwrap()
                .visual_scale()
                .distance(old_size.lerp(report.scale, k))
                < 1e-5
        );
        let child_shown = Scene::object_transform(&world, child, start, 0).unwrap();
        assert!(
            child_shown
                .0
                .distance(expected_position + expected_rotation * child_report.position)
                < 1e-4
        );

        let falling = start + std::time::Duration::from_millis(45);
        world.objects.apply_terse_at(
            root,
            &aurora_net::objects::TerseUpdate {
                local_id: report.local_id,
                state: 0,
                is_avatar: false,
                position: report.position + Vec3::new(0.0040130615, 0.0, -0.005086899),
                velocity: Vec3::new(0.087890625, 0.0, -0.115234375),
                acceleration: Vec3::new(2.030304, 0.0, -2.5771866),
                rotation: report.rotation,
                angular_velocity: Vec3::ZERO,
                texture_entry: None,
                foot_plane: None,
            },
            Some(falling),
            falling,
        );
        assert!(Scene::object_transform(&world, root, falling, 0).unwrap().0.distance(shown.0) < 1e-4);
        world.objects.damp_drawables(dt, |_| false, |idx| scene.drawable_damping_view(idx));
        let next = Scene::object_transform(&world, root, falling, 0).unwrap().0;
        assert!(next.y > shown.0.y && next.y < origin.y + 1.5292969 - 0.1);
    }

    #[test]
    fn a_face_built_again_keeps_the_record_it_had() {
        // the two faces of an object, in the records 7 and 9
        let mut had = vec![(0u8, 7u32), (1, 9)];
        // built again in their order, each takes its own back (handed out
        // again from the free list, they came back swapped)
        assert_eq!(kept_record(&mut had, 0), Some(7));
        assert_eq!(kept_record(&mut had, 1), Some(9));
        assert!(had.is_empty());
        // a face not drawn any more leaves its record to be freed, and a
        // face drawn for the first time has none
        let mut had = vec![(0u8, 7u32), (1, 9), (3, 4)];
        assert_eq!(kept_record(&mut had, 3), Some(4));
        assert_eq!(kept_record(&mut had, 2), None);
        assert_eq!(kept_record(&mut had, 0), Some(7));
        assert_eq!(had, vec![(1, 9)]);
    }

    #[test]
    fn saved_material_local_maps_rebuild_the_object_after_local_slot_restoration() {
        let avatars = Arc::new(AvatarLibrary::load());
        let mut world = World::new(avatars.clone());
        for event in crate::demo::events() {
            world.apply(event);
        }
        let objects: Vec<_> = world
            .objects
            .iter()
            .filter(|(_, o)| !o.is_avatar())
            .take(2)
            .map(|(idx, _)| idx)
            .collect();
        let id = Uuid::from_u128(900);
        let asset = Uuid::from_u128(901);
        let material = aurora_assets::PbrMaterial {
            base_color_texture: Some(id),
            ..Default::default()
        };
        let bytes = material.encode_asset().expect("saved material");
        let loaded = aurora_assets::parse_material_asset(&bytes).expect("reopened material");
        let mut scene = Scene::new(std::env::temp_dir(), avatars);
        scene.materials.insert(asset, loaded);
        scene.gpu.resize_with(world.objects.slots.len(), Default::default);
        scene.gpu[objects[0]].tex_ids = vec![scene.materials.get(&asset).expect("material").base_color_texture.expect("local ID")];
        scene.gpu[objects[1]].tex_ids = vec![Uuid::from_u128(902)];
        for &idx in &objects {
            let object = world.objects.get_mut_untracked(idx).expect("object");
            object.material_dirty = false;
            object.render.needs_records = false;
        }
        scene.textures.register_local_image(id, 20, AlphaKind::Opaque, false);
        scene.textures.register_local_image(id, 30, AlphaKind::Opaque, false);
        scene.rebuild_reslotted(&mut world);
        assert!(world.objects.get(objects[0]).expect("material user").render.needs_records);
        assert!(!world.objects.get(objects[1]).expect("unrelated object").render.needs_records);
        assert_eq!(
            scene.materials.get(&asset).expect("material unchanged").base_color_texture,
            Some(id)
        );
    }

    #[test]
    fn texture_animation_moves_its_face_or_every_face_for_all_sides() {
        // ALL_SIDES (and any negative face) animates every face.
        assert!((0..8).all(|fi| tex_anim_targets(-1, fi)));
        // A face in range animates that face alone.
        assert!(tex_anim_targets(2, 2));
        assert!(!tex_anim_targets(2, 0));
        // A face the object does not have (face 2 on a one-face mesh)
        // animates nothing: face 0 stays still, as in the Legacy Viewer.
        assert!((0..1).all(|fi| !tex_anim_targets(2, fi)));
    }

    #[test]
    fn a_still_frame_is_drawn_from_the_texture_entry_alone() {
        let clock = aurora_render::tex_anim::AnimClock::new(Instant::now());
        let mut world = World::new(Arc::new(avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let idx = world
            .objects
            .index_of(&crate::world::objects::ObjKey {
                region: crate::demo::HANDLE,
                local_id: 101,
            })
            .expect("a demo prim");
        let o = world.objects.get_mut_untracked(idx).expect("a demo prim");
        for (rate, animated) in [(0.0, false), (f32::NAN, false), (1.0, true)] {
            o.tex_anim = Some(aurora_net::objects::TextureAnim {
                mode: 1,
                face: -1,
                size_x: 4,
                size_y: 4,
                rate,
                ..Default::default()
            });
            assert_eq!(tex_anim_record(o, 0, &TextureFace::default(), clock).is_some(), animated);
        }
        // its relief follows the texture, but for a map left as it is
        let diffuse = ([0.25, 0.25, 0.125, -0.125], 0.5);
        assert_eq!(still_frame_map(([0.25, 0.25, -0.375, 0.375], 0.0), diffuse), diffuse);
        assert_eq!(still_frame_map(([1.0, 1.0, 0.0, 0.0], 0.25), diffuse), diffuse);
        let plain = ([1.0, 1.0, 0.0, 0.0], 0.0);
        assert_eq!(still_frame_map(plain, diffuse), plain);
    }

    #[test]
    fn a_geometry_built_twice_keeps_the_one_drawn() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let key = GeomKey::Tree { species: 3, lod: 1 };
        // a first arrival is uploaded: nothing there, or still pending
        // (asked for again after `geom_gc` collected it), or failed before
        assert!(!scene.geom_drawn(&key));
        scene.geom_insert(GeomKey::Tree { species: 2, lod: 1 }, GeomState::Pending);
        let other_pending = scene.geom_pending;
        scene.geometry_failed(key, 0);
        assert!(!scene.geoms.contains_key(&key));
        scene.geom_insert(key, GeomState::Pending);
        assert!(!scene.geom_drawn(&key));
        assert_eq!(scene.geom_pending, other_pending + 1);
        scene.geometry_failed(key, 0);
        assert!(scene.geom_failed(&key));
        assert!(!scene.geom_drawn(&key));
        assert_eq!(scene.geom_pending, other_pending);
        scene.geometry_failed(key, 0);
        assert_eq!(scene.geom_pending, other_pending);
        // the second job's copy is dropped: the objects bound to the first
        // one draw from its arena ranges, which must stay theirs
        let drawn = MeshAlloc {
            vertex_offset: 40,
            vertex_count: 8,
            index_offset: 96,
            index_count: 12,
        };
        scene.geom_insert(
            key,
            GeomState::Ready(Arc::new(GpuGeom {
                faces: vec![Some(drawn)],
                min: Vec3::ZERO,
                max: Vec3::ONE,
                joint_bounds: Vec::new(),
                pick_faces: Vec::new(),
            })),
        );
        assert!(scene.geom_drawn(&key));
        let ready = scene.geom_ready(&key).unwrap();
        scene.geometry_failed(key, 0);
        assert_eq!(scene.geom_pending, other_pending);
        let kept = scene.geom_ready(&key).expect("the geometry drawn stays");
        assert!(Arc::ptr_eq(&ready, &kept));
        assert_eq!(kept.faces, vec![Some(drawn)]);
    }

    #[test]
    fn bakes_replace_placeholders_only_on_worn_non_hud_non_animesh_objects() {
        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        for e in crate::demo::events().into_iter().chain(crate::demo::animesh_events()) {
            w.apply(e);
        }
        let index = |local: u32| {
            w.objects
                .iter()
                .find(|(_, o)| o.key.local_id == local)
                .map(|(i, _)| i)
                .expect("fixture object")
        };
        let avatar = index(9001);
        let wearer = Some((w.objects.get(avatar).expect("avatar").full_id, avatar));
        // a rigged mesh worn by the avatar takes its bakes, not on a HUD
        assert_eq!(Scene::bake_wearer(&w, index(9100), false), wearer);
        assert_eq!(Scene::bake_wearer(&w, index(9100), true), None);
        // an animesh, worn (9203) or on the ground (9200, 9202), has none
        for animesh in [9203, 9200, 9202] {
            assert_eq!(Scene::bake_wearer(&w, index(animesh), false), None, "{animesh}");
        }
        // nor has an ordinary object on the ground
        let ground = w
            .objects
            .iter()
            .find(|(_, o)| o.parent_id == 0 && !o.is_avatar() && o.extra.extended_mesh_flags.is_none())
            .map(|(i, _)| i)
            .expect("ground object");
        assert_eq!(Scene::bake_wearer(&w, ground, false), None);
    }

    #[test]
    fn simplified_material_keeps_base_colour_and_coverage() {
        let mut scene = Scene::new(std::env::temp_dir(), Arc::new(AvatarLibrary::load()));
        let mut original = aurora_assets::PbrMaterial {
            base_color_texture: Some(Uuid::from_u128(1)),
            base_color_factor: [0.1, 0.2, 0.3, 0.4],
            normal_texture: Some(Uuid::from_u128(2)),
            metallic_roughness_texture: Some(Uuid::from_u128(3)),
            emissive_texture: Some(Uuid::from_u128(4)),
            emissive_factor: [0.2; 3],
            alpha_mode: aurora_assets::AlphaMode::Mask,
            alpha_cutoff: 0.31,
            double_sided: true,
            ..Default::default()
        };
        original.transforms[0].rotation = 0.3;
        let mut displayed = original.clone();
        scene.display_material(&mut displayed);
        assert_eq!(displayed, original);
        scene.pbr_enabled = false;
        scene.display_material(&mut displayed);
        assert_eq!(
            displayed,
            aurora_assets::PbrMaterial {
                normal_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                emissive_factor: [0.0; 3],
                metallic_factor: 0.0,
                roughness_factor: 1.0,
                ..original
            }
        );
    }

    #[test]
    fn pbr_bom_mask_uses_material_maps_and_face_overrides() {
        let avatars = Arc::new(AvatarLibrary::load());
        let mut world = World::new(avatars.clone());
        for event in crate::demo::events() {
            world.apply(event);
        }
        let att = world.objects.iter().find(|(_, o)| o.key.local_id == 9100).map(|(i, _)| i).unwrap();
        let (_, avatar) = Scene::wearer_avatar(&world, att).unwrap();
        let asset = Uuid::from_u128(1793);
        let object = world.objects.get_mut(att).unwrap();
        object.extra.render_materials = (0..aurora_prim::te::MAX_TES).map(|face| (face as u8, asset)).collect();
        let mut te = object.te.as_deref().unwrap().clone();
        for face in &mut te.faces {
            face.texture = avatar::BAKES[3].2;
        }
        object.te = Some(Arc::new(te));
        let key = object.key;
        let mut scene = Scene::new(std::env::temp_dir(), avatars);
        let maps = [avatar::BAKES[0], avatar::BAKES[1], avatar::BAKES[2], avatar::BAKES[8]];
        scene.materials.insert(
            asset,
            aurora_assets::PbrMaterial {
                base_color_texture: Some(maps[0].2),
                normal_texture: Some(maps[1].2),
                metallic_roughness_texture: Some(maps[2].2),
                emissive_texture: Some(maps[3].2),
                ..Default::default()
            },
        );
        let legacy_mask = 1u64 << avatar::BAKES[3].0;
        let expected = maps.iter().fold(legacy_mask, |mask, (slot, _, _)| mask | (1u64 << slot));
        assert_eq!(scene.bom_mask(&world, avatar), expected);
        scene.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        scene.gpu[att].material_ids.push(asset);
        scene.gpu[avatar].is_avatar = true;
        let object = world.objects.get_mut_untracked(att).unwrap();
        object.material_dirty = false;
        object.render.needs_records = false;
        scene.set_pbr_enabled(&mut world, false);
        assert!(scene.bom_stale.remove(&avatar));
        let object = world.objects.get(att).unwrap();
        assert!(object.material_dirty);
        assert!(object.render.needs_records);
        assert_eq!(scene.bom_mask(&world, avatar), legacy_mask | (1u64 << maps[0].0));
        scene.set_pbr_enabled(&mut world, true);
        assert!(scene.bom_stale.remove(&avatar));
        assert_eq!(scene.bom_mask(&world, avatar), expected);
        let override_ = aurora_assets::material::PbrOverride {
            textures: [aurora_assets::material::OVERRIDE_NULL_UUID; 4],
            ..Default::default()
        };
        let faces = world.objects.get(att).unwrap().te.as_ref().unwrap().faces.len();
        world
            .gltf_overrides
            .insert(key, (0..faces).map(|face| (face as u8, override_.clone())).collect());
        assert_eq!(
            scene.bom_mask(&world, avatar),
            legacy_mask,
            "removed PBR maps preserve the legacy texture-entry visibility"
        );
        world.gltf_overrides.remove(&key);
        let object = world.objects.get_mut(att).unwrap();
        object.extra.render_materials = vec![(0, Uuid::nil()), (0, asset), (1, asset), (255, asset)];
        object.render.blinn_phong_faces = 1 << 1;
        assert_eq!(scene.bom_mask(&world, avatar), legacy_mask, "first entry, preview and bounds");
        let object = world.objects.get_mut(att).unwrap();
        object.render.blinn_phong_faces = 0;
        object
            .render
            .local_appearance
            .insert(Some(1), crate::world::objects::LocalAppearance::Texture(maps[2].2));
        assert_eq!(
            scene.bom_mask(&world, avatar),
            legacy_mask | (1 << maps[2].0),
            "local texture replaces PBR"
        );
        world.objects.get_mut(att).unwrap().render.local_appearance.clear();
        assert_eq!(scene.bom_mask(&world, avatar), expected);
        // a local mesh preview draws its own material, with no bake maps
        let local = Uuid::from_u128(1794);
        scene.materials.insert(local, aurora_assets::PbrMaterial::default());
        let object = world.objects.get_mut(att).unwrap();
        object.render.local_volume = Some(Box::new(object.volume));
        object.render.local_mesh_materials = Some(vec![Some(local); faces].into());
        assert_eq!(
            scene.bom_mask(&world, avatar),
            legacy_mask,
            "the preview's material, not the simulator's"
        );
    }

    #[test]
    fn bake_slots_found_beforehand_are_those_of_the_avatars_due() {
        let avatars = Arc::new(AvatarLibrary::load());
        let mut world = World::new(avatars.clone());
        for event in crate::demo::events() {
            world.apply(event);
        }
        let att = world.objects.iter().find(|(_, o)| o.key.local_id == 9100).map(|(i, _)| i).unwrap();
        let (_, avatar) = Scene::wearer_avatar(&world, att).unwrap();
        let object = world.objects.get_mut(att).unwrap();
        let mut te = object.te.as_deref().unwrap().clone();
        for face in &mut te.faces {
            face.texture = avatar::BAKES[3].2;
        }
        object.te = Some(Arc::new(te));
        let mut scene = Scene::new(std::env::temp_dir(), avatars);
        scene.gpu.resize_with(world.objects.slots.len(), ObjGpu::default);
        let full = |idx| (idx, Plan::Full { xf: None, interim: None });
        // (the sweep's turn of the avatar, and a frame that is not)
        let sweep = (BOM_SWEEP_FRAMES - avatar % BOM_SWEEP_FRAMES) % BOM_SWEEP_FRAMES;
        scene.frame = (sweep + 1) as u32;
        // never synced: the avatar's own, what its sync would find; none
        // for what it wears
        let found = scene.bom_masks_due(&world, &[full(avatar), full(att)]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found.get(&avatar), Some(&(1u64 << avatar::BAKES[3].0)));
        assert_eq!(found[&avatar], scene.bom_mask(&world, avatar));
        // synced, nothing it wears changed: not looked at again
        scene.gpu[avatar].is_avatar = true;
        assert!(scene.bom_masks_due(&world, &[full(avatar)]).is_empty());
        // something it wears changed (and stays to be forgotten by its sync)
        scene.bom_stale.insert(avatar);
        assert!(scene.bom_masks_due(&world, &[full(avatar)]).contains_key(&avatar));
        assert!(scene.bom_stale.contains(&avatar));
        // or its turn of the sweep
        scene.bom_stale.clear();
        scene.frame = sweep as u32;
        assert!(scene.bom_masks_due(&world, &[full(avatar)]).contains_key(&avatar));
    }

    #[test]
    fn first_person_visibility_uses_attachment_roots_and_preserves_huds_and_other_avatars() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        let events = crate::demo::first_person_visibility_events();
        let handle = match &events[0] {
            NetEvent::ObjectUpdates { handle, .. } => *handle,
            _ => unreachable!(),
        };
        world.apply(NetEvent::MainRegionChanged { handle });
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![crate::demo::action_avatar(false)],
        });
        for event in events {
            world.apply(event);
        }
        let own = world.objects.index_of_uuid(&world.agent_id).unwrap();
        let mut scene = Scene::new(Default::default(), lib);
        scene.agent_idx = Some(own);
        let body = ObjGpu {
            is_avatar: true,
            ..Default::default()
        };
        let other = own + world.objects.len() + 1;
        for mode in [None, Some(false), Some(true), None] {
            scene.set_first_person(mode);
            assert_eq!(scene.first_person_object_visible(own, &body), mode != Some(false));
            assert!(scene.first_person_object_visible(other, &body));
            for (id, hidden) in [(29_001, true), (29_002, true), (29_003, false), (29_004, true)] {
                let idx = world.objects.index_of_uuid(&crate::demo::action_id(id)).unwrap();
                assert_eq!(Scene::attachment_first_person_hidden(&world, idx), hidden);
                let attachment = ObjGpu {
                    owner_avatar: Some(own),
                    first_person_hidden: hidden,
                    rigged: true,
                    ..Default::default()
                };
                assert_eq!(
                    scene.first_person_object_visible(idx, &attachment),
                    mode.is_none() || mode == Some(true) && !hidden
                );
                let rigid = ObjGpu {
                    rigged: false,
                    ..attachment
                };
                assert_eq!(
                    scene.first_person_object_visible(idx, &rigid),
                    mode.is_none() || mode == Some(true) && !hidden
                );
                let other_attachment = ObjGpu {
                    owner_avatar: Some(other),
                    ..rigid
                };
                assert!(scene.first_person_object_visible(idx, &other_attachment));
                let hud = ObjGpu {
                    hud: true,
                    owner_avatar: Some(own),
                    first_person_hidden: hidden,
                    ..Default::default()
                };
                assert!(scene.first_person_object_visible(idx, &hud));
            }
        }
    }

    #[test]
    fn a_worn_prim_changing_has_its_wearers_bake_slots_looked_at_again() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        for ev in crate::demo::events()
            .into_iter()
            .chain(crate::demo::cloud_self_events(&lib.shape_params))
        {
            world.apply(ev);
        }
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        let own = world.objects.index_of_uuid(&world.agent_id).expect("demo agent");
        let key = world.objects.get(own).expect("avatar").key;
        let worn = world.objects.children_of(&key)[0];
        // the avatar itself moving: nothing it wears changed
        scene.note_worn_change(&world, own);
        assert!(scene.bom_stale.is_empty());
        scene.note_worn_change(&world, worn);
        assert!(scene.bom_stale.contains(&own));
        // a prim on the ground has no wearer
        scene.bom_stale.clear();
        let ground = (0..world.objects.slots.len())
            .find(|&i| world.objects.get(i).is_some_and(|o| !o.is_avatar() && o.parent_id == 0))
            .expect("a prim on the ground");
        scene.note_worn_change(&world, ground);
        assert!(scene.bom_stale.is_empty());
    }

    #[test]
    fn zero_subtype_sculpt_selects_map_geometry_for_every_lod() {
        use aurora_prim::params::*;
        let mut update = crate::demo::action_avatar(false);
        update.pcode = LL_PCODE_VOLUME;
        update.volume.path.curve_type = LL_PCODE_PATH_CIRCLE;
        update.volume.profile.curve_type = LL_PCODE_PROFILE_CIRCLE;
        let map = Uuid::from_u128(587);
        for flags in [
            0,
            LL_SCULPT_FLAG_INVERT,
            LL_SCULPT_FLAG_MIRROR,
            LL_SCULPT_FLAG_INVERT | LL_SCULPT_FLAG_MIRROR,
        ] {
            update.volume.sculpt = Some(SculptParams {
                texture: map,
                sculpt_type: flags,
            });
            update.extra.sculpt = update.volume.sculpt;
            let mut object = Object::from_update(1, update.clone());
            for lod in 0..4 {
                assert!(matches!(Scene::object_geom_key(&object, lod), Some(GeomKey::Sculpt { lod: level, .. }) if level == lod));
            }
            object.volume.path.curve_type = LL_PCODE_PATH_FLEXIBLE;
            object.extra.flexible = Some(aurora_prim::extra::FlexibleParams {
                softness: 1,
                tension: 1.0,
                air_friction: 1.0,
                gravity: 0.0,
                wind_sensitivity: 0.0,
                user_force: Vec3::ZERO,
            });
            assert!(!object.is_flexible(), "stale flexible fields cannot override an active sculpt");
            assert!(matches!(Scene::object_geom_key(&object, 3), Some(GeomKey::Sculpt { .. })));
        }
        update.volume.sculpt = None;
        assert!(matches!(
            Scene::object_geom_key(&Object::from_update(1, update.clone()), 3),
            Some(GeomKey::Prim { .. })
        ));
        update.volume.sculpt = Some(SculptParams {
            texture: map,
            sculpt_type: LL_SCULPT_TYPE_MESH,
        });
        assert_eq!(
            Scene::object_geom_key(&Object::from_update(1, update), 3),
            Some(GeomKey::Mesh { id: map, lod: 3, alt: 0 })
        );
    }

    /// Its map would leave the memory while something stands in for it.
    #[test]
    fn a_sculpt_keeps_the_map_that_it_waits_for() {
        let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
        let (map, picture) = (Uuid::from_u128(1), Uuid::from_u128(2));
        // (a face may wear its map too)
        for worn in [false, true] {
            scene.textures.test_used(map, 1 + u32::from(worn), None);
            scene.textures.test_used(picture, 1, None);
            let mut g = ObjGpu {
                sculpt_wait: Some(map),
                tex_ids: if worn { vec![map] } else { Vec::new() },
                ..Default::default()
            };
            scene.give_back(&mut g, vec![map, picture]);
            assert_eq!(g.tex_ids, [map]);
            assert!(scene.textures.is_wanted(&map) && !scene.textures.is_wanted(&picture));
            // it has its own shape
            g.sculpt_wait = None;
            let had = std::mem::take(&mut g.tex_ids);
            scene.give_back(&mut g, had);
            assert!(g.tex_ids.is_empty() && !scene.textures.is_wanted(&map));
        }
    }

    /// The first bytes of a map whose rest does not come give a blurred shape,
    /// and nothing the sphere.
    #[test]
    fn what_came_of_a_map_stands_in_for_its_shape() {
        use aurora_prim::params::*;
        let mut update = crate::demo::action_avatar(false);
        update.pcode = LL_PCODE_VOLUME;
        update.volume.path.curve_type = LL_PCODE_PATH_CIRCLE;
        update.volume.profile.curve_type = LL_PCODE_PROFILE_CIRCLE;
        let sculpt = SculptParams {
            texture: Uuid::from_u128(587),
            sculpt_type: LL_SCULPT_TYPE_PLANE,
        };
        update.volume.sculpt = Some(sculpt);
        let object = Object::from_update(1, update);
        // a slope
        let map = Arc::new(jobs::SculptMap {
            width: 16,
            height: 16,
            components: 3,
            pixels: (0..=255u8).flat_map(|i| [i % 16 * 17, i / 16 * 17, i]).collect(),
        });
        let detail = aurora_prim::volume::DETAIL_SCALES[3];
        let blurred = aurora_prim::generate_sculpt(&object.volume, detail, 16, 16, 3, &map.pixels).surface_area;
        let sphere = aurora_prim::sculpt_placeholder(&object.volume, detail).surface_area;
        assert!((blurred - sphere).abs() > 0.1, "{blurred} {sphere}");
        for (came, expected) in [(false, sphere), (true, blurred)] {
            let mut scene = Scene::new(Default::default(), Arc::new(AvatarLibrary::load()));
            scene.textures.test_used(sculpt.texture, 1, Some(2));
            if came {
                scene.textures.on_job(JobResult::Texture {
                    id: sculpt.texture,
                    discard: 2,
                    from: 600,
                    mips: Vec::new(),
                    staged: None,
                    alpha: AlphaKind::Opaque,
                    alpha_channel: false,
                    pick_mask: None,
                    sculpt: Some((map.clone(), false)),
                });
            }
            assert!(scene.textures.sculpt_map(&sculpt.texture).is_none());
            let part = scene.textures.sculpt_part_number(&sculpt.texture);
            assert_eq!(part > 0, came);
            let key = GeomKey::SculptPlaceholder { hash: 1, lod: 3, part };
            assert!(!scene.request_geom(key, &object, || unreachable!("no mesh")));
            let wait = std::time::Duration::from_secs(20);
            let mut results = std::iter::from_fn(|| scene.job_rx.recv_timeout(wait).ok());
            let area = results.find_map(|made| match made {
                JobResult::Geometry { key: of, area, .. } if of == key => Some(area),
                _ => None,
            });
            assert_eq!(area, Some(expected), "{came}");
        }
    }

    /// Inspect's 3D of someone far away: an impostor keeps its pose between two
    /// pictures, or past the draw distance, unless it is watched.
    #[test]
    fn a_watched_impostor_is_posed_every_frame() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        world.agent_id = Uuid::from_u128(0xA6);
        world.apply(NetEvent::MainRegionChanged { handle: 1 });
        world.apply(NetEvent::ObjectUpdates {
            handle: 1,
            objects: vec![crate::demo::action_avatar(false)],
        });
        let far = crate::demo::DEMO_AGENT;
        let idx = world.objects.index_of_uuid(&far).expect("avatar");
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        scene.palette_base(far);
        let start = Instant::now();
        let mut posed = |scene: &mut Scene, ms: u64| {
            scene.far_avatars.insert(
                idx,
                impostors::Far {
                    idx,
                    record: u32::MAX,
                    center: Vec3::ZERO,
                    distance: 50.0,
                    in_view: false,
                    silhouette: false,
                },
            );
            scene.update_poses(&mut world, Vec3::ZERO, start + std::time::Duration::from_millis(ms));
            scene.stats.posed
        };
        assert_eq!(posed(&mut scene, 0), 1);
        assert_eq!(posed(&mut scene, 16), 0, "it keeps its pose");
        scene.watched.insert(far);
        assert_eq!([posed(&mut scene, 32), posed(&mut scene, 48)], [1, 1]);
        // out of the draw distance too
        scene.gpu.resize_with(idx + 1, Default::default);
        scene.gpu[idx].center = Vec3::splat(10_000.0);
        assert_eq!(posed(&mut scene, 64), 1);
        scene.watched.clear();
        assert_eq!(posed(&mut scene, 80), 0);
    }

    #[test]
    fn gliding_body_and_skeleton_use_the_values_of_their_own_step() {
        use std::time::Duration;

        let (mut world, [idx, _, _]) = posed_attachment();
        let id = world.objects.get(idx).unwrap().full_id;
        let lib = world.avatar_lib.clone();
        let mut scene = Scene::new(Default::default(), lib.clone());
        scene.palette_base(id);
        let start = Instant::now();
        let params = &lib.shape_params;
        let from = params.values_with(&[(33, 0.1), (80, 0.0)]);
        let to = params.values_with(&[(33, 0.9), (80, 1.0)]);
        world.shape_tweens.start(id, from, to, start);
        for ms in [0, 40, 100, 160, 200, 320, 400, 640, 700] {
            let now = start + Duration::from_millis(ms);
            let expected = params.shape(world.visual_params(&id).unwrap_or(&[]), &lib.rig);
            scene.update_poses(&mut world, Vec3::ZERO, now);
            world.objects.take_touched(&mut Vec::new());
            let base = &scene.skeletons[&id].base;
            assert_eq!(base.local_pos, expected.local_pos);
            assert_eq!(base.scale, expected.scale);
            // The application advances before the body is synchronized.
            world.shape_tweens.step(now);
            let mut shown = params.effective_weights(world.visual_params(&id).unwrap_or(&[]));
            shown.insert(default_motions::RELAXED_HANDS, 1.0);
            assert_eq!(scene.body_part_weights(&world, id), shown);
            // An extra appearance change before poses invalidates this step.
            if ms == 160 {
                world.shape_tweens.step(now + Duration::from_millis(20));
            }
        }
    }

    #[test]
    fn attachment_poses_follow_their_owner_through_holds_and_palette_reuse() {
        use std::time::Duration;

        let lib = Arc::new(AvatarLibrary::load());
        let rig = lib.rig.clone();
        let mut world = World::new(lib.clone());
        let mut scene = Scene::new(Default::default(), lib.clone());
        // Enough jobs to use the parallel path, with distinct shapes.
        // The last resident starts without a palette.
        let ids: [Uuid; 11] = std::array::from_fn(|i| Uuid::from_u128(0xa600 + i as u128));
        let waiting = ids[10];
        world.agent_id = ids[0];
        world.apply(NetEvent::MainRegionChanged { handle: 1 });
        for (i, &id) in ids.iter().enumerate() {
            let mut avatar = crate::demo::action_avatar(false);
            avatar.full_id = id;
            avatar.local_id += i as u32;
            world.objects.upsert(1, avatar);
            world.apply(NetEvent::Appearance(aurora_net::AvatarAppearance {
                avatar_id: id,
                texture_entry: None,
                visual_params: lib.shape_params.values_with(&[(33, i as f32 * 0.1)]),
                cof_version: 1,
                appearance_version: 1,
                hover_height: 0.0,
                attachments: Vec::new(),
            }));
            if id != waiting {
                scene.palette_base(id);
            }
        }
        let start = Instant::now();
        let frame = |scene: &mut Scene, world: &mut World, ms: u64, count: usize| {
            scene.update_poses(world, Vec3::ZERO, start + Duration::from_millis(ms));
            assert_eq!(world.avatar_poses.len(), count);
            // Reference the final palette by owner, independent of job order.
            for (id, pose) in &world.avatar_poses {
                let base = scene.palette_of(id).expect("pose without a palette") as usize;
                assert_eq!(pose.len(), rig.len());
                for (j, (&got, &inv)) in pose.iter().zip(&rig.default_world_inv).enumerate() {
                    let expected = Mat4::from_cols_array_2d(&scene.palettes[base + j]) * inv;
                    assert_eq!(
                        got.to_cols_array().map(f32::to_bits),
                        expected.to_cols_array().map(f32::to_bits),
                        "{id} joint {j}"
                    );
                }
            }
        };
        world.avatar_studio = true;
        scene.studio_pose = crate::avatar_studio::Pose::A;
        scene.studio_hover_height = 0.25;
        frame(&mut scene, &mut world, 0, 10);
        assert_eq!(world.avatar_studio_lift, 0.25);
        assert!(!world.avatar_poses.contains_key(&waiting));
        world.avatar_studio = false;

        // Holding the first remote owner shifts the following jobs forward.
        let held = *scene.palette_slots.keys().find(|&&id| id != world.agent_id).unwrap();
        let saved = world.avatar_poses[&held].clone();
        let idx = world.objects.index_of_uuid(&held).unwrap();
        let base = scene.palette_of(&held).unwrap();
        scene.far_avatars.insert(
            idx,
            impostors::Far {
                idx,
                record: u32::MAX,
                center: Vec3::ZERO,
                distance: 50.0,
                in_view: false,
                silhouette: false,
            },
        );
        frame(&mut scene, &mut world, 16, 10);
        assert_eq!(world.avatar_studio_lift, 0.0);
        if impostors::pose_every_frame() {
            assert_eq!(scene.stats.posed, 10);
        } else {
            assert_eq!(scene.stats.posed, 9);
            assert_eq!(world.avatar_poses[&held], saved);
            assert!(world.avatar_shape_dz.contains_key(&held));
            scene.reset_skeleton(held, false);
            frame(&mut scene, &mut world, 32, 10);
            assert!(!world.avatar_shape_dz.contains_key(&held));
            assert_eq!(world.avatar_poses[&held], saved);
        }
        scene.far_avatars.clear();
        frame(&mut scene, &mut world, 48, 10);
        assert!(world.avatar_shape_dz.contains_key(&held));

        world.objects.remove_idx(idx);
        scene.last_palette_gc = Instant::now() - Duration::from_secs(3);
        frame(&mut scene, &mut world, 64, 9);
        assert!(!world.avatar_poses.contains_key(&held));
        assert!(!scene.skeletons.contains_key(&held));
        assert_eq!(scene.palette_base(waiting), base);
        let first = base as usize;
        let rest = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        for (i, m) in rest.iter().enumerate() {
            assert_eq!(scene.palettes[first + i], m.to_cols_array_2d());
        }
        assert_eq!(scene.palettes[first + rig.len()], Mat4::IDENTITY.to_cols_array_2d());
        assert_eq!(scene.palettes[first + live_morphs::WEIGHTS], [[0.0; 4]; 4]);
        // Sync consumes the allocation before the next update_poses.
        scene.palette_fresh.clear();
        frame(&mut scene, &mut world, 80, 10);
        assert_eq!(scene.palette_fresh, [first / anim::PALETTE_JOINTS]);
        assert_ne!(world.avatar_poses[&waiting], saved);
    }

    #[test]
    fn held_impostors_keep_attachment_buffers_until_they_leave() {
        use std::time::Duration;

        if impostors::pose_every_frame() {
            return;
        }
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        let mut scene = Scene::new(Default::default(), lib.clone());
        let ids: [Uuid; 24] = std::array::from_fn(|i| Uuid::from_u128(0xa700 + i as u128));
        world.agent_id = ids[0];
        world.apply(NetEvent::MainRegionChanged { handle: 1 });
        for (i, &id) in ids.iter().enumerate() {
            let mut avatar = crate::demo::action_avatar(false);
            avatar.full_id = id;
            avatar.local_id = 15000 + i as u32;
            world.objects.upsert(1, avatar);
            scene.palette_base(id);
        }
        let start = Instant::now();
        let frame = |scene: &mut Scene, world: &mut World, ms| {
            scene.update_poses(world, Vec3::ZERO, start + Duration::from_millis(ms));
        };
        // Fill both sets of buffers, then hold all but the local avatar.
        frame(&mut scene, &mut world, 0);
        frame(&mut scene, &mut world, 16);
        for id in &ids[1..] {
            let idx = world.objects.index_of_uuid(id).unwrap();
            scene.far_avatars.insert(
                idx,
                impostors::Far {
                    idx,
                    record: u32::MAX,
                    center: Vec3::ZERO,
                    distance: 60.0,
                    in_view: false,
                    silhouette: false,
                },
            );
        }
        frame(&mut scene, &mut world, 32);
        assert_eq!(scene.stats.posed, 1);
        assert_eq!(scene.attachment_poses.len(), ids.len());
        assert!(scene.attachment_poses.iter().all(|v| v.capacity() >= lib.rig.len()));
        // At this distance every remote pose is due after 0.95 seconds.
        frame(&mut scene, &mut world, 1016);
        assert_eq!(scene.stats.posed, ids.len());
        for id in &ids {
            let base = scene.palette_of(id).unwrap() as usize;
            for (j, inv) in lib.rig.default_world_inv.iter().enumerate() {
                let expected = Mat4::from_cols_array_2d(&scene.palettes[base + j]) * *inv;
                assert_eq!(
                    world.avatar_poses[id][j].to_cols_array().map(f32::to_bits),
                    expected.to_cols_array().map(f32::to_bits)
                );
            }
        }
        for id in &ids[1..] {
            let idx = world.objects.index_of_uuid(id).unwrap();
            world.objects.remove_idx(idx);
        }
        frame(&mut scene, &mut world, 1032);
        assert_eq!(world.avatar_poses.len(), 1);
        assert_eq!(scene.attachment_poses.len(), 1);
    }

    #[test]
    fn interpolation_keeps_its_attachment_deadline_and_sees_replacements() {
        use aurora_prim::params::{LL_SCULPT_TYPE_MESH, SculptParams};
        use std::time::Duration;

        let (mut world, [idx, _, child]) = posed_attachment();
        let lib = world.avatar_lib.clone();
        let id = world.objects.get(idx).unwrap().full_id;
        let mut scene = Scene::new(Default::default(), lib.clone());
        scene.palette_base(id);
        let joint = lib.rig.names["mHipLeft"];
        let texture = Uuid::from_u128(42);
        world.objects.get_mut(child).unwrap().volume.sculpt = Some(SculptParams {
            texture,
            sculpt_type: LL_SCULPT_TYPE_MESH,
        });
        let skin = |offset| aurora_assets::SkinInfo {
            joint_names: vec!["mHipLeft".into()],
            inverse_bind: vec![Mat4::IDENTITY],
            alt_inverse_bind: vec![Mat4::from_translation(offset)],
            ..Default::default()
        };
        let start = Instant::now();
        let first = Vec3::new(0.1, 0.12, -0.1);
        let replacement = Vec3::new(0.2, 0.1, -0.2);
        scene.meshes.insert_demo_skin(texture, skin(first));
        let pose = |scene: &mut Scene, world: &mut World, ms: u64| {
            let now = start + Duration::from_millis(ms);
            world.shape_tweens.step(now);
            scene.update_poses(world, Vec3::ZERO, now);
            world.objects.take_touched(&mut Vec::new());
            let s = &scene.skeletons[&id];
            assert!(s.members.contains(&child));
            let current = s.base.local_pos[joint];
            (s.at, current)
        };
        let a = lib.shape_params.values_with(&[(33, 0.0)]);
        let b = lib.shape_params.values_with(&[(33, 1.0)]);
        world.shape_tweens.start(id, a.clone(), b.clone(), start);
        assert_eq!(pose(&mut scene, &mut world, 0), (start, first));
        let members = scene.skeletons[&id].members.as_ptr();
        assert_eq!(pose(&mut scene, &mut world, 64), (start, first));
        assert_eq!(scene.skeletons[&id].members.as_ptr(), members);
        // A skin arrives at the same UUID without a linkset update.
        scene.meshes.insert_demo_skin(texture, skin(replacement));
        let arrival = start + Duration::from_millis(128);
        assert_eq!(pose(&mut scene, &mut world, 128), (arrival, replacement));
        assert_eq!(pose(&mut scene, &mut world, 190), (arrival, replacement));
        world.objects.get_mut(child).unwrap().volume.sculpt = None;
        let changed = pose(&mut scene, &mut world, 230);
        assert_ne!(changed.1, replacement);
        assert!(!scene.skeletons[&id].bindings.iter().any(|&(mesh, _)| mesh == texture));
        world.shape_tweens.start(id, b, a, start + Duration::from_secs(4));
        assert_eq!(pose(&mut scene, &mut world, 4080).0, start + Duration::from_millis(4080));
    }

    #[test]
    fn a_still_shaped_avatar_has_no_follow_joint_offset() {
        // The third-person body-part camera follows animation only: a tall
        // shape (or mesh joint offsets) is part of the rest pose, not motion.
        let lib = Arc::new(AvatarLibrary::load());
        let rig = lib.rig.clone();
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        world.apply(NetEvent::MainRegionChanged { handle: 1 });
        world.apply(NetEvent::ObjectUpdates {
            handle: 1,
            objects: vec![crate::demo::action_avatar(false)],
        });
        world.apply(NetEvent::Appearance(aurora_net::AvatarAppearance {
            avatar_id: world.agent_id,
            texture_entry: None,
            visual_params: lib.shape_params.values_with(&[(33, 1.0)]),
            cof_version: 1,
            appearance_version: 1,
            hover_height: 0.0,
            attachments: Vec::new(),
        }));
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        scene.palette_base(world.agent_id);
        scene.update_poses(&mut world, Vec3::ZERO, Instant::now());
        for name in ["mHead", "mPelvis", "mWristLeft", "mFootRight"] {
            let joint = rig.names[name];
            let default_rest = rig.default_world_inv[joint].inverse().w_axis.truncate();
            let shaped_rest = world.avatar_poses[&world.agent_id][joint].transform_point3(default_rest);
            if name == "mHead" {
                assert!(
                    shaped_rest.distance(default_rest) > 0.01,
                    "the test shape must move the head away from the default rig"
                );
            }
            let offset = scene.joint_offset(&world, &world.agent_id, name).expect("posed joint");
            assert!(offset.length() < 1e-4, "{name}: still avatar offset {offset}");
        }
    }

    #[test]
    fn studio_pose_is_local_and_releasing_it_restores_the_running_animation() {
        use crate::avatar_studio::Pose;
        let lib = Arc::new(AvatarLibrary::load());
        let rig = lib.rig.clone();
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        world.apply(NetEvent::MainRegionChanged { handle: 1 });
        let mut other = crate::demo::action_avatar(false);
        other.local_id = 9001;
        other.full_id = crate::demo::DEMO_LOUP;
        world.apply(NetEvent::ObjectUpdates {
            handle: 1,
            objects: vec![crate::demo::action_avatar(false), other],
        });
        let animation_id = Uuid::from_u128(0xaaaa1235);
        let mut animation = crate::demo::deform::animation(&rig);
        animation.joints = vec![aurora_assets::anim::JointMotion {
            joint_name: "mPelvis".into(),
            priority: 4,
            rot_keys: Vec::new(),
            pos_keys: vec![
                aurora_assets::anim::PosKey {
                    time: 0.0,
                    position: Vec3::Z * 0.1,
                },
                aurora_assets::anim::PosKey {
                    time: 2.0,
                    position: Vec3::Z * 0.5,
                },
            ],
        }];
        animation.looping = true;
        animation.ease_in = 0.0;
        let mut scene = Scene::new(Default::default(), lib);
        scene.anims.insert(animation_id, Arc::new(anim::BoundAnim::bind(animation, &rig)));
        for avatar in [world.agent_id, crate::demo::DEMO_LOUP] {
            scene.palette_base(avatar);
            world.apply(NetEvent::AvatarAnimations {
                sources: Vec::new(),
                avatar,
                anims: vec![(animation_id, 1)],
            });
        }
        let now = Instant::now();
        scene.update_poses(&mut world, Vec3::ZERO, now);
        let signals = world.animations_of(&world.agent_id).to_vec();
        let foot = rig.names["mFootLeft"];
        let before = world.avatar_poses[&world.agent_id][foot];
        let original_foot = scene.joint_world(&world, &world.agent_id, "mFootLeft", now).expect("foot");
        let own_index = world.objects.index_of_uuid(&world.agent_id).expect("own avatar");
        let root = Scene::object_transform(&world, own_index, now, 0).expect("root").0;
        scene.studio_floor_offset = original_foot.z - crate::avatar_studio::SOLE_HEIGHT - root.z;
        world.avatar_studio = true;
        for (i, pose) in [Pose::T, Pose::A].into_iter().enumerate() {
            scene.studio_pose = pose;
            scene.update_poses(&mut world, Vec3::ZERO, now + std::time::Duration::from_millis(300 + i as u64 * 300));
            let foot_now = scene.joint_world(&world, &world.agent_id, "mFootLeft", now).expect("posed foot");
            assert!((foot_now.z - original_foot.z).abs() < 1e-5, "preset feet remain at the pedestal");
            assert_eq!(
                scene.head_world(&world, &world.agent_id, now),
                scene.joint_world(&world, &world.agent_id, "mHead", now),
                "photo autofocus follows the grounded preset head"
            );
            assert!(!world.avatar_poses[&crate::demo::DEMO_LOUP][foot].abs_diff_eq(world.avatar_poses[&world.agent_id][foot], 1e-4));
            assert_eq!(world.animations_of(&world.agent_id), signals);
        }
        scene.studio_pose = Pose::Animated;
        scene.update_poses(&mut world, Vec3::ZERO, now + std::time::Duration::from_millis(900));
        let resumed = world.avatar_poses[&world.agent_id][foot];
        assert!(resumed.abs_diff_eq(world.avatar_poses[&crate::demo::DEMO_LOUP][foot], 1e-5));
        assert!(
            !resumed.abs_diff_eq(before, 1e-4),
            "animation progressed while the studio pose was displayed"
        );
        assert_eq!(world.animations_of(&world.agent_id), signals);
        scene.studio_pose = Pose::T;
        scene.update_poses(&mut world, Vec3::ZERO, now + std::time::Duration::from_millis(1200));
        // Leaving releases the override even if the saved menu still says T.
        world.avatar_studio = false;
        scene.update_poses(&mut world, Vec3::ZERO, now + std::time::Duration::from_millis(1500));
        assert!(world.avatar_poses[&world.agent_id][foot].abs_diff_eq(world.avatar_poses[&crate::demo::DEMO_LOUP][foot], 1e-5));
        assert_eq!(world.animations_of(&world.agent_id), signals);
    }

    #[test]
    fn local_neutral_test_matches_auto_hover_rest_and_preserves_live_animations() {
        let lib = Arc::new(AvatarLibrary::load());
        let rig = lib.rig.clone();
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        world.apply(NetEvent::MainRegionChanged { handle: 1 });
        let mut other = crate::demo::action_avatar(false);
        other.local_id = 9001;
        other.full_id = crate::demo::DEMO_LOUP;
        world.apply(NetEvent::ObjectUpdates {
            handle: 1,
            objects: vec![crate::demo::action_avatar(false), other],
        });
        let animation_id = Uuid::from_u128(0xaaaa1234);
        let mut animation = crate::demo::deform::animation(&rig);
        animation.joints = vec![aurora_assets::anim::JointMotion {
            joint_name: "mPelvis".into(),
            priority: 4,
            rot_keys: Vec::new(),
            pos_keys: vec![aurora_assets::anim::PosKey {
                time: 0.0,
                position: Vec3::Z * 0.1,
            }],
        }];
        animation.looping = true;
        animation.ease_in = 0.0;
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        assert_ne!(
            scene.neutral_pose_test,
            Some(true),
            "test launches must start with normal animations"
        );
        scene.anims.insert(animation_id, Arc::new(anim::BoundAnim::bind(animation, &rig)));
        for avatar in [world.agent_id, crate::demo::DEMO_LOUP] {
            scene.palette_base(avatar);
            world.apply(NetEvent::AvatarAnimations {
                sources: Vec::new(),
                avatar,
                anims: vec![(animation_id, 1)],
            });
        }
        let now = Instant::now();
        scene.update_poses(&mut world, Vec3::ZERO, now);
        let own_before = world.avatar_poses[&world.agent_id].clone();
        let other_before = world.avatar_poses[&crate::demo::DEMO_LOUP].clone();
        let signals_before = world.animations_of(&world.agent_id).to_vec();
        scene.neutral_pose_test = Some(true);
        assert!(
            scene
                .update_poses(&mut world, Vec3::ZERO, now + std::time::Duration::from_millis(300))
                .is_empty()
        );
        let base = &scene.skeletons[&world.agent_id].base;
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let foot = rig.names["mFootLeft"];
        let rest_foot = rig.default_world_inv[foot].inverse().w_axis.truncate();
        let neutral_foot = world.avatar_poses[&world.agent_id][foot].transform_point3(rest_foot);
        let animated_foot = own_before[foot].transform_point3(rest_foot);
        assert!(
            (animated_foot.z - neutral_foot.z - 0.1).abs() < 1e-5,
            "10 cm posed offset must disappear in the local neutral view"
        );
        for (actual, expected) in world.avatar_poses[&world.agent_id]
            .iter()
            .zip(neutral.iter().zip(&rig.default_world_inv))
        {
            assert!(
                actual.abs_diff_eq(*expected.0 * *expected.1, 1e-6),
                "exact shaped rest skeleton used by auto hover"
            );
        }
        assert!(
            world.avatar_poses[&crate::demo::DEMO_LOUP][foot].abs_diff_eq(other_before[foot], 1e-6),
            "other avatars retain their animated feet"
        );
        assert_eq!(world.animations_of(&world.agent_id), signals_before);
        scene.neutral_pose_test = Some(false);
        scene.update_poses(&mut world, Vec3::ZERO, now + std::time::Duration::from_millis(600));
        assert!(
            world.avatar_poses[&world.agent_id][foot].abs_diff_eq(own_before[foot], 1e-6),
            "restore without resetting or stopping motions"
        );
    }

    #[test]
    fn seated_mouselook_uses_the_current_pose_on_a_reclined_seat() {
        use crate::camera::{Camera, CameraSettings, FrameInput};

        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        for frame in [650, 700] {
            for event in crate::camera::demo::sit_events("sit-ml-reclined", frame) {
                if let NetEvent::ObjectUpdates { handle, .. } = &event {
                    world.main_region = Some(*handle);
                }
                world.apply(event);
            }
        }
        let owner = world.agent_id;
        let mut scene = Scene::new(Default::default(), lib.clone());
        scene.palette_base(owner);
        let mut camera = Camera::default();
        let mut settings = CameraSettings {
            hover_affects_camera: true,
            ..Default::default()
        };
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        let now = Instant::now();
        let mut previous = None;
        // Two actual poses bend the torso and move the eyes. Evaluate the
        // skeleton before the camera, as App's deferred seated update does.
        for (i, bend) in [0.0, 0.8].into_iter().enumerate() {
            let mut animation = crate::demo::seat_animation();
            animation.ease_in = 0.0;
            animation.joints.push(aurora_assets::anim::JointMotion {
                joint_name: "mTorso".into(),
                priority: 5,
                rot_keys: vec![aurora_assets::anim::RotKey {
                    time: 0.0,
                    rotation: Quat::from_rotation_y(bend),
                }],
                pos_keys: Vec::new(),
            });
            let animation_id = Uuid::from_u128(0x101500 + i as u128);
            scene
                .anims
                .insert(animation_id, Arc::new(anim::BoundAnim::bind(animation, &lib.rig)));
            world.apply(NetEvent::AvatarAnimations {
                avatar: owner,
                anims: vec![(animation_id, 1)],
                sources: Vec::new(),
            });
            let now = now + std::time::Duration::from_secs(i as u64);
            scene.update_poses(&mut world, Vec3::ZERO, now);
            let eyes = scene.joint_world(&world, &owner, "mEyeLeft", now).expect("posed left eye");
            let input = FrameInput {
                dt: 1.0,
                now,
                steering: false,
                build_mode: false,
                edit_tracking: None,
                eye_offset: scene.eyes_offset(&world, &owner),
                eye_midpoint: scene.eyes_midpoint_offset(&world, &owner),
                follow_joint_offset: scene.joint_offset(&world, &owner, "mHead"),
                head_offset: scene.head_offset(&world, &owner),
                draw_distance: 128.0,
                region_width: 256.0,
                aspect: 1.0,
            };
            camera.update(&mut world, &settings, &input);
            let index = world.objects.index_of_uuid(&owner).unwrap();
            let rotation = Scene::object_transform(&world, index, now, 0).unwrap().1;
            assert!(camera.position.abs_diff_eq(eyes + rotation * Vec3::Z * 0.1, 2e-5));
            let aim = camera.forward();
            settings.mouselook_follow_eyes = true;
            camera.update(&mut world, &settings, &input);
            assert!(camera.position.abs_diff_eq(eyes, 2e-5), "follow the actual posed left eye");
            assert!(camera.forward().abs_diff_eq(aim, 2e-5), "head motion must not rotate the camera");
            settings.mouselook_follow_eyes = false;
            if let Some(previous) = previous {
                assert!(eyes.distance(previous) > 0.1, "the animation must move the eyes");
            }
            previous = Some(eyes);
        }
    }

    #[test]
    fn seated_mouselook_follows_the_left_system_eye_raised_by_the_seat() {
        use crate::camera::{Camera, CameraSettings, FrameInput};

        // A vehicle's sit animation raises only the left system eye to its
        // periscope; the right one and the Bento eyes stay in the head
        // (#4606). The midpoint of the two system eyes would rise half way.
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        for frame in [650, 700] {
            for event in crate::camera::demo::sit_events("sit-ml-periscope", frame) {
                if let NetEvent::ObjectUpdates { handle, .. } = &event {
                    world.main_region = Some(*handle);
                }
                world.apply(event);
            }
        }
        let owner = world.agent_id;
        let mut scene = Scene::new(Default::default(), lib.clone());
        scene.palette_base(owner);
        let mut seat = crate::demo::seat_animation();
        seat.ease_in = 0.0;
        scene
            .anims
            .insert(crate::demo::SEAT_ANIM, Arc::new(anim::BoundAnim::bind(seat, &lib.rig)));
        scene.anims.insert(
            crate::demo::PERISCOPE_ANIM,
            Arc::new(anim::BoundAnim::bind(crate::demo::periscope_animation(&lib.rig), &lib.rig)),
        );
        let now = Instant::now() + std::time::Duration::from_secs(1);
        scene.update_poses(&mut world, Vec3::ZERO, now);
        let head = scene.head_offset(&world, &owner).expect("posed head");
        let eyes = scene.eyes_offset(&world, &owner).expect("posed left eye");
        assert!(eyes.z - head.z > 1.4, "the camera follows the raised left eye: {eyes} / {head}");
        // the look-at line keeps the eyes of the head (the Bento ones)
        let look = scene.eyes_world(&world, &owner, now).expect("look-at eyes");
        let head_world = scene.head_world(&world, &owner, now).expect("head");
        assert!(look.distance(head_world) < 0.3, "{look} / {head_world}");

        let settings = CameraSettings::default();
        let mut camera = Camera::default();
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        let input = FrameInput {
            dt: 1.0,
            now,
            steering: false,
            build_mode: false,
            edit_tracking: None,
            eye_offset: Some(eyes),
            eye_midpoint: scene.eyes_midpoint_offset(&world, &owner),
            follow_joint_offset: None,
            head_offset: Some(head),
            draw_distance: 128.0,
            region_width: 256.0,
            aspect: 1.0,
        };
        camera.update(&mut world, &settings, &input);
        assert!(camera.position.z - head_world.z > 1.4, "{} / {head_world}", camera.position);
    }

    #[test]
    fn standing_eye_following_keeps_the_point_between_the_eyes() {
        use crate::camera::{Camera, CameraSettings, FrameInput};

        // "Attach the camera between the eyes" is Aurora's own option: the
        // Legacy Viewer's standing camera takes no eye X/Y, so the left
        // system eye of the seated path (#4606) does not apply to it
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        for event in crate::demo::events() {
            if let NetEvent::ObjectUpdates { handle, .. } = &event {
                world.main_region = Some(*handle);
            }
            world.apply(event);
        }
        assert!(!world.agent.is_sitting());
        let owner = world.agent_id;
        let mut scene = Scene::new(Default::default(), lib.clone());
        scene.palette_base(owner);
        let now = Instant::now();
        scene.update_poses(&mut world, Vec3::ZERO, now);
        let left = scene.joint_world(&world, &owner, "mEyeLeft", now).expect("left eye");
        let right = scene.joint_world(&world, &owner, "mEyeRight", now).expect("right eye");
        let between = (left + right) * 0.5;
        assert!(left.distance(between) > 0.02, "{left} / {between}");
        let settings = CameraSettings {
            mouselook_follow_eyes: true,
            hover_affects_camera: true,
            ..Default::default()
        };
        let mut camera = Camera::default();
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        let input = FrameInput {
            dt: 1.0,
            now,
            steering: false,
            build_mode: false,
            edit_tracking: None,
            eye_offset: scene.eyes_offset(&world, &owner),
            eye_midpoint: scene.eyes_midpoint_offset(&world, &owner),
            follow_joint_offset: scene.joint_offset(&world, &owner, "mHead"),
            head_offset: scene.head_offset(&world, &owner),
            draw_distance: 128.0,
            region_width: 256.0,
            aspect: 1.0,
        };
        camera.update(&mut world, &settings, &input);
        assert!(camera.position.abs_diff_eq(between, 2e-4), "{} / {between}", camera.position);
    }

    #[test]
    fn ground_mouselook_tracks_the_lowered_pelvis_pose() {
        use crate::camera::{Camera, CameraSettings, FrameInput};

        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        for event in crate::demo::sit_events(700) {
            if let NetEvent::ObjectUpdates { handle, .. } = &event {
                world.main_region = Some(*handle);
            }
            world.apply(event);
        }
        let owner = world.agent_id;
        let id = crate::world::body::ANIM_SIT_GROUND_CONSTRAINED;
        let mut scene = Scene::new(Default::default(), lib.clone());
        scene.palette_base(owner);
        scene.anims.insert(
            id,
            Arc::new(anim::BoundAnim::bind(crate::demo::first_person_ground_animation(), &lib.rig)),
        );
        world.apply(NetEvent::AvatarAnimations {
            avatar: owner,
            anims: vec![(id, 1)],
            sources: Vec::new(),
        });
        assert!(world.agent.ground_sit && !world.agent.seated);
        let now = Instant::now();
        scene.update_poses(&mut world, Vec3::ZERO, now);
        let eyes = scene.joint_world(&world, &owner, "mEyeLeft", now).unwrap();
        let mut settings = CameraSettings {
            hover_affects_camera: true,
            ..Default::default()
        };
        let mut camera = Camera::default();
        camera.change_to_mouselook(&mut world.agent, &settings, false);
        let input = FrameInput {
            dt: 1.0,
            now,
            steering: false,
            build_mode: false,
            edit_tracking: None,
            eye_offset: scene.eyes_offset(&world, &owner),
            eye_midpoint: scene.eyes_midpoint_offset(&world, &owner),
            follow_joint_offset: scene.joint_offset(&world, &owner, "mHead"),
            head_offset: scene.head_offset(&world, &owner),
            draw_distance: 128.0,
            region_width: 256.0,
            aspect: 1.0,
        };
        camera.update(&mut world, &settings, &input);
        assert!((camera.position.z - eyes.z - 0.1).abs() < 1e-5);
        let standing_eye = world.agent.position.z + 0.7;
        assert!(
            camera.position.z < standing_eye - 0.3,
            "the ground pose must actually lower the camera"
        );
        let aim = camera.forward();
        settings.mouselook_follow_eyes = true;
        camera.update(&mut world, &settings, &input);
        assert!(camera.position.abs_diff_eq(eyes, 2e-5));
        assert!(camera.forward().abs_diff_eq(aim, 2e-5));
    }

    #[test]
    fn seat_root_skips_body_height_and_cache_changes_immediately_on_standing() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        for frame in [250, 300] {
            for event in crate::demo::sit_events(frame) {
                world.apply(event);
            }
        }
        let owner = world.agent_id;
        let idx = world.objects.index_of_uuid(&owner).expect("demo avatar");
        let mut scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let now = Instant::now();
        let (_, seated_dz) = scene.skeleton_of(&world, owner, idx, now);
        assert!(seated_dz.abs() < 1e-5, "seat root must match simulator offset: {seated_dz}");
        let generation = world.appearance_generation(&owner);
        for event in crate::demo::sit_events(700) {
            world.apply(event);
        }
        assert_eq!(world.appearance_generation(&owner), generation);
        let (_, standing_dz) = scene.skeleton_of(&world, owner, idx, now);
        let rig = &world.avatar_lib.rig;
        let shape = world.avatar_lib.shape_params.shape(&[], rig);
        let (foot, height) = shape::body_size(rig, &shape.local_pos, &shape.scale);
        let expected = shape.hover - (0.5 * height - foot);
        assert!((standing_dz - expected).abs() < 1e-5);
        assert!((standing_dz - seated_dz).abs() > 0.01, "cache must not keep the seated offset");
        // A ground sit retains the standing/body-height calculation.
        world.agent.ground_sit = true;
        let (_, ground_dz) = scene.skeleton_of(&world, owner, idx, now);
        assert_eq!(ground_dz, standing_dz);
        for event in crate::demo::sit_events(300) {
            world.apply(event);
        }
        let (_, seated_again_dz) = scene.skeleton_of(&world, owner, idx, now);
        assert_eq!(seated_again_dz, seated_dz);
    }

    #[test]
    fn seated_hover_follows_the_avatar_rotation_on_a_tilted_linked_seat() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        for frame in [250, 300] {
            for event in crate::demo::sit_events(frame) {
                if let NetEvent::ObjectUpdates { handle, .. } = &event {
                    world.main_region = Some(*handle);
                }
                world.apply(event);
            }
        }
        let owner = world.agent_id;
        world.apply(NetEvent::Capabilities {
            handle: world.main_region.unwrap(),
            caps: Arc::new(HashMap::new()),
        });
        let region = world.regions.get_mut(&world.main_region.unwrap()).unwrap();
        region.avatar_hover_height = true;
        Arc::make_mut(&mut region.caps).insert("AgentPreferences".into(), String::new());
        world.hover_height.preview(0.25);
        world.hover_height.commit();
        world.apply(NetEvent::Appearance(aurora_net::AvatarAppearance {
            avatar_id: owner,
            texture_entry: None,
            visual_params: world.avatar_lib.shape_params.values_with(&[]),
            cof_version: 1,
            appearance_version: 1,
            // Our preference must survive a stale simulator appearance.
            hover_height: -0.5,
            attachments: Vec::new(),
        }));
        let idx = world.objects.index_of_uuid(&owner).expect("demo avatar");
        let seat_idx = world.objects.parent_of(world.objects.get(idx).expect("avatar")).expect("seat");
        let seat = world.objects.get_mut(seat_idx).expect("seat");
        seat.rotation = Quat::from_rotation_y(0.7) * Quat::from_rotation_z(1.2);
        let mut scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        let now = Instant::now();
        let (_, dz) = scene.skeleton_of(&world, owner, idx, now);
        assert!(dz.abs() < 1e-5);
        world.avatar_shape_dz.insert(owner, dz);
        let (raw, rotation, _) = Scene::object_transform_raw(&world, idx, now, 0, None).expect("raw transform");
        let (posed, _, _) = Scene::object_transform(&world, idx, now, 0).expect("posed transform");
        assert!(posed.abs_diff_eq(raw + rotation * (Vec3::Z * 0.25), 1e-5));
        assert!(!posed.abs_diff_eq(raw + Vec3::Z * 0.25, 1e-3));
        let (base, _) = scene.skeleton_of(&world, owner, idx, now);
        world.hover_height.preview(0.75);
        // The new hover is visible even before another pose update.
        let (adjusted_root, _, _) = Scene::object_transform(&world, idx, now, 0).expect("adjusted transform");
        assert!(adjusted_root.abs_diff_eq(raw + rotation * (Vec3::Z * 0.75), 1e-5));
        let (same_base, adjusted) = scene.skeleton_of(&world, owner, idx, now);
        assert!(Arc::ptr_eq(&base, &same_base), "hover must not rebuild the skeleton");
        assert_eq!(adjusted, dz);
        world.regions.get_mut(&world.main_region.unwrap()).unwrap().avatar_hover_height = false;
        let (disabled, _, _) = Scene::object_transform(&world, idx, now, 0).expect("unsupported transform");
        assert!(disabled.abs_diff_eq(raw, 1e-5));
    }

    #[test]
    fn seated_agent_position_goes_through_the_seat() {
        fn apply(world: &mut World, frame: u64) {
            for event in crate::demo::sit_events(frame) {
                if let NetEvent::ObjectUpdates { handle, .. } = &event {
                    world.main_region = Some(*handle);
                }
                world.apply(event);
            }
        }
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        let now = Instant::now();
        apply(&mut world, 250);
        assert_eq!(Scene::seated_agent_position(&world, now), None);
        apply(&mut world, 300);
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("demo avatar");
        let seat_idx = world.objects.parent_of(world.objects.get(idx).expect("avatar")).expect("seat");
        // the seat moved and tipped over like a vehicle: the avatar, 0.4 m
        // above its centre, goes with it
        let seat = world.objects.get_mut(seat_idx).expect("seat");
        seat.position = Vec3::new(40.0, 200.0, 60.0);
        seat.rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let carried = Scene::seated_agent_position(&world, now).expect("seated");
        assert!(carried.abs_diff_eq(Vec3::new(40.0, 199.6, 60.0), 1e-4), "{carried:?}");
        apply(&mut world, 700);
        assert_eq!(Scene::seated_agent_position(&world, now), None);
    }

    /// The demo region with a prim linked under Violet Wolf's hat, the
    /// avatar posed off its rest pose.
    fn posed_attachment() -> (World, [usize; 3]) {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for ev in crate::demo::events() {
            world.apply(ev);
        }
        let avatar_id = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0002);
        let avatar = world.objects.index_of_uuid(&avatar_id).expect("Loup Violet");
        let hat = world
            .objects
            .index_of_uuid(&Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | 9100))
            .expect("hat");
        let mut u = crate::demo::action_avatar(false);
        let region = world.objects.get(hat).expect("hat").key.region;
        u.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        u.local_id = 9150;
        u.full_id = Uuid::from_u128(9150);
        u.parent_id = 9100;
        u.position = Vec3::new(0.1, -0.05, 0.2);
        u.rotation = Quat::from_rotation_x(0.4);
        let child = world.objects.upsert(region, u);
        let pose = Mat4::from_rotation_translation(Quat::from_rotation_z(0.3), Vec3::new(0.02, 0.0, 0.05));
        world.avatar_poses.insert(avatar_id, vec![pose; lib.rig.len()]);
        (world, [avatar, hat, child])
    }

    #[test]
    fn hair_style_visibility_tracks_omitted_faces_and_original_material_indices() {
        let (mut world, [_, _, child]) = posed_attachment();
        let o = world.objects.get_mut(child).unwrap();
        let mut te = aurora_prim::te::TextureEntry::default();
        te.faces[0].color[3] = 0.0;
        te.faces[3].texture = aurora_prim::te::TRANSPARENT_TEXTURE;
        o.te = Some(Arc::new(te));
        let mut gpu = ObjGpu::default();
        assert_eq!(hair_hidden_faces(o, Some(&gpu)), 0b1001);
        gpu.faces = vec![
            FaceDraw {
                te_index: 1,
                ..test_face(Pass::Blend, false)
            },
            FaceDraw {
                te_index: 2,
                ..test_face(Pass::Hidden, false)
            },
        ];
        assert_eq!(hair_hidden_faces(o, Some(&gpu)), 0b1101);
        Arc::make_mut(o.te.as_mut().unwrap()).faces[0].color[3] = 1.0;
        assert_eq!(hair_hidden_faces(o, Some(&gpu)), 0b1100);
    }

    #[test]
    fn alternating_hair_fits_require_matching_inputs_and_refresh_the_shared_gpu_slot() {
        let measured = || PreviousHairFit {
            signature: 27,
            lods: vec![(4, 3), (5, 2)],
            hair: hair_physics::HairGeometry {
                body_map_base: Some(32),
                live_surface: Some(std::sync::Arc::new(hair_live::Surface {
                    packed: vec![hair_collar::EMPTY; hair_live::BLOCKS].into_boxed_slice(),
                })),
                ..Default::default()
            },
        };
        let fit = measured().restore(27, &[(4, 2), (5, 2)]).unwrap();
        assert_eq!(fit.hair.body_map_base, None);
        assert!(fit.hair.live_surface.is_none());
        assert_eq!(fit.lods[0], (4, 3));
        assert!(measured().restore(28, &[(4, 3)]).is_none());
        assert!(measured().restore(27, &[(5, 3)]).is_none());
        assert!(measured().restore(27, &[(6, 1)]).is_none());
    }

    #[test]
    fn hair_collision_cache_keeps_the_wearer_through_a_crowd_and_waits_for_its_own_samples() {
        let mut cache = ChestDecodeCache::default();
        let body = (Uuid::new_v4(), 3, true);
        let top = (Uuid::new_v4(), 3, true);
        let waiting = [body, top];
        cache.pending.extend(waiting);
        let mesh = Arc::new(hair_chest::SampledChestMesh::default());
        cache.tx.send((body, Some(mesh.clone()))).unwrap();
        cache.drain();
        assert!(!cache.ready_to_refit(&waiting));
        for i in 1..=ChestDecodeCache::CAPACITY * 2 {
            let id = Uuid::from_u128(i as u128);
            cache.tx.send(((id, 3, false), Some(mesh.clone()))).unwrap();
        }
        cache.drain();
        assert!(!cache.ready_to_refit(&waiting));
        assert_eq!(cache.entries.len(), ChestDecodeCache::CAPACITY);
        assert!(cache.lookup(body).flatten().is_some());
        assert!(cache.lookup((body.0, 3, false)).is_none());
        // A failed decode is still complete and must not be retried every frame.
        cache.tx.send((top, None)).unwrap();
        cache.drain();
        assert!(cache.ready_to_refit(&waiting));
        assert!(!cache.ready_to_refit(&[]));
        assert!(matches!(cache.lookup(top), Some(None)));
        assert!(cache.lookup(body).flatten().is_some());
    }

    #[test]
    fn hair_collision_lod_keeps_a_decoded_fit_when_render_bytes_are_released() {
        let mut cache = ChestDecodeCache::default();
        let id = Uuid::new_v4();
        let view = meshes::MeshView {
            header: aurora_assets::MeshHeader {
                header_size: 0,
                lods: [None, None, Some((0, 4)), Some((4, 12))],
                skin: None,
                physics_convex: None,
                physics_mesh: None,
                version: 1,
                creator: Uuid::nil(),
            },
            bytes: mesh_bytes::MeshBytes::whole(Arc::new(vec![0; 4])),
            skin: None,
            skin_bad: false,
        };
        // Only a lower render LOD is resident, but a prior zoom gave our
        // avatar the best collision mesh. Its high-detail fit can stay.
        assert_eq!(cache.finest_lod(id, true, &view), Some(2));
        cache
            .tx
            .send(((id, 3, true), Some(Arc::new(hair_chest::SampledChestMesh::default()))))
            .unwrap();
        cache.drain();
        assert_eq!(cache.finest_lod(id, true, &view), Some(3));
        assert_eq!(cache.finest_lod(id, false, &view), Some(2));
    }

    #[test]
    fn hair_physics_remote_attachment_activates_from_an_automatic_full_properties_reply() {
        use aurora_net::build::ObjectProps;
        use aurora_prim::params::{LL_SCULPT_TYPE_MESH, SculptParams};
        let (mut world, [avatar, root, child]) = posed_attachment();
        let lib = Arc::new(AvatarLibrary::load());
        let mut scene = Scene::new(std::path::PathBuf::new(), lib);
        let wearer = world.objects.get(avatar).unwrap().full_id;
        let id = Uuid::from_u128(0x19a1);
        world.objects.get_mut(root).unwrap().state = 0xd0; // Left Ear
        world.objects.get_mut(child).unwrap().volume.sculpt = Some(SculptParams {
            texture: id,
            sculpt_type: LL_SCULPT_TYPE_MESH,
        });
        let (_, to_head) = scene.attachment_hair_context(&world, child, None);
        let to_local = to_head.expect("unrigged head attachment").inverse();
        let shape = [
            Vec3::new(-0.13, 0.02, 0.06),
            Vec3::new(-0.20, 0.03, -0.40),
            Vec3::new(-0.21, -0.03, -0.39),
        ];
        let positions = shape.map(|point| to_local.transform_point3(point).to_array());
        let key = GeomKey::Mesh { id, lod: 3, alt: 0 };
        scene.geom_insert(
            key,
            GeomState::Ready(Arc::new(GpuGeom {
                faces: vec![],
                min: Vec3::splat(-0.25),
                max: Vec3::splat(0.25),
                joint_bounds: vec![],
                pick_faces: vec![Some(picking::PickFace::new(positions.to_vec(), vec![], vec![0, 1, 2]))],
            })),
        );
        scene.gpu.resize_with(child + 1, Default::default);
        scene.gpu[child].geom = Some(key);

        let now = Instant::now();
        scene.skeleton_of(&world, wearer, avatar, now);
        assert!(!scene.skeletons[&wearer].hair.has_any());
        let root = world.objects.get(root).unwrap();
        let (object_id, key) = (root.full_id, root.key);
        assert_eq!(
            scene.take_hair_name_requests(&world, now + std::time::Duration::from_secs(1))[&key.region],
            [key.local_id]
        );
        let blank = ObjectProps {
            object_id,
            ..Default::default()
        };
        scene.on_hair_object_properties(&mut world, std::slice::from_ref(&blank));
        assert!(scene.hair_name_requests.contains_key(&object_id));
        scene.on_hair_object_properties(
            &mut world,
            &[ObjectProps {
                full: true,
                name: "[Yomi] Suna Hair - Lg Head".into(),
                ..blank
            }],
        );
        assert!(!scene.hair_name_requests.contains_key(&object_id));
        assert!(scene.skeletons[&wearer].hair.pending_mesh);
        scene.skeleton_of(&world, wearer, avatar, now + std::time::Duration::from_secs(1));
        assert!(scene.skeletons[&wearer].hair.has_any());
        assert!(scene.hair_record_sync.contains(&(child, hair_physics::HairKind::UnriggedSkull)));

        // The wind control changes the ambient wind sent to the hair solver without disabling the hair.
        world.apply(aurora_net::NetEvent::Wind {
            handle: key.region,
            grid: Box::new(aurora_net::terrain::WindGrid {
                velocities: [Vec3::Y * 4.0; 256],
            }),
        });
        scene.body_physics.mode = body_physics::Mode::Enhanced;
        assert_eq!(scene.body_physics.hair_wind, 1.0);
        for (strength, expected_speed) in [(1.0, 6.5), (0.5, 3.25), (0.0, 0.0)] {
            scene.body_physics.hair_wind = strength;
            let job = scene.physics_job(&world, wearer, avatar, false, Vec3::ZERO, now).unwrap();
            assert!(job.hair.has_any());
            assert_eq!(job.wind_world, Vec3::Y * expected_speed);
        }
    }

    #[test]
    fn pelvic_root_name_tracks_remote_links_renames_and_the_wearers_inventory() {
        use aurora_net::build::ObjectProps;
        use aurora_prim::params::{LL_SCULPT_TYPE_MESH, SculptParams};
        let (mut world, [avatar, root, child]) = posed_attachment();
        let mut scene = Scene::new(std::path::PathBuf::new(), Arc::new(AvatarLibrary::load()));
        let wearer = world.objects.get(avatar).unwrap().full_id;
        let object_id = world.objects.get(root).unwrap().full_id;
        let child_id = world.objects.get(child).unwrap().full_id;
        world.objects.get_mut(child).unwrap().volume.sculpt = Some(SculptParams {
            texture: Uuid::from_u128(901),
            sculpt_type: LL_SCULPT_TYPE_MESH,
        });
        scene.gpu.resize_with(child + 1, ObjGpu::default);
        scene.gpu[child].rigged = true;
        scene.gpu[child].skeleton_owner = Some(wearer);
        let update = |name: &str| ObjectProps {
            object_id,
            full: true,
            name: name.into(),
            ..Default::default()
        };
        let now = Instant::now();
        scene.skeleton_of(&world, wearer, avatar, now);
        scene.on_hair_object_properties(&mut world, &[update("ZAF_Obsidian Dragon Bits v2")]);
        assert!(Scene::named_pelvic(&world, root) && Scene::named_pelvic(&world, child));
        assert!(!Scene::named_pelvic(&world, avatar));
        scene.skeleton_of(&world, wearer, avatar, now);
        assert!(scene.attachment_rebind.contains(&(child, child_id)));
        scene.attachment_rebind.clear();
        scene.gpu[child].named_pelvic = true;
        scene.on_hair_object_properties(&mut world, &[update("ZAF_Obsidian Dragon Ears")]);
        assert!(!Scene::named_pelvic(&world, child));
        scene.skeleton_of(&world, wearer, avatar, now);
        assert!(scene.attachment_rebind.contains(&(child, child_id)));
        world.agent_id = wearer;
        let id = Uuid::from_u128(120);
        world.objects.get_mut(root).unwrap().name_values = format!("AttachItemID STRING RW SV {id}");
        world.inventory.items.insert(
            id,
            aurora_net::inventory::InvItem {
                id,
                name: "[ZAF] OBSIDIAN_DRAGON-bits".into(),
                ..Default::default()
            },
        );
        assert!(Scene::named_pelvic(&world, child));
    }

    #[test]
    fn hair_physics_uses_the_worn_linkset_name_and_tracks_renames() {
        let (mut world, [avatar, root, child]) = posed_attachment();
        let flag = |world: &World, idx| Scene::attachment_root(world, idx).and_then(|root| root.hair);
        assert_eq!(flag(&world, child), None);
        world.objects.get_mut(child).unwrap().named_hair = Some(true);
        world.objects.get_mut(root).unwrap().named_hair = Some(false);
        assert_eq!(flag(&world, child), Some(false));
        world.objects.get_mut(root).unwrap().named_hair = Some(true);
        assert_eq!(flag(&world, child), Some(true));
        assert_eq!(flag(&world, avatar), None);

        world.agent_id = world.objects.get(avatar).unwrap().full_id;
        let id = Uuid::from_u128(101);
        world.objects.get_mut(root).unwrap().name_values = format!("AttachItemID STRING RW SV {id}");
        let item = aurora_net::inventory::InvItem {
            id,
            name: "Round Glasses".into(),
            ..Default::default()
        };
        world.inventory.items.insert(id, item);
        assert_eq!(flag(&world, child), Some(false));
        world.inventory.items.get_mut(&id).unwrap().name = "Bangs - HAIR".into();
        assert_eq!(flag(&world, child), Some(true));
    }

    #[test]
    fn surface_float_moves_the_drawn_root_and_linked_attachments_without_moving_simulator_positions() {
        let (mut world, ids) = posed_attachment();
        let now = Instant::now();
        let root = Scene::object_transform_unshifted(&world, ids[0], now).expect("avatar").0;
        world.agent_id = world.objects.get(ids[0]).expect("avatar").full_id;
        world.agent.position = root;
        world.movement_complete = true;
        let physical = (
            world.agent.position,
            world.agent.server_pos,
            world.objects.get(ids[0]).expect("avatar").position,
        );
        let before: Vec<_> = ids
            .iter()
            .map(|&id| Scene::object_transform(&world, id, now, 0).expect("transform"))
            .collect();
        for frame in 0..60 {
            world.water_float.update(1, root, frame as f32 / 60.0, 0.25, false);
        }
        let dz = world.water_float.offset();
        assert!(dz > 0.249);
        for (id, (position, rotation, hud)) in ids.into_iter().zip(before) {
            let after = Scene::object_transform(&world, id, now, 0).expect("shifted transform");
            assert!(after.0.abs_diff_eq(position + Vec3::Z * dz, 1e-4));
            assert_eq!((after.1, after.2), (rotation, hud));
        }
        assert!(
            Scene::object_transform_unshifted(&world, ids[0], now)
                .expect("physical root")
                .0
                .abs_diff_eq(root, 1e-4)
        );
        assert_eq!(
            (
                world.agent.position,
                world.agent.server_pos,
                world.objects.get(ids[0]).expect("avatar").position
            ),
            physical
        );
        assert_eq!(world.water_visual_dz(&Uuid::nil()), 0.0);
        world.agent.seated = true;
        assert_eq!(world.water_visual_dz(&world.agent_id), 0.0);
    }

    /// HUD attachments are not placed again at each frame: what moves
    /// them on the screen without an update of theirs is noted for the
    /// sync, once.
    #[test]
    fn hud_attachments_are_listed_when_their_place_on_the_screen_changes() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        for ev in crate::demo::events().into_iter().chain(crate::demo::hud::events()) {
            world.apply(ev);
        }
        let me = world.objects.index_of_uuid(&world.agent_id).expect("our avatar");
        let huds: Vec<usize> = world
            .objects
            .children_of(&world.objects.get(me).expect("avatar").key)
            .iter()
            .copied()
            .filter(|&i| world.objects.get(i).is_some_and(|o| (31..=38).contains(&o.attachment_point())))
            .collect();
        assert_eq!(huds.len(), 8);
        let mut scene = Scene::new(std::path::PathBuf::new(), world.avatar_lib.clone());
        // what a sync does with the noted objects
        let noted = |scene: &mut Scene, world: &mut World| -> Vec<usize> {
            scene.note_hud_changes(world);
            let mut out = scene.sets.dirty.take();
            out.retain(|&i| world.objects.get(i).is_some_and(|o| o.render.needs_records));
            for &i in &out {
                world.objects.get_mut_untracked(i).expect("object").render.needs_records = false;
            }
            out.sort_unstable();
            out
        };
        for &i in &huds {
            world.objects.get_mut_untracked(i).expect("hud").render.needs_records = false;
        }
        let mut sorted = huds.clone();
        sorted.sort_unstable();
        // first seen: all of them; then nothing while nothing changes
        assert_eq!(noted(&mut scene, &mut world), sorted);
        assert_eq!(noted(&mut scene, &mut world), Vec::<usize>::new());
        // the window is resized: every HUD point moves
        world.hud_aspect = 2.0;
        assert_eq!(noted(&mut scene, &mut world), sorted);
        assert_eq!(noted(&mut scene, &mut world), Vec::<usize>::new());
        // one HUD is zoomed, another one dragged: those two
        let id = |world: &World, i: usize| world.objects.get(i).expect("hud").full_id;
        world.hud_scales.set(id(&world, huds[2]), 1.5);
        assert_eq!(noted(&mut scene, &mut world), vec![huds[2]]);
        // (an offset is kept for the HUDs that have a local profile)
        world.hud_scales.set(id(&world, huds[5]), 1.0);
        assert_eq!(noted(&mut scene, &mut world), Vec::<usize>::new());
        world.hud_scales.set_offset(id(&world, huds[5]), Vec3::new(0.0, 0.1, -0.05));
        assert_eq!(noted(&mut scene, &mut world), vec![huds[5]]);
        // the world zoom of the HUDs is the projection's: nothing to place
        world.hud_zoom = 0.5;
        assert_eq!(noted(&mut scene, &mut world), Vec::<usize>::new());
        // detached: forgotten, and noted again if it comes back
        world.objects.remove_idx(huds[0]);
        assert_eq!(noted(&mut scene, &mut world), Vec::<usize>::new());
        assert_eq!(scene.hud_roots.len(), 7);
    }

    /// The busy crowd holds what its documentation says, each kind where
    /// the sync treats it as such: nothing of it is placed by the GPU.
    #[test]
    fn the_busy_crowd_adds_what_the_sync_places_itself() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        let n = 3;
        let events = crate::demo::events()
            .into_iter()
            .chain(crate::demo::crowd_events(n, false))
            .collect::<Vec<_>>();
        for ev in events {
            world.apply(ev);
        }
        let before = world.objects.len();
        for ev in crate::demo::crowd_busy_events(n) {
            world.apply(ev);
        }
        let added = n * 4 + crate::demo::BUSY_SPINNERS * 2 + crate::demo::BUSY_HUD_PRIMS;
        assert_eq!(world.objects.len(), before + added as usize);
        let any = |_: &Object, slot: u8| Some(slot as u32);
        let (mut flexible, mut spinning, mut below, mut hud) = (0, 0, 0, 0);
        for idx in 0..world.objects.slots.len() {
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            let parent = world.objects.parent_of(o).and_then(|p| world.objects.get(p));
            if world.hud_root(idx).is_some() {
                hud += 1;
                assert!(anchors::anchored(&world, o, any).is_none());
            } else if o.is_flexible() {
                flexible += 1;
                assert!(parent.is_some_and(|p| p.is_avatar()) && anchors::anchored(&world, o, any).is_none());
            } else if o.has_motion() {
                spinning += 1;
                assert!(anchors::anchored(&world, o, any).is_none());
            } else if parent.is_some_and(|p| p.has_motion()) {
                below += 1;
                assert!(anchors::anchored(&world, o, any).is_none());
            }
        }
        assert_eq!(hud, crate::demo::BUSY_HUD_PRIMS);
        assert_eq!(flexible, n);
        assert_eq!(spinning, n + crate::demo::BUSY_SPINNERS);
        assert_eq!(below, 2 * n + crate::demo::BUSY_SPINNERS);
    }

    #[test]
    fn cached_parent_transforms_give_the_same_placement() {
        let (world, [avatar, hat, child]) = posed_attachment();
        let now = Instant::now();
        let direct: Vec<Xf> = [avatar, hat, child]
            .iter()
            .map(|&i| Scene::object_transform(&world, i, now, 0).expect("placed"))
            .collect();
        // the levels of a frame: the avatar, then its attachment, then the prim
        let mut cache = XfCache::default();
        cache.next_frame(world.objects.slots.len());
        for (k, &i) in [avatar, hat, child].iter().enumerate() {
            let xf = Scene::object_transform_in(&world, i, now, 0, Some(&cache)).expect("placed");
            assert_eq!(xf, direct[k]);
            cache.set(i, xf);
        }
        // the prim follows the posed bone, not the rest pose
        let mut rest = World::new(world.avatar_lib.clone());
        for ev in crate::demo::events() {
            rest.apply(ev);
        }
        let hat_rest = Scene::object_transform(&rest, hat, now, 0).expect("placed");
        assert!(hat_rest.0.distance(direct[1].0) > 1e-3);
    }

    #[test]
    fn periodic_checks_keep_an_unchanged_base_and_the_cached_camera_joints() {
        let (mut world, [idx, _, child]) = posed_attachment();
        let owner = world.objects.get(idx).unwrap().full_id;
        let mut scene = Scene::new(Default::default(), world.avatar_lib.clone());
        let start = Instant::now();
        let (original, dz) = scene.skeleton_of(&world, owner, idx, start);
        scene.joint_offset(&world, &owner, "mHead").unwrap();
        let neutral = scene.skeletons[&owner].neutral_joints.get().unwrap().as_ptr();
        // An appearance update that only changes textures must not
        // discard the neutral joints or extend the verification deadline.
        world.refresh_bakes(&owner);
        let (again, _) = scene.skeleton_of(&world, owner, idx, start + std::time::Duration::from_secs(1));
        assert!(Arc::ptr_eq(&original, &again));
        assert_eq!(scene.skeletons[&owner].appearance_gen, world.appearance_generation(&owner));
        assert_eq!(scene.skeletons[&owner].at, start);
        // Keep the membership index current even if there is no
        // difference in the meshes that contribute joint overrides.
        world.objects.remove_idx(child);
        for seconds in [4, 8, 12] {
            let at = start + std::time::Duration::from_secs(seconds);
            let (after, offset) = scene.skeleton_of(&world, owner, idx, at);
            let s = &scene.skeletons[&owner];
            assert_eq!(s.at, at);
            assert!(Arc::ptr_eq(&original, &after));
            assert_eq!(offset.to_bits(), dz.to_bits());
            assert_eq!(s.neutral_joints.get().unwrap().as_ptr(), neutral);
            assert!(!s.members.contains(&child));
            assert!(!scene.skeleton_member_of.contains_key(&child));
        }
        assert_eq!(scene.stats.skeletons_rebuilt, 1);
    }

    #[test]
    fn one_wearable_preview_drives_both_modes_and_reverts_together() {
        let (mut world, [idx, _, _]) = posed_attachment();
        let owner = world.objects.get(idx).unwrap().full_id;
        world.agent_id = owner;
        let mut scene = Scene::new(Default::default(), world.avatar_lib.clone());
        let now = Instant::now();
        scene.skeleton_of(&world, owner, idx, now);
        let original = scene.skeletons[&owner].physics.clone();
        world.preview_shape(Some(world.avatar_lib.shape_params.values_with(&crate::demo::physics::LAYER)));
        scene.skeleton_of(&world, owner, idx, now);
        let active = &scene.skeletons[&owner];
        let legacy = active.params_for(false).unwrap();
        assert_eq!(active.params_for(true).unwrap().as_ref(), &legacy.for_enhanced());
        world.preview_shape(None);
        scene.skeleton_of(&world, owner, idx, now);
        let restored = &scene.skeletons[&owner];
        assert_eq!(restored.physics, original);
        assert_eq!(
            restored.enhanced_params.as_deref(),
            original.as_ref().map(|p| p.for_enhanced()).as_ref()
        );
    }

    #[test]
    fn periodic_checks_recover_missed_shape_and_seat_changes() {
        let (mut world, [idx, _, _]) = posed_attachment();
        let owner = world.objects.get(idx).unwrap().full_id;
        world.agent_id = owner;
        let mut scene = Scene::new(Default::default(), world.avatar_lib.clone());
        let start = Instant::now();
        world.preview_shape(Some(world.avatar_lib.shape_params.values_with(&[(33, 0.1)])));
        let (original, _) = scene.skeleton_of(&world, owner, idx, start);
        world.preview_shape(Some(world.avatar_lib.shape_params.values_with(&[(33, 0.9)])));
        // Simulate a missed invalidation by giving both shapes the same generation.
        scene.skeletons.get_mut(&owner).unwrap().appearance_gen = world.appearance_generation(&owner);
        let (after, dz) = scene.skeleton_of(&world, owner, idx, start + std::time::Duration::from_secs(4));
        assert!(!Arc::ptr_eq(&original, &after));
        let expected = world
            .avatar_lib
            .shape_params
            .shape(world.visual_params(&owner).unwrap(), &world.avatar_lib.rig);
        assert_eq!(after.scale, expected.scale);
        assert_eq!(after.local_pos, expected.local_pos);
        for (seconds, parent, offset) in [(8, 8100, 0.0), (12, 0, dz)] {
            world.objects.get_mut(idx).unwrap().parent_id = parent;
            let (base, actual) = scene.skeleton_of(&world, owner, idx, start + std::time::Duration::from_secs(seconds));
            assert_eq!(actual.to_bits(), offset.to_bits());
            assert_eq!(base.local_pos, after.local_pos);
            assert_eq!(base.scale, after.scale);
        }
        assert_eq!(scene.stats.skeletons_rebuilt, 4);
    }

    #[test]
    fn skeletons_are_checked_again_only_when_their_objects_change() {
        let (mut world, [avatar, hat, child]) = posed_attachment();
        let lib = world.avatar_lib.clone();
        let cache = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/skeleton-tests")
            .join(Uuid::new_v4().to_string());
        let mut scene = Scene::new(cache, lib);
        let now = Instant::now();
        let avatar_id = world.objects.get(avatar).expect("avatar").full_id;
        scene.skeleton_of(&world, avatar_id, avatar, now);
        let mut drained = Vec::new();
        world.objects.take_touched(&mut drained);
        let changed = |scene: &mut Scene, world: &World| {
            scene.mark_changed_skeletons(world);
            scene.skeletons[&avatar_id].recheck
        };
        assert!(!changed(&mut scene, &world));
        // A simulator move needs a new world placement and pose but no
        // traversal of the clothes attached to the same skeleton.
        let o = world.objects.get(avatar).unwrap();
        let report = aurora_net::objects::TerseUpdate {
            local_id: o.key.local_id,
            state: o.state,
            is_avatar: true,
            foot_plane: None,
            position: o.position + Vec3::Y,
            velocity: Vec3::X,
            acceleration: Vec3::ZERO,
            rotation: Quat::from_rotation_z(0.35),
            angular_velocity: Vec3::ZERO,
            texture_entry: None,
        };
        world.objects.apply_terse(avatar, &report);
        assert!(world.objects.touched().contains(&avatar));
        assert!(!changed(&mut scene, &world));
        // a prim of an attachment updated
        world.objects.touch(child);
        assert!(changed(&mut scene, &world));
        world.objects.take_touched(&mut drained);
        // The next pose can be several frames away. Only checking the
        // inputs clears the pending invalidation.
        assert!(changed(&mut scene, &world));
        scene.skeleton_of(&world, avatar_id, avatar, now);
        assert!(!changed(&mut scene, &world));
        // the hat dropped on the ground: its old owner is checked again
        let region = world.objects.get(hat).expect("hat").key.region;
        let mut u = crate::demo::action_avatar(false);
        u.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        u.local_id = 9100;
        u.full_id = world.objects.get(hat).expect("hat").full_id;
        u.parent_id = 0;
        world.objects.upsert(region, u);
        assert!(changed(&mut scene, &world));
        world.objects.take_touched(&mut drained);
        scene.skeleton_of(&world, avatar_id, avatar, now);
        // An unrelated asset coming in does not invalidate this skeleton.
        scene.meshes.insert_demo_skin(Uuid::new_v4(), aurora_assets::SkinInfo::default());
        assert!(!changed(&mut scene, &world));
    }

    #[test]
    fn held_wearer_recovers_ownership_of_a_returning_linkset() {
        let (mut world, [avatar, hat, child]) = posed_attachment();
        let mut scene = Scene::new(Default::default(), world.avatar_lib.clone());
        let owner = world.objects.get(avatar).unwrap().full_id;
        let control = world.objects.get(hat).unwrap().full_id;
        let flags = world.objects.get(hat).unwrap().extra.extended_mesh_flags;
        let now = Instant::now();
        let (before, _) = scene.skeleton_of(&world, owner, avatar, now);
        world.objects.take_touched(&mut Vec::new());

        // The linkset gets its own skeleton, then rejoins the wearer
        // before the wearer's next pose. Only the root was touched.
        world.objects.get_mut(hat).unwrap().extra.extended_mesh_flags = Some(aurora_prim::extra::EXTENDED_MESH_ANIMATED);
        scene.mark_changed_skeletons(&world);
        world.objects.take_touched(&mut Vec::new());
        scene.skeleton_of(&world, control, hat, now);
        assert_eq!(scene.skeleton_member_of[&child], control);
        world.objects.get_mut(hat).unwrap().extra.extended_mesh_flags = flags;
        scene.mark_changed_skeletons(&world);
        world.objects.take_touched(&mut Vec::new());
        let (after, _) = scene.skeleton_of(&world, owner, avatar, now);
        assert!(Arc::ptr_eq(&before, &after));
        assert_eq!(scene.skeleton_member_of[&child], owner);
        assert!(!scene.skeletons[&owner].recheck);

        world.objects.remove_idx(child);
        scene.mark_changed_skeletons(&world);
        assert!(scene.skeletons[&owner].recheck);
    }

    #[test]
    fn changing_a_mesh_to_a_sculpt_with_the_same_id_removes_its_overrides() {
        use aurora_prim::params::{LL_SCULPT_TYPE_MESH, LL_SCULPT_TYPE_SPHERE, SculptParams};

        let (mut world, [avatar, _, child]) = posed_attachment();
        let mut scene = Scene::new(Default::default(), world.avatar_lib.clone());
        let owner = world.objects.get(avatar).unwrap().full_id;
        let joint = world.avatar_lib.rig.names["mHipLeft"];
        let now = Instant::now();
        let (rest, _) = scene.skeleton_of(&world, owner, avatar, now);
        let texture = Uuid::from_u128(123);
        let moved = Vec3::new(0.1, 0.12, -0.1);
        scene.meshes.insert_demo_skin(
            texture,
            aurora_assets::SkinInfo {
                joint_names: vec!["mHipLeft".into()],
                inverse_bind: vec![Mat4::IDENTITY],
                alt_inverse_bind: vec![Mat4::from_translation(moved)],
                ..Default::default()
            },
        );
        let sculpt = |sculpt_type| Some(SculptParams { texture, sculpt_type });
        world.objects.get_mut(child).unwrap().volume.sculpt = sculpt(LL_SCULPT_TYPE_MESH);
        let (mesh, _) = scene.skeleton_of(&world, owner, avatar, now);
        assert_eq!(mesh.local_pos[joint], moved);
        world.objects.get_mut(child).unwrap().volume.sculpt = sculpt(LL_SCULPT_TYPE_SPHERE);
        let (plain, _) = scene.skeleton_of(&world, owner, avatar, now);
        assert_eq!(plain.local_pos[joint], rest.local_pos[joint]);
    }

    #[test]
    fn late_skin_marks_all_wearers_until_their_next_pose() {
        use aurora_prim::params::{LL_PCODE_VOLUME, LL_SCULPT_TYPE_MESH, SculptParams};

        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        let mut scene = Scene::new(Default::default(), lib);
        let now = Instant::now();
        let shared = Uuid::from_u128(0x55);
        let owners = [Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3)];
        for (i, &id) in owners.iter().enumerate() {
            let mut avatar = crate::demo::action_avatar(false);
            avatar.full_id = id;
            let parent = 700 + i as u32;
            avatar.local_id = parent;
            let idx = world.objects.upsert(1, avatar);
            for k in 0..3 {
                let mut piece = crate::demo::action_avatar(false);
                piece.pcode = LL_PCODE_VOLUME;
                piece.local_id = 1000 + 10 * i as u32 + k;
                piece.full_id = Uuid::from_u128(u128::from(piece.local_id));
                piece.parent_id = parent;
                piece.volume.sculpt = Some(SculptParams {
                    texture: if i < 2 && k < 2 { shared } else { Uuid::new_v4() },
                    sculpt_type: LL_SCULPT_TYPE_MESH,
                });
                world.objects.upsert(1, piece);
            }
            scene.skeleton_of(&world, id, idx, now);
        }
        world.objects.take_touched(&mut Vec::new());
        let pending = |scene: &Scene| owners.map(|id| scene.skeletons[&id].recheck);
        assert_eq!(scene.skeletons[&owners[0]].bindings.len(), 2);
        scene.meshes.insert_demo_skin(shared, aurora_assets::SkinInfo::default());
        scene.mark_changed_skeletons(&world);
        assert_eq!(pending(&scene), [true, true, false]);
        let before = scene.skeleton_base(&owners[0]).unwrap();
        let first = world.objects.index_of_uuid(&owners[0]).unwrap();
        let (after, _) = scene.skeleton_of(&world, owners[0], first, now);
        assert!(!Arc::ptr_eq(&before, &after));
        scene.mark_changed_skeletons(&world);
        assert_eq!(pending(&scene), [false, true, false]);
        scene.meshes.remove_local(&shared);
        scene.meshes.insert_demo_skin(Uuid::new_v4(), aurora_assets::SkinInfo::default());
        scene.mark_changed_skeletons(&world);
        assert_eq!(pending(&scene), [true, true, false]);
    }

    pub(in crate::scene) fn test_face(p: Pass, glow: bool) -> FaceDraw {
        FaceDraw {
            te_index: 0,
            record: 0,
            cmd: DrawCmd {
                index_count: 6,
                first_index: 0,
                base_vertex: 0,
                record: 0,
                bounds: [0.0; 4],
            },
            base_slot: 0,
            tex_id: Uuid::nil(),
            aux_tex: [Uuid::nil(); 3],
            bump_height_source: Uuid::nil(),
            te_alpha: 1.0,
            pbr_alpha: None,
            waiting_pbr: false,
            legacy_alpha: None,
            legacy_glare: false,
            two_sided: false,
            repeats: 1.0,
            glow,
            shines: false,
            pass: p,
            glow_pool: false,
            rez_glow: false,
            system: None,
            layer: None,
            first_person_hidden: false,
        }
    }

    #[test]
    fn zero_alpha_gltf_mask_keeps_an_independent_outline_while_opaque_keeps_its_solid_outline() {
        for two_sided in [false, true] {
            for (pbr_alpha, independent) in [(0, false), (2, true)] {
                let mut face = FaceDraw {
                    pbr_alpha: Some(pbr_alpha),
                    te_alpha: 0.0,
                    two_sided,
                    ..test_face(Pass::Opaque, false)
                };
                face.pass = classify(&face, AlphaKind::Opaque);
                let g = ObjGpu {
                    faces: vec![face],
                    ..Default::default()
                };
                let mut solid = Vec::new();
                let mut prims = OutlinePrims::default();
                g.collect_outline(None, false, true, &mut solid, &mut prims, g.faces.iter().map(|f| f.cmd));
                assert_eq!(prims.prims.len(), usize::from(independent));
                assert_eq!(prims.draws.len(), usize::from(independent));
                assert_eq!(solid.len(), usize::from(!independent));
            }
        }
    }

    #[test]
    fn generated_bump_height_source_receives_face_texture_usage() {
        let source = Uuid::from_u128(42);
        let mut face = test_face(Pass::Opaque, false);
        face.bump_height_source = source;
        face.repeats = 2.0;
        let mut usage = Vec::new();
        note_face_usage(&mut usage, &face, 256.0, true, FaceOwner::Resident);
        assert!(usage.contains(&(source, texture_importance::per_repeats(256.0, 2.0), true, FaceOwner::Resident)));
    }

    /// #4517: an emissive mask on a transparent face blends like any
    /// transparent face (texture alpha = opacity), as in the Legacy Viewer;
    /// on an opaque face it stays an emissive mask.
    #[test]
    fn emissive_mask_is_dropped_on_a_transparent_face() {
        use legacy_mat::alpha_mode::{BLEND, EMISSIVE, MASK, NONE};
        assert!(emissive_mask_applies(EMISSIVE, 1.0));
        assert!(emissive_mask_applies(EMISSIVE, 0.999));
        assert!(!emissive_mask_applies(EMISSIVE, 0.99));
        assert!(!emissive_mask_applies(EMISSIVE, 0.5));
        for other in [NONE, BLEND, MASK] {
            assert!(!emissive_mask_applies(other, 1.0));
        }
    }

    /// materialF.glsl (blend): a transparent texture under a glossy or shiny
    /// legacy material still shows its reflections (alpha = max(texture
    /// alpha, glare)), the "wet" layers over mesh bodies (#1420). Without
    /// one, or not blended, the transparent texture stays hidden.
    #[test]
    fn transparent_texture_under_a_glaring_legacy_material_is_blended() {
        let face = |glare: bool, legacy: Option<u8>, te_alpha: f32| FaceDraw {
            base_slot: aurora_render::textures::TRANSPARENT,
            legacy_glare: glare,
            legacy_alpha: legacy,
            te_alpha,
            ..test_face(Pass::Hidden, false)
        };
        let blend = Some(legacy_mat::alpha_mode::BLEND);
        let none = Some(legacy_mat::alpha_mode::NONE);
        let mask = Some(legacy_mat::alpha_mode::MASK);
        assert_eq!(classify(&face(true, blend, 1.0), AlphaKind::Mask), Pass::Blend);
        assert_eq!(classify(&face(true, none, 0.5), AlphaKind::Mask), Pass::Blend);
        assert_eq!(classify(&face(false, blend, 1.0), AlphaKind::Mask), Pass::Hidden);
        assert_eq!(classify(&face(true, none, 1.0), AlphaKind::Mask), Pass::Hidden);
        assert_eq!(classify(&face(true, mask, 1.0), AlphaKind::Mask), Pass::Hidden);
        // a zero face color alpha hides it whatever the material
        assert_eq!(classify(&face(true, blend, 0.0), AlphaKind::Mask), Pass::Hidden);
    }

    #[test]
    fn hide_water_is_invisible_but_keeps_its_gpu_exclusion_draw() {
        let mut face = FaceDraw {
            tex_id: aurora_prim::te::WATER_EXCLUSION_TEXTURE,
            base_slot: aurora_render::textures::TRANSPARENT,
            ..test_face(Pass::Hidden, true)
        };
        assert_eq!(classify(&face, AlphaKind::Mask), Pass::Hidden);
        assert!(face.water_exclusion());
        assert_eq!(
            cull_face(&face, 0, true).bits,
            aurora_render::gpu_cull::pass::WATER_EXCLUSION | FACE_FIRST
        );
        assert!(!is_special(&[face]), "a hidden water mask must not add glow draws");
        face.te_alpha = 0.5;
        assert!(!face.water_exclusion());
        face.te_alpha = 1.0;
        face.pbr_alpha = Some(0);
        assert!(!face.water_exclusion());
        face.pbr_alpha = None;
        face.tex_id = aurora_prim::te::TRANSPARENT_TEXTURE;
        assert!(!face.water_exclusion(), "ordinary transparency must not hide water");
    }

    /// LLVOAvatar::renderSkinned / renderTransparent: the system body is
    /// alpha-tested and never blended, whatever the alpha of its bake; hair,
    /// eyelashes and skirt are blended, and alpha-tested as well.
    #[test]
    fn system_body_parts_follow_the_avatar_pool_not_their_bake_alone() {
        let part = |name: &str, tex: AlphaKind| {
            let mut f = FaceDraw {
                system: Some(SystemPart::of(name)),
                ..test_face(Pass::Hidden, false)
            };
            f.pass = classify(&f, tex);
            (f.pass, f.record_flags())
        };
        for body in ["head", "upper", "lower", "eye_left", "eye_right"] {
            assert_eq!(part(body, AlphaKind::Opaque), (Pass::Opaque, 0), "{body}");
            assert_eq!(part(body, AlphaKind::Mask), (Pass::Mask, flags::ALPHA_MASK), "{body}");
            assert_eq!(part(body, AlphaKind::Blend), (Pass::Mask, flags::ALPHA_MASK), "{body}");
        }
        for soft in ["hair", "eyelashes", "skirt"] {
            assert_eq!(part(soft, AlphaKind::Opaque), (Pass::Opaque, 0), "{soft}");
            assert_eq!(part(soft, AlphaKind::Mask), (Pass::Mask, flags::ALPHA_MASK), "{soft}");
            assert_eq!(
                part(soft, AlphaKind::Blend),
                (Pass::Blend, flags::ALPHA_BLEND | flags::ALPHA_MASK),
                "{soft}"
            );
        }
        // a part hidden by an invisible bake or a worn mesh stays hidden
        let hidden = FaceDraw {
            system: Some(SystemPart::Body),
            te_alpha: 0.0,
            ..test_face(Pass::Hidden, false)
        };
        assert_eq!(classify(&hidden, AlphaKind::Blend), Pass::Hidden);
        // the other blended faces are not alpha-tested
        let prim = FaceDraw {
            pass: Pass::Blend,
            ..test_face(Pass::Blend, false)
        };
        assert_eq!(prim.record_flags(), flags::ALPHA_BLEND);
    }

    /// The build tools default a face to Alpha blending from the texture's
    /// alpha channel, and offer Alpha mode for it: a channel with no
    /// see-through texel stays in the opaque pass with or without that
    /// material, and an explicit Mask leaves it.
    #[test]
    fn blending_an_opaque_alpha_channel_keeps_the_opaque_pass() {
        let alpha = [AlphaKind::Opaque];
        let channel = [true];
        let face = |legacy: Option<u8>| FaceDraw {
            legacy_alpha: legacy,
            base_slot: 0,
            ..test_face(Pass::Hidden, false)
        };
        for legacy in [None, Some(legacy_mat::alpha_mode::BLEND), Some(legacy_mat::alpha_mode::NONE)] {
            assert_eq!(face_mode(&face(legacy), &alpha, &channel, true).0, Pass::Opaque);
        }
        assert_eq!(
            face_mode(&face(Some(legacy_mat::alpha_mode::MASK)), &alpha, &channel, true).0,
            Pass::Mask
        );
    }

    /// LLFace::canRenderAsMask: a texture whose alpha looks binary is
    /// alpha-tested on a plain face only. The faces of a rigged mesh or of a
    /// HUD attachment, and a glowing face, stay blended with their soft
    /// edges; an explicit mask (legacy or glTF) stays a mask everywhere.
    #[test]
    fn soft_alpha_stays_blended_where_ll_never_auto_masks() {
        let alpha = [AlphaKind::Mask];
        let channel = [true];
        let pass = |f: FaceDraw, maskable_object: bool| face_mode(&f, &alpha, &channel, maskable_object).0;
        let plain = test_face(Pass::Hidden, false);
        let glowing = test_face(Pass::Hidden, true);
        assert_eq!(pass(plain, true), Pass::Mask);
        assert_eq!(pass(FaceDraw { two_sided: true, ..plain }, true), Pass::MaskTwoSided);
        // rigged or HUD object, glowing face
        assert_eq!(pass(plain, false), Pass::Blend);
        assert_eq!(pass(glowing, true), Pass::Blend);
        // the rez effect's glow is not the face's own
        assert_eq!(pass(FaceDraw { rez_glow: true, ..glowing }, true), Pass::Mask);
        // a see-through face color or a blending material blends anyway
        assert_eq!(pass(FaceDraw { te_alpha: 0.5, ..plain }, true), Pass::Blend);
        let blending = FaceDraw {
            legacy_alpha: Some(legacy_mat::alpha_mode::BLEND),
            ..plain
        };
        assert_eq!(pass(blending, true), Pass::Blend);
        for maskable_object in [true, false] {
            for f in [plain, glowing] {
                let legacy_mask = FaceDraw {
                    legacy_alpha: Some(legacy_mat::alpha_mode::MASK),
                    ..f
                };
                assert_eq!(pass(legacy_mask, maskable_object), Pass::Mask);
                assert_eq!(pass(FaceDraw { pbr_alpha: Some(2), ..f }, maskable_object), Pass::Mask);
            }
        }
        // a system avatar part follows the avatar pool
        let skirt = FaceDraw {
            system: Some(SystemPart::Transparent),
            ..plain
        };
        assert_eq!(pass(skirt, false), Pass::Mask);
    }

    /// LLVolumeGeometryManager::registerFace: an alpha-tested face without a
    /// material cuts its alpha at 0.33, not at one half.
    #[test]
    fn a_face_without_material_cuts_its_alpha_at_a_third() {
        let rec = te_record_base(Mat4::IDENTITY, &TextureFace::default());
        assert_eq!(rec.params[3], 0.33);
    }

    /// LLVolumeGeometryManager::rebuildGeom / genDrawInfo: a zero base color
    /// alpha hides a blended glTF face only. An opaque one ignores it and a
    /// masked one is left to the shader's cutoff; a Blinn-Phong face with a
    /// zero alpha stays hidden.
    #[test]
    fn zero_alpha_hides_a_gltf_face_only_when_blended() {
        let face = |pbr_alpha: Option<u8>, two_sided: bool| FaceDraw {
            te_alpha: 0.0,
            pbr_alpha,
            two_sided,
            ..test_face(Pass::Hidden, false)
        };
        for tex in [AlphaKind::Opaque, AlphaKind::Mask, AlphaKind::Blend] {
            assert_eq!(classify(&face(Some(0), false), tex), Pass::Opaque, "{tex:?}");
            assert_eq!(classify(&face(Some(0), true), tex), Pass::OpaqueTwoSided, "{tex:?}");
            assert_eq!(classify(&face(Some(2), false), tex), Pass::Mask, "{tex:?}");
            assert_eq!(classify(&face(Some(2), true), tex), Pass::MaskTwoSided, "{tex:?}");
            assert_eq!(classify(&face(Some(1), false), tex), Pass::Hidden, "{tex:?}");
            assert_eq!(classify(&face(None, false), tex), Pass::Hidden, "{tex:?}");
        }
        assert!(!face(Some(0), false).fully_transparent());
        assert!(!face(Some(2), false).fully_transparent());
        assert!(face(Some(1), false).fully_transparent());
        assert!(face(None, false).fully_transparent());
        // a faint blended face is still drawn
        let faint = FaceDraw {
            te_alpha: 0.01,
            ..face(Some(1), false)
        };
        assert_eq!(classify(&faint, AlphaKind::Opaque), Pass::Blend);
    }

    #[test]
    fn transparency_toggle_rebuilds_invisible_animesh_once_and_preserves_face_selection() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for event in crate::demo::events() {
            world.apply(event);
        }
        let mut objects = crate::demo::animesh_objects(crate::demo::ANIMESH_MESH);
        crate::demo::make_animesh_invisible(&mut objects);
        world.apply(NetEvent::ObjectUpdates {
            handle: world.main_region.unwrap(),
            objects,
        });
        let index = |local| world.objects.iter().find(|(_, o)| o.key.local_id == local).unwrap().0;
        let (opaque, invisible_root, invisible_mesh) = (index(9200), index(9201), index(9202));
        let unrigged_children = [index(9205), index(9206)];
        let mut scene = Scene::new(Default::default(), lib);
        let selection = HashMap::from([(invisible_mesh, 1)]);
        scene.set_face_selection(&mut world, selection.clone());
        let clean = |scene: &mut Scene, world: &mut World| {
            scene.sets.dirty.take();
            for object in world.objects.slots.iter_mut().flatten() {
                object.material_dirty = false;
                object.render.needs_records = false;
            }
        };
        clean(&mut scene, &mut world);
        scene.set_debug_alpha(&mut world, Some(false));
        for idx in [invisible_root, invisible_mesh].into_iter().chain(unrigged_children) {
            let object = world.objects.get(idx).unwrap();
            assert!(object.material_dirty && object.render.needs_records);
            assert!(scene.sets.dirty.contains(idx));
        }
        assert!(!world.objects.get(opaque).unwrap().material_dirty);
        for idx in unrigged_children {
            let object = world.objects.get(idx).unwrap();
            assert!(object.visual_volume().is_mesh());
            assert_eq!(object.visual_volume().sculpt.unwrap().texture, crate::demo::ANIMESH_UNRIGGED_MESH);
            assert!(Scene::skeleton_owner(&world, idx).is_some());
        }
        assert_eq!(Scene::skeleton_owner(&world, invisible_mesh).unwrap().1, invisible_root);
        clean(&mut scene, &mut world);
        // An unchanged overlay and its independent rigged filter need no
        // material rebuild: only the draw lists change.
        scene.set_debug_alpha(&mut world, Some(false));
        scene.set_debug_alpha(&mut world, Some(true));
        assert_eq!(scene.sets.dirty.len(), 0);
        assert!(!world.objects.get(invisible_mesh).unwrap().material_dirty);
        scene.set_debug_alpha(&mut world, None);
        assert!(world.objects.get(invisible_mesh).unwrap().material_dirty);
        assert_eq!(scene.selection_faces, selection);
        clean(&mut scene, &mut world);
        scene.set_debug_alpha(&mut world, None);
        assert_eq!(scene.sets.dirty.len(), 0);
        scene.set_debug_alpha(&mut world, Some(true));
        assert!(scene.sets.dirty.contains(invisible_mesh));
    }

    #[test]
    fn selecting_opaque_faces_keeps_records_and_transparent_faces_rebuild_only_on_changes() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for event in crate::demo::events().into_iter().chain(crate::demo::face_selection_events(false)) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99620)).unwrap();
        let object = world.objects.get_mut(idx).unwrap();
        Arc::make_mut(object.te.as_mut().unwrap()).faces[0].color[3] = 0.0;
        object.render.needs_records = false;
        object.material_dirty = false;
        let mut scene = Scene::new(Default::default(), lib);
        scene.set_face_selection(&mut world, HashMap::from([(idx, 1 << 1)]));
        assert!(!world.objects.get(idx).unwrap().render.needs_records);
        scene.set_face_selection(&mut world, HashMap::from([(idx, (1 << 1) | 1)]));
        assert!(world.objects.get(idx).unwrap().render.needs_records);
        assert!(world.objects.get(idx).unwrap().material_dirty);
        world.objects.get_mut(idx).unwrap().render.needs_records = false;
        world.objects.get_mut(idx).unwrap().material_dirty = false;
        scene.set_face_selection(&mut world, HashMap::from([(idx, (1 << 1) | 1)]));
        assert!(!world.objects.get(idx).unwrap().render.needs_records);
        scene.set_face_selection(&mut world, HashMap::from([(idx, 1)]));
        assert!(!world.objects.get(idx).unwrap().render.needs_records);
        scene.set_face_selection(&mut world, HashMap::new());
        assert!(world.objects.get(idx).unwrap().render.needs_records);
    }

    /// With "Show highlight" off the halo's faces are empty and the picked
    /// faces alone are set (`face_picks`): the object stays visited every
    /// frame, so the pattern does not blink with the usage frames. This tests
    /// the `has_picks` helper the two visit predicates call, not the predicates
    /// themselves (a capture covers those).
    #[test]
    fn pattern_picks_alone_keep_an_object_visited() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        let mut scene = Scene::new(Default::default(), lib);
        assert!(!scene.has_picks(7), "nothing picked: no extra visit");
        scene.set_face_pattern(&mut world, &HashMap::from([(7, 1 << 3)]));
        assert!(scene.selection_faces.is_empty());
        assert!(scene.has_picks(7));
        assert!(!scene.has_picks(8), "another object");
        assert_eq!(scene.picked_faces(7), 1 << 3);
        // the halo's pulse is not the pattern's to time
        assert!(scene.selection_changed.is_none());
        scene.set_face_selection(&mut world, HashMap::from([(7, 1 << 5)]));
        assert_eq!(scene.picked_faces(7), (1 << 3) | (1 << 5));
        scene.set_face_pattern(&mut world, &HashMap::new());
        assert_eq!(scene.picked_faces(7), 1 << 5, "the halo's own face stays");
        scene.set_face_selection(&mut world, HashMap::new());
        assert!(!scene.has_picks(7));
    }

    /// A fully transparent face picked for the pattern alone (highlight off)
    /// gets its record, and loses it when the pick is cleared.
    #[test]
    fn invisible_face_picked_for_the_pattern_alone_gets_and_loses_its_record() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for event in crate::demo::events().into_iter().chain(crate::demo::face_selection_events(false)) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99620)).unwrap();
        let object = world.objects.get_mut(idx).unwrap();
        Arc::make_mut(object.te.as_mut().unwrap()).faces[0].color[3] = 0.0;
        object.render.needs_records = false;
        object.material_dirty = false;
        let mut scene = Scene::new(Default::default(), lib);
        // a visible face: no rebuild
        scene.set_face_pattern(&mut world, &HashMap::from([(idx, 1 << 1)]));
        assert!(!world.objects.get(idx).unwrap().render.needs_records);
        // the invisible face: rebuilt, and the record is no longer skipped
        scene.set_face_pattern(&mut world, &HashMap::from([(idx, (1 << 1) | 1)]));
        assert!(world.objects.get(idx).unwrap().render.needs_records);
        assert!(world.objects.get(idx).unwrap().material_dirty);
        assert!(scene.selection_faces.is_empty());
        assert_ne!(scene.picked_faces(idx) & 1, 0, "its record is made");
        world.objects.get_mut(idx).unwrap().render.needs_records = false;
        world.objects.get_mut(idx).unwrap().material_dirty = false;
        scene.set_face_pattern(&mut world, &HashMap::from([(idx, (1 << 1) | 1)]));
        assert!(!world.objects.get(idx).unwrap().render.needs_records, "unchanged: no rebuild");
        scene.set_face_pattern(&mut world, &HashMap::new());
        assert!(world.objects.get(idx).unwrap().render.needs_records, "cleared: the record goes");
        assert_eq!(scene.picked_faces(idx), 0);
        assert!(scene.selection_changed.is_none());
    }

    #[test]
    fn high_texture_entry_selection_does_not_wrap_onto_another_face() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        for event in crate::demo::events().into_iter().chain(crate::demo::face_selection_events(false)) {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(99620)).unwrap();
        let object = world.objects.get_mut(idx).unwrap();
        Arc::make_mut(object.te.as_mut().unwrap()).faces[44].color[3] = 0.0;
        object.render.needs_records = false;
        object.material_dirty = false;
        let mut scene = Scene::new(Default::default(), lib);
        scene.set_face_selection(&mut world, HashMap::from([(idx, 1u64 << 12)]));
        assert!(!world.objects.get(idx).unwrap().render.needs_records);
        scene.set_face_selection(&mut world, HashMap::from([(idx, (1u64 << 12) | (1u64 << 44))]));
        assert!(world.objects.get(idx).unwrap().render.needs_records);
        world.objects.get_mut(idx).unwrap().render.needs_records = false;
        scene.set_face_selection(&mut world, HashMap::from([(idx, (1u64 << 12) | (1u64 << 44))]));
        assert!(!world.objects.get(idx).unwrap().render.needs_records);
        scene.set_face_selection(&mut world, HashMap::from([(idx, 1u64 << 12)]));
        assert!(world.objects.get(idx).unwrap().render.needs_records);
    }

    #[test]
    fn selection_pulse_ends_and_unchanged_frames_do_not_restart_it() {
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        let mut scene = Scene::new(Default::default(), lib);
        let selected = HashMap::from([(7, 1 << 3)]);
        scene.set_face_selection(&mut world, selected.clone());
        let at = scene.selection_changed.unwrap();
        assert!((scene.selection_pulse(at, false) - 0.18).abs() < 1e-6);
        assert!(scene.selection_pulse(at + std::time::Duration::from_millis(350), false) < 0.05);
        scene.set_face_selection(&mut world, selected);
        assert_eq!(scene.selection_changed, Some(at));
        assert_eq!(scene.selection_pulse(at + std::time::Duration::from_millis(700), false), 0.0);
        scene.reveal_selected_faces();
        assert!(scene.selection_pulse(Instant::now(), false) > 0.17);
        scene.set_face_selection(&mut world, HashMap::new());
        assert_eq!(scene.selection_pulse(Instant::now(), false), 0.0);
    }

    #[test]
    fn face_drop_hover_repeats_the_selection_flash_until_feedback_ends() {
        use std::time::Duration;
        let lib = Arc::new(AvatarLibrary::load());
        let mut world = World::new(lib.clone());
        let mut scene = Scene::new(Default::default(), lib);
        scene.set_face_selection(&mut world, HashMap::from([(7, 1 << 3)]));
        let at = scene.selection_changed.unwrap();
        for cycle in 0..10 {
            let start = at + Duration::from_millis(cycle * 700);
            assert!((scene.selection_pulse(start, true) - 0.18).abs() < 1e-6);
            assert!(scene.selection_pulse(start + Duration::from_millis(600), true) < 0.01);
        }
        let later = at + Duration::from_secs(7);
        assert_eq!(scene.selection_pulse(later, false), 0.0, "ordinary selection must not keep looping");
        scene.set_face_selection(&mut world, HashMap::new());
        assert_eq!(scene.selection_pulse(later, true), 0.0, "leaving the face removes the effect");
    }

    /// The GPU culling (reference of cull.wgsl, `gpu_cull::face_bins`) takes
    /// the same decisions as the CPU lists for random objects, avatars and
    /// avatar states: main view bins, shadow casters, reflections, probes
    /// and visible objects.
    #[test]
    fn gpu_culling_matches_the_cpu_lists() {
        use aurora_render::gpu_cull::{BIN_PROBE, BIN_REFL_WATER, BIN_SHADOW, BIN_SHADOW_ALPHA, CullFrame, face_bins, frame_flags};
        let mut seed = 0x853c_49e6_748f_ea9bu64;
        let mut rand = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as u32
        };
        let eye = Vec3::new(128.0, 128.0, 25.0);
        let view_m = glam::camera::rh::view::look_at_mat4(eye, eye + Vec3::new(1.0, 0.3, -0.1), Vec3::Z);
        let fov = 1.0f32;
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 16.0 / 9.0, 0.1);
        let view = CullView::new(proj * view_m, eye, 900.0, fov);
        let passes = [
            Pass::Opaque,
            Pass::OpaqueTwoSided,
            Pass::Mask,
            Pass::MaskTwoSided,
            Pass::Blend,
            Pass::Hidden,
        ];
        let n = 4000usize;
        // anchors of worn objects (whole metres: the same sum to the bit
        // on both sides)
        let anchor_at: Vec<Vec3> = (0..32)
            .map(|_| Vec3::new(rand(100) as f32, rand(100) as f32, rand(20) as f32))
            .collect();
        let palettes: Vec<[[f32; 4]; 4]> = anchor_at.iter().map(|t| Mat4::from_translation(*t).to_cols_array_2d()).collect();
        let mut gpu: Vec<ObjGpu> = (0..n).map(|_| ObjGpu::default()).collect();
        let mut refs = vec![None; n];
        for (i, g) in gpu.iter_mut().enumerate() {
            g.center = eye + Vec3::new(rand(400) as f32 - 200.0, rand(400) as f32 - 200.0, rand(60) as f32 - 30.0);
            g.radius = 0.02 + rand(400) as f32 * 0.01;
            g.is_avatar = rand(12) == 0;
            if g.is_avatar {
                g.posed_sphere = (rand(2) == 0).then(|| (g.center + Vec3::Z, 0.9));
            } else if rand(4) == 0 {
                // an attachment, sometimes of an index that is no avatar
                let wearer = rand(n as u32);
                g.owner_avatar = Some(wearer as usize);
                if rand(2) == 0 {
                    // placed by the GPU: the table holds its sphere
                    // relative to the anchor
                    let matrix = rand(anchor_at.len() as u32);
                    refs[i] = Some(anchors::AnchorRef { wearer, slot: 1, matrix });
                    g.local_center = g.center - anchor_at[matrix as usize];
                }
            }
            g.rigged = rand(6) == 0;
            g.hud = rand(40) == 0;
            g.skeleton_owner = (rand(10) == 0).then(Uuid::new_v4);
            let faces = rand(3) as usize;
            g.faces = (0..faces).map(|_| test_face(passes[rand(6) as usize], false)).collect();
        }
        let full: Vec<bool> = (0..n).map(|i| gpu[i].is_avatar && rand(3) != 0).collect();
        let complex: Vec<bool> = (0..n).map(|i| gpu[i].is_avatar && rand(5) == 0).collect();
        let loading: Vec<bool> = (0..n).map(|i| gpu[i].is_avatar && rand(6) == 0).collect();
        for i in 0..n {
            let mut st = 0;
            for (on, bit) in [
                (full[i], avatar_state::FULL),
                (complex[i], avatar_state::TOO_COMPLEX),
                (loading[i], avatar_state::LOADING),
            ] {
                if on {
                    st |= bit;
                }
            }
            gpu[i].cull_state = st;
        }
        let ctx = CullCtx {
            view: &view,
            draw_distance: 128.0,
            shadow_distance: 128.0,
            reflection_distance: 64.0,
            shadows: true,
            reflections: true,
            shelter: false,
        };
        let gview = GpuCullView {
            first_person: None,
            planes: view.planes,
            eye,
            draw_distance: ctx.draw_distance,
            edge: [0.0; 2],
            shadow_distance: ctx.shadow_distance,
            reflection_distance: ctx.reflection_distance,
            pixel_scale: view.screen_height / view.tan_half_fov,
            shadows: true,
            reflections: true,
        };
        // cascades and reflection views that hold everything: the bins then
        // show the CPU's casts / reflects decisions
        let all = Mat4::from_scale(Vec3::splat(1e-5));
        let flags = frame_flags::SHADOWS | frame_flags::REFLECTIONS | frame_flags::WATER | frame_flags::PROBE | frame_flags::BLEND_CASTS;
        let mut frame = CullFrame::new(
            &gview,
            &[all; 3],
            &[aurora_render::shadow_cull::CASTER_PLANES_ALL; 3],
            0.0,
            [Mat4::IDENTITY; 3],
            [None; aurora_render::projector_shadows::MAX_PROJECTOR_SHADOWS],
            None,
            flags,
        );
        frame.water = [[0.0, 0.0, 0.0, 1.0]; 6];
        frame.probe = frame.water;
        frame.probe_eye = [0.0, 0.0, 0.0, 1e9];
        frame.sizes[1] = n as u32;
        let objects: Vec<CullObject> = gpu.iter().enumerate().map(|(i, g)| g.cull_object(i, refs[i])).collect();
        let spheres = aurora_render::gpu_cull::world_spheres(&objects, &palettes, &[], &[]);
        let mut faces = Vec::new();
        let mut owner = Vec::new();
        for (i, g) in gpu.iter().enumerate() {
            for (fi, f) in g.faces.iter().enumerate() {
                faces.push(cull_face(f, i, fi == 0));
                owner.push((i, fi));
            }
        }
        let (mut drawn, mut casting) = (0, 0);
        for (k, &(i, fi)) in owner.iter().enumerate() {
            let g = &gpu[i];
            let f = &g.faces[fi];
            let (m, visible) = face_bins(&frame, &faces, &objects, &spheres, k);
            let vis = object_visibility(g, i, &ctx, |a| full.get(a).copied().unwrap_or(true), |a| complex[a], |a| loading[a]);
            let solid = matches!(f.pass, Pass::Opaque | Pass::OpaqueTwoSided | Pass::Mask | Pass::MaskTwoSided);
            let (main, casts, refl, probe, in_view) = match &vis {
                Some(v) => (
                    v.in_view && solid,
                    v.casts && f.pass != Pass::Hidden,
                    v.reflects && solid,
                    v.probes && solid && g.avatar(i).is_none() && g.skeleton_owner.is_none(),
                    v.in_view,
                ),
                None => (false, false, false, false, false),
            };
            assert_eq!(m & 0xf != 0, main, "main view, object {i}");
            if main {
                assert_eq!(m & 0xf, 1 << (f.pass.gpu_code() - 1), "pass bin, object {i}");
            }
            // depth only unless the face's shadow is alpha tested
            let (bin, other) = if f.pass.record_flags() == 0 {
                (BIN_SHADOW, BIN_SHADOW_ALPHA)
            } else {
                (BIN_SHADOW_ALPHA, BIN_SHADOW)
            };
            assert_eq!(m >> bin & 7 == 7, casts, "shadows, object {i}");
            assert_eq!(m >> other & 7, 0, "shadows of the other kind, object {i}");
            assert_eq!(m >> BIN_REFL_WATER & 1 == 1, refl, "reflection, object {i}");
            assert_eq!(m >> BIN_PROBE & 1 == 1, probe, "probe, object {i}");
            assert_eq!(visible, in_view && fi == 0, "visible object {i}");
            drawn += main as u32;
            casting += casts as u32;
        }
        assert!(
            drawn > 50 && casting > 100,
            "the scene exercises the tests ({drawn} drawn, {casting} casting)"
        );
    }

    /// setAllObjectPBRDefaultTextures: the loaded plain materials of the
    /// volumes in the world at the toggle, not the worn ones nor a face with
    /// an override.
    #[test]
    fn rlva_camera_texture_covers_the_plain_materials_loaded_at_the_toggle() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let faces = [(0, a), (1, b), (2, c), (3, Uuid::nil())];
        let loaded = |id: &Uuid| *id != c;
        let covered: Vec<Uuid> = rlva_pbr_covered_faces(false, &faces, |face| face == 1, loaded).collect();
        assert_eq!(covered, vec![a], "b has an override, c is still loading");
        assert_eq!(rlva_pbr_covered_faces(true, &faces, |_| false, loaded).count(), 0, "worn");
    }
}
