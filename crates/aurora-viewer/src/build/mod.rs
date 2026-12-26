// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Firestorm] llmath/llbbox.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloaterimport.cpp
//     Copyright (c) 2013 Techwolf Lupindo
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloaterimport.h
//     Copyright (c) 2012 Techwolf Lupindo
//     originally LGPL 2.1 only
//   [Firestorm] newview/llagentcamera.cpp, newview/llagentcamera.h,
//   newview/llfloatertools.cpp, newview/llfloatertools.h,
//   newview/llglsandbox.cpp, newview/llmanip.cpp, newview/llmanip.h,
//   newview/llmanipscale.cpp, newview/llmanipscale.h,
//   newview/llmaniptranslate.cpp, newview/llmaniptranslate.h,
//   newview/llpanelcontents.cpp, newview/llpanelcontents.h,
//   newview/llpanelface.cpp, newview/llpanelface.h, newview/llpanelobject.cpp,
//   newview/llpanelobject.h, llprimitive/llprimitive.cpp,
//   llprimitive/llprimitive.h, newview/llreflectionmap.cpp,
//   newview/llreflectionmap.h, llmessage/llregionflags.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h, llui/llspinctrl.cpp,
//   llui/llspinctrl.h, newview/lltoolbrush.cpp, newview/lltoolbrush.h,
//   newview/lltoolcomp.cpp, newview/lltoolcomp.h,
//   newview/lltooldraganddrop.cpp, newview/lltooldraganddrop.h,
//   newview/lltoolface.cpp, newview/lltoolface.h, newview/lltoolfocus.cpp,
//   newview/lltoolfocus.h, newview/lltoolgrab.cpp, newview/lltoolgrab.h,
//   newview/lltoolmgr.cpp, newview/lltoolmgr.h, newview/lltoolpie.cpp,
//   newview/lltoolpie.h, newview/lltoolplacer.cpp, newview/lltoolplacer.h,
//   newview/lltoolselect.cpp, newview/lltoolselect.h,
//   newview/lltoolselectland.cpp, newview/lltoolselectland.h,
//   newview/lltoolselectrect.cpp, newview/lltoolselectrect.h,
//   newview/llviewercamera.cpp, newview/llviewercamera.h,
//   newview/llviewerjointattachment.cpp, newview/llviewerjointattachment.h,
//   newview/llviewermenu.cpp, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llviewerobjectlist.cpp,
//   newview/llviewerobjectlist.h, newview/llviewerwindow.cpp,
//   newview/llviewerwindow.h, newview/llvovolume.cpp, newview/llvovolume.h,
//   newview/llworld.cpp, newview/llworld.h, newview/pipeline.cpp,
//   newview/pipeline.h, llmath/xform.h
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, selection filters; grass
//     and tree selection from Cinder Roxley, Alchemy viewer, after McCabe
//     Maxsted, InWorldz viewer), Kadah Coba (FS:KC, Copy Keys, toolbox
//     expander, new prim defaults), Zi Ree (FS:Zi, attachment spinners),
//     Cinder Roxley (FS:CR, decimal precision), Beq Janus (FS:Beq, physics
//     shape in edit), Alexie Birman (patch, rez under land group), Armin
//     Weatherwax (AW, OpenSim limits) and Kitty Barnett (RLVa:KB, what RLVa
//     keeps from Delete)
//   [Firestorm] newview/qtoolalign.cpp, newview/qtoolalign.h
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by Qarl Fizz (Qarl's align tool) and Liny Odell (FS:LO,
//     Firestorm port)
//   [Firestorm] newview/rlvactions.cpp, newview/rlvactions.h, newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/app_settings/settings.xml,
//   newview/skins/default/xui/en/menu_viewer.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Techwolf Lupindo (FS:Techwolf Lupindo, default build
//     preferences of new objects)
//   [Second Life viewer] newview/llselectmgr.cpp, newview/llviewerobject.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/llpanelobject.cpp, newview/llselectmgr.cpp,
//   newview/llviewerobject.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kadah Coba (Alchemy commit, worn child spinners) and
//     Kitty Barnett (RLVa:KB, what RLVa keeps from Delete)
//   [Alchemy] newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Build tools: selecting objects, moving / rotating / stretching them with
//! the manipulators, creating prims and terraforming, as in Firestorm
//! (LLToolMgr, LLSelectMgr, LLManipTranslate / Rotate / Scale, LLToolPlacer,
//! LLToolBrushLand; originally LGPL 2.1 sources).
//!
//! The selection is local to the viewer and mirrored to the simulators with
//! ObjectSelect / ObjectDeselect. Drags change the objects locally every
//! frame and send MultipleObjectUpdate when the mouse is released (stretching
//! also every 0.1 s, like LLManipScale).

mod admin;
#[cfg(test)]
mod admin_tests;
pub mod align;
pub mod anim_pause;
#[cfg(test)]
mod bar_click_tests;
pub mod contents;
pub mod contents_drop;
pub mod costs;
mod cycle;
pub mod deep_perms;
#[cfg(test)]
mod delete_tests;
pub mod demo;
pub mod demo_sim;
pub mod draw;
mod edge_pan;
pub mod edits;
pub mod export;
pub mod face_buttons;
pub mod geom;
pub mod grab;
pub mod hud_drag;
pub mod land;
pub mod layout;
mod linking;
pub mod manip;
mod material_preview;
pub mod mesh_physics;
use material_preview::MaterialTabKey;
pub mod materials;
mod new_defaults;
pub use new_defaults::{FrameMove, created_fits, follow_origin};
mod object_snap;
pub mod particle_editor;
pub mod place;
pub mod planar_align;
mod property_query;
pub mod replace;
#[cfg(test)]
mod save_to_contents_tests;
pub mod script_queue;
#[cfg(test)]
mod selection_tests;
#[cfg(test)]
mod shape_capture_tests;
pub mod shapes;
#[cfg(test)]
mod take_tests;
pub mod task_inventory;
pub mod texture_copy;
mod tool_windows;
pub mod ui;

use crate::scene::Scene;
use crate::world::World;
use crate::world::objects::{LocalAppearance, ObjKey};
use aurora_net::build::{BuildCmd, ObjectProps, TransformUpdate, derez};
use aurora_net::{NetCommand, RegionHandle};
use geom::{Cam, RectCover, verts_in_rect};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// LL_PCODE_* / FLAGS_CREATE_SELECTED of object updates (llprimitive.h).
pub const FLAGS_CREATE_SELECTED: u32 = 1 << 1;
/// REGION_FLAGS_BLOCK_TERRAFORM (llregionflags.h).
pub const REGION_FLAGS_BLOCK_TERRAFORM: u32 = 1 << 6;
/// MaxSelectDistance and MaxDragDistance defaults (settings.xml).
pub const MAX_SELECT_DISTANCE: f32 = 128.0;
pub const MAX_DRAG_DISTANCE: f32 = 48.0;
/// LLToolPlacer::raycastForNewObjPos: the simulator ray's length through
/// an object hit while the select distance is not limited.
const UNLIMITED_PLACEMENT_RAY: f32 = 129.0;
/// SL prim size limits (llmath/xform.h: DEFAULT_MIN_PRIM_SCALE / MAX).
pub const MIN_PRIM_SCALE: f32 = 0.01;
pub const MAX_PRIM_SCALE: f32 = 64.0;
/// The highest place of an object, LLWorld::getRegionMaxHeight (llmath/xform.h
/// SL_MAX_OBJECT_Z, and OS_MAX_OBJECT_Z on an OpenSim grid). The Second Life
/// viewer and Alchemy keep 4096 m everywhere; Firestorm's limit follows the
/// grid, since OpenSim takes objects up to 10,000 m (#6079).
/// `World::max_object_height` gives the one that applies.
pub const MAX_OBJECT_Z: f32 = 4096.0;
pub const OPENSIM_MAX_OBJECT_Z: f32 = 10_000.0;

/// The sizes a prim may take on the agent's region: OpenSim regions may set
/// their own in OpenSimExtras (MinPrimScale, MaxPrimScale, which
/// LFSimFeatureHandler hands to LLWorld::setRegionMin/MaxPrimScale for
/// LLManipScale), else Second Life's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrimLimits {
    pub min: f32,
    pub max: f32,
}

impl Default for PrimLimits {
    fn default() -> Self {
        PrimLimits {
            min: MIN_PRIM_SCALE,
            max: MAX_PRIM_SCALE,
        }
    }
}

impl PrimLimits {
    pub fn from_extras(extras: Option<&aurora_net::OpenSimExtras>) -> Self {
        let usual = Self::default();
        let Some(e) = extras else { return usual };
        let limits = PrimLimits {
            min: e.min_prim_scale.unwrap_or(usual.min),
            max: e.max_prim_scale.unwrap_or(usual.max),
        };
        // a region contradicting itself keeps the usual limits
        if limits.min <= limits.max { limits } else { usual }
    }

    pub fn clamp(self, v: f32) -> f32 {
        v.clamp(self.min, self.max)
    }

    pub fn clamp3(self, v: Vec3) -> Vec3 {
        v.clamp(Vec3::splat(self.min), Vec3::splat(self.max))
    }
}
/// How far from its point of the body an attachment may be typed
/// (llviewerjointattachment.h).
pub const MAX_ATTACHMENT_DIST: f32 = 3.5;

/// What Ctrl+right click on an object does (BuildSettings::ctrl_right_click).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CtrlRightClick {
    /// The menu, as the Legacy Viewer opens it.
    Menu,
    /// The menu's "Edit": the build tools open on Move with that object
    /// selected; the default (the human's choice, 2026-11-23).
    #[default]
    Edit,
}

impl CtrlRightClick {
    /// A right click with these keys opens the build tools on the object
    /// instead of its menu: Ctrl alone, set to Edit.
    pub fn edits(s: &BuildSettings, shift: bool, ctrl: bool, alt: bool) -> bool {
        s.ctrl_right_click == Self::Edit && ctrl && !shift && !alt
    }
}

/// Build preferences (Firestorm settings.xml names in comments).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BuildSettings {
    /// Legacy Viewer tool strip and tabs instead of the Aurora workspace.
    pub legacy_window: bool,
    /// Personal compact inspector arrangement, independent of edited objects.
    pub layout: layout::Layout,
    pub transform_expanded: bool,
    /// Blocks taken out of the Aurora build window, and whether their own
    /// window is shown (it comes back with the build window).
    pub detached: std::collections::BTreeMap<layout::Block, bool>,
    /// Firestorm's ApplyColorImmediately and 32 saved color palette slots.
    pub color_picker: crate::ui::color_picker::Preferences,
    /// GridResolution (m).
    pub grid_resolution: f32,
    /// GridDrawSize: extent of the plane grid (m).
    pub grid_draw_size: f32,
    /// GridSubUnit: snap to 1/32 of a unit when close.
    pub grid_sub_unit: bool,
    /// GridOpacity.
    pub grid_opacity: f32,
    /// GridMode: 0 world, 1 local.
    pub grid_mode: u8,
    /// SnapEnabled.
    pub snap: bool,
    /// Aurora: the move handles snap the selection against nearby prims, and
    /// stop it at their faces (`object_snap`). Never
    /// with `snap` (`snap_mode`); off by default, so moving behaves as the
    /// Legacy Viewer's until it is chosen.
    pub object_snap: bool,
    /// The inline Snap control remembers its choice while disabled.
    pub snap_objects_preferred: bool,
    /// "Place on surface" (`place.rs`; Aurora's own): whether it turns the
    /// selection ("Auto rotate") or keeps its rotation, and the side it then
    /// puts against the surface.
    pub place_rotate: bool,
    pub place_side: place::Side,
    /// Its distance off the surface (metres, into it when negative).
    pub place_offset: f32,
    /// Aurora: a hologram while the move handles drag the selection (the
    /// selection itself, or where it began); Preferences › Aurora. Off by
    /// default: a move looks as the Legacy Viewer's.
    pub move_hologram: MoveHologram,
    /// RotationStep (degrees) outside the snap ring.
    pub rotation_step: f32,
    /// EditLinkedParts.
    pub edit_linked: bool,
    /// ScaleUniform: stretch both sides.
    pub scale_uniform: bool,
    /// ScaleStretchTextures.
    pub scale_stretch_textures: bool,
    /// Aurora: the stretch tool's face handles also stretch a whole linkset
    /// on one axis (`stretch_linksets`; off by default). The Legacy Viewer
    /// shows those handles for a single prim only and scales a whole linkset
    /// uniformly (UPD_LINKED_SETS).
    pub stretch_linksets: bool,
    /// Keep the camera attached to the focused object while editing it.
    pub follow_edit_object: bool,
    /// Aurora: the wheel steps a number field while the pointer is over it,
    /// as LLSpinCtrl::handleScrollWheel does. Off by default: the wheel
    /// steps only the field being typed in, and scrolls the panel over the
    /// others, so scrolling down the window edits nothing by accident.
    pub wheel_on_hover: bool,
    /// Aurora: what Shift+click and Ctrl+click on an object do with the
    /// Edit tool outside "Select face" (the human's request, 2026-11-22):
    /// add or take out the object, as the Legacy Viewer does
    /// (LLToolSelect::handleObjectSelection), or select the clicked face.
    pub shift_click: face_buttons::ModifierClick,
    pub ctrl_click: face_buttons::ModifierClick,
    /// Aurora: what Ctrl+right click on an object does, with the build
    /// tools open or not (the human's request, 2026-11-22): the menu, as a
    /// right click opens it, Ctrl adding the object to the selection or
    /// taking it out (LLToolSelect::handleObjectSelection), or the menu's
    /// "Edit" at once, the default (the human's choice, 2026-11-23; the
    /// Legacy Viewer opens the menu).
    pub ctrl_right_click: CtrlRightClick,
    /// Aurora: a double click on a prim with the Edit tool (Move, Rotate,
    /// Stretch) switches "Edit linked parts", and selects that prim when it
    /// turns it on (the human's request, 2026-11-22). On by default (the
    /// human's choice, 2026-11-23); off, the second press is a click, as
    /// LLToolCompTranslate::handleDoubleClick makes it.
    pub double_click_linked: bool,
    /// RenderHighlightSelections.
    pub show_highlight: bool,
    /// Show triangle edges on selected prims. When off, outline each prim.
    pub show_detailed_selection: bool,
    /// Hide selection lines behind opaque scene geometry.
    pub occlude_selection: bool,
    /// RenderLightRadius (off): the reach of the selected lights while the
    /// tools are open.
    pub show_light_radius: bool,
    /// RenderReflectionProbeVolumes: off at each start (Persist=0).
    #[serde(skip)]
    pub show_probe_volumes: bool,
    /// Create tool: shape (`shapes::captured_index` says how it counts).
    pub create_shape: usize,
    /// The shapes captured from prims by the Aurora Create window's picker,
    /// after the tree and the grass (`BuildTool::capture_shape`).
    pub captured_shapes: Vec<shapes::CapturedShape>,
    /// CreateToolKeepSelected.
    pub keep_tool: bool,
    /// The Aurora Create window shows its options under the shapes (the
    /// section folds; Aurora's own).
    pub create_options_shown: bool,
    /// The Aurora Create window opening opens the main window too ("Open
    /// Build too", on; Aurora's own, human request, 2026-12-01).
    pub create_opens_main: bool,
    /// The Aurora main window closed closes the Create window too ("Close
    /// with Build", on; Aurora's own, human request, 2026-12-01).
    pub create_closes_with_main: bool,
    /// Firestorm RezUnderLandGroup, enabled by default.
    pub rez_under_land_group: bool,
    /// New prim size (FSBuildPrefs_X/Y/Zsize).
    pub new_prim_size: [f32; 3],
    /// New prim material (FSBuildPrefs_Material, LL_MCODE_WOOD).
    pub new_prim_material: u8,
    /// New prim colour (FSBuildPrefs_Color, white); its alpha is not used,
    /// the transparency below is (new_defaults.rs).
    pub new_prim_color: crate::settings::Rgba,
    /// New prim transparency in percent (FSBuildPrefs_Alpha, 0).
    pub new_prim_transparency: f32,
    /// New prim glow (FSBuildPrefs_Glow, 0).
    pub new_prim_glow: f32,
    /// New prim full bright (FSBuildPrefs_FullBright, off).
    pub new_prim_fullbright: bool,
    /// New prim shininess, 0 none to 3 high (FSBuildPrefs_Shiny, None).
    pub new_prim_shiny: u8,
    /// New prim physical (FSBuildPrefs_Physical, off).
    pub new_prim_physical: bool,
    /// New prim temporary (FSBuildPrefs_Temporary, off).
    pub new_prim_temporary: bool,
    /// New prim phantom (FSBuildPrefs_Phantom, off).
    pub new_prim_phantom: bool,
    /// RenderParcelSelection: the selected parcel's yellow walls (on; Debug
    /// Settings only, to keep Preferences short).
    pub parcel_selection_outline: bool,
    /// Land tool: 0..5 brush actions (RadioLandBrushAction), 6 select land.
    pub land_action: u8,
    /// LandBrushSize (m).
    pub land_brush_size: f32,
    /// LandBrushForce (0.1 .. 100, logarithmic slider).
    pub land_brush_force: f32,
    /// Actual-root pivot: primary linkset root, or primary prim in linked editing.
    pub actual_root: bool,
    /// SelectReflectionProbes: off at each start (settings.xml, Persist=0).
    #[serde(skip)]
    pub select_probes: bool,
    /// SelectOwnedOnly: clicks, rectangles and Area Search select only the
    /// objects we own (`passes_select_filters`).
    pub select_owned_only: bool,
    /// SelectMovableOnly: the same for the objects we may move.
    pub select_movable_only: bool,
    /// FSSelectLockedOnly: only the objects we may not move (off).
    pub select_locked_only: bool,
    /// FSSelectCopyableOnly: only the objects we may copy (off).
    pub select_copyable_only: bool,
    /// FSSelectIncludeGroupOwned (on): off, the selection rectangle leaves
    /// the group-owned objects out (`passes_rect_filters`).
    pub select_group_owned: bool,
    /// RectangleSelectInclusive, the Legacy Viewer's "Select By Surrounding"
    /// (on by default): the selection rectangle takes only the prims it
    /// wholly surrounds; off, any prim it touches (`rect_select`). The
    /// setting's own comment there describes the opposite of what it does.
    pub select_surrounding: bool,
    /// FSBuildToolDecimalPrecision: decimals of the Object tab numbers.
    pub decimal_precision: u8,
    /// CreateToolCopySelection / CopyCenters / CopyRotates (the Legacy
    /// style's Create options).
    pub copy_selection: bool,
    pub copy_centers: bool,
    pub copy_rotates: bool,
    /// The Aurora Create window's placement options, for every shape it
    /// makes (human requests, 2026-11-25; `creation_pose`). On a prim
    /// clicked, `create_centers` ("Center on prim") and `create_rotates`
    /// ("Copy prim rotation") do what "Copy selection"'s Center and Rotate
    /// do for a copy: on the middle of the face clicked, and the prim's
    /// rotation. `create_aligns` ("Align to surface", Aurora's own) turns
    /// the shape to stand on the surface clicked, a prim's or the
    /// ground's; it and `create_rotates` are one or the other. All off, as
    /// the Legacy Viewer's Create tool places a prim.
    pub create_centers: bool,
    pub create_rotates: bool,
    pub create_aligns: bool,
    /// LastSelectedTree / LastSelectedGrass: species name, empty = random.
    pub last_tree: String,
    pub last_grass: String,
    /// FSToolboxExpanded: the tabs are shown under the tools.
    pub expanded: bool,
    /// ShowParcelOwners: parcels colored by owner on the ground.
    pub show_parcel_owners: bool,
    /// SyncMaterialSettings: normal / specular maps follow the diffuse UVs.
    pub sync_materials: bool,
    /// The build picker warns when a click cannot preview the item chosen
    /// (LivePreviewUnavailable / LivePreviewUnavailablePBR, their "ignore"
    /// box turns it off; one setting here for the two).
    pub warn_live_preview: bool,
    /// Texture tab: a new selection opens the PBR or Blinn-Phong tab that
    /// fits its faces, as LLPanelFace::updateUI does (`material_preview.rs`).
    /// On by default; off keeps the last tab chosen.
    pub auto_material_tab: bool,
    /// ShowPhysicsShapeInEdit (Features tab eye toggle).
    pub show_physics_shape: bool,
    /// FSCopyObjKeySeparator for "Copy UUID".
    pub copy_key_separator: String,
    /// LimitSelectDistance, on by default like the Legacy Viewer: a
    /// rectangle drawn from a skybox stops before the ground's objects.
    pub limit_select_distance: bool,
    /// MaxSelectDistance (m from the avatar).
    pub max_select_distance: f32,
    /// LimitDragDistance.
    pub limit_drag_distance: bool,
    /// MaxDragDistance (m from the start point of one move).
    pub max_drag_distance: f32,
    /// Aurora: size of the edit manipulators (arrows, rings, stretch
    /// handles) and of their pick areas, as a factor of the Legacy Viewer's
    /// fixed screen sizes, which it has no setting for (#1328).
    pub gizmo_scale: f32,
    /// Object › Save as › Collada / OBJ: the DAEExport* options
    /// (`export::Settings`).
    pub export: export::Settings,
}

/// The hologram of a move (`BuildSettings::move_hologram`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MoveHologram {
    #[default]
    Off,
    /// The prims moved are drawn as a hologram until released.
    Moving,
    /// A hologram of them stays where the move began.
    Start,
}

/// What the move handles snap to: one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapMode {
    Off,
    /// The Legacy Viewer's grid (SnapEnabled).
    Grid,
    /// Nearby prims (`object_snap`).
    Objects,
}

impl BuildSettings {
    /// The snap in use; the grid when a settings file has both on.
    pub fn snap_mode(&self) -> SnapMode {
        if self.snap {
            SnapMode::Grid
        } else if self.object_snap {
            SnapMode::Objects
        } else {
            SnapMode::Off
        }
    }
    pub fn set_snap_mode(&mut self, mode: SnapMode) {
        let choice = if mode == SnapMode::Off { self.snap_mode() } else { mode };
        if choice != SnapMode::Off {
            self.snap_objects_preferred = choice == SnapMode::Objects;
        }
        self.snap = mode == SnapMode::Grid;
        self.object_snap = mode == SnapMode::Objects;
    }
    pub fn snap_choice(&self) -> SnapMode {
        match self.snap_mode() {
            SnapMode::Off if self.snap_objects_preferred => SnapMode::Objects,
            SnapMode::Off => SnapMode::Grid,
            mode => mode,
        }
    }
    pub fn set_snap_enabled(&mut self, enabled: bool) {
        self.set_snap_mode(if enabled { self.snap_choice() } else { SnapMode::Off });
    }
    /// `gizmo_scale` within the slider's range; an edited settings file
    /// falls back to the Legacy Viewer's size.
    pub fn gizmo_scale(&self) -> f32 {
        if self.gizmo_scale.is_finite() {
            self.gizmo_scale.clamp(*GIZMO_SCALE_RANGE.start(), *GIZMO_SCALE_RANGE.end())
        } else {
            1.0
        }
    }

    /// The prim the Create tool rezzes, None for a tree or grass: its
    /// shape, its placement rotation and its own size (a captured shape's;
    /// the others take `new_prim_size`).
    pub fn create_volume(&self) -> Option<(aurora_prim::RawShape, Quat, Option<Vec3>)> {
        let all = shapes::shapes();
        if let Some(sh) = all.get(self.create_shape) {
            return Some((sh.raw(), sh.rotation(), None));
        }
        let captured = self.captured_shapes.get(shapes::captured_index(self.create_shape)?)?;
        Some((captured.shape, Quat::IDENTITY, Some(Vec3::from_array(captured.scale))))
    }

    /// Where the Create tool's prim of `scale`, turned by its shape's own
    /// `rotation`, goes for the click `hit`: its centre and its rotation. It
    /// rests on the point, upright, as the region places LLToolPlacer's
    /// prim. On a prim, "Center on prim" and "Copy prim rotation" do what
    /// "Copy selection"'s Center and Rotate do for a copy
    /// (ObjectDuplicateOnRay's CopyCenters and CopyRotates, which the
    /// region applies): on the middle of the face clicked, beside the prim
    /// and centred on it, and the prim's rotation; on the ground they do
    /// nothing, as for a copy. "Align to surface" turns it to stand on the
    /// surface clicked, the ground's too.
    pub fn creation_pose(&self, rotation: Quat, scale: Vec3, hit: CreationHit) -> (Vec3, Quat) {
        let half_along = |rotation: Quat, dir: Vec3| {
            let axes = glam::Mat3::from_quat(rotation);
            Vec3::new(axes.x_axis.dot(dir), axes.y_axis.dot(dir), axes.z_axis.dot(dir))
                .abs()
                .dot(scale)
                * 0.5
        };
        let upright = (hit.point + Vec3::Z * half_along(rotation, Vec3::Z), rotation);
        let prim = hit.prim.filter(|_| self.create_centers || self.create_rotates);
        if prim.is_none() && !self.create_aligns {
            return upright;
        }
        let normal = hit.normal.normalize_or(Vec3::Z);
        let rotation = match prim {
            _ if self.create_aligns => (Quat::from_rotation_arc(Vec3::Z, normal) * rotation).normalize(),
            Some(prim) if self.create_rotates => (prim.rotation * rotation).normalize(),
            _ => rotation,
        };
        let pose = match prim.filter(|_| self.create_centers) {
            Some(prim) => {
                // the face clicked, as one of the prim's own axes (the
                // face's axis-aligned normal the region uses for a centred
                // copy)
                let local = prim.rotation.inverse() * normal;
                let axis = (0..3).max_by(|&a, &b| local[a].abs().total_cmp(&local[b].abs())).unwrap_or(2);
                let mut face = Vec3::ZERO;
                face[axis] = local[axis].signum();
                let face = (prim.rotation * face).normalize_or(Vec3::Z);
                prim.center + face * (prim.scale[axis] * 0.5 + half_along(rotation, face))
            }
            None => hit.point + normal * half_along(rotation, normal),
        };
        if pose.is_finite() && rotation.is_finite() {
            (pose, rotation)
        } else {
            upright
        }
    }

    /// Removes the captured shape `k`; the choice follows its shape, or
    /// goes back to the cube when it was that one.
    pub fn remove_captured(&mut self, k: usize) {
        if k >= self.captured_shapes.len() {
            return;
        }
        self.captured_shapes.remove(k);
        match shapes::captured_index(self.create_shape) {
            Some(chosen) if chosen == k => self.create_shape = 0,
            Some(chosen) if chosen > k => self.create_shape -= 1,
            _ => {}
        }
    }

    /// MaxSelectDistance while LimitSelectDistance is on.
    pub fn select_limit(&self) -> Option<f32> {
        self.limit_select_distance
            .then(|| sane_distance(self.max_select_distance, MAX_SELECT_DISTANCE))
    }

    /// MaxDragDistance while LimitDragDistance is on (LLManipTranslate::handleHover).
    pub fn drag_limit(&self) -> Option<f32> {
        self.limit_drag_distance
            .then(|| sane_distance(self.max_drag_distance, MAX_DRAG_DISTANCE))
    }
}

/// The spinners' range of the Legacy Viewer's preferences (0.001 .. 1024 m);
/// an edited settings file falls back to the default.
pub const DISTANCE_LIMIT_RANGE: std::ops::RangeInclusive<f32> = 0.001..=1024.0;
/// The manipulator size slider (`gizmo_scale`).
pub const GIZMO_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.5..=3.0;

fn sane_distance(value: f32, default: f32) -> f32 {
    if value.is_finite() {
        value.clamp(*DISTANCE_LIMIT_RANGE.start(), *DISTANCE_LIMIT_RANGE.end())
    } else {
        default
    }
}

#[cfg(test)]
mod worn_tests;

/// What is under the Create tool's click: the point, the surface's normal
/// toward the camera, and the prim clicked, if one was (`place::creation_hit`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreationHit {
    pub point: Vec3,
    pub normal: Vec3,
    pub prim: Option<CreationPrim>,
}

/// The prim under the Create tool's click: its centre and rotation in the
/// world, and its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreationPrim {
    pub center: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

/// LLManipTranslate / Rotate / Scale::canAffectSelection (Firestorm): the
/// simulator's effective flags apply before any local transform. Moving a
/// whole no-modify object is allowed; linked edits and stretching need Modify.
/// LLViewerObject::permMove / permModify inherit the root's effective flags.
pub fn can_transform(world: &World, idx: usize, linked: bool, mode: EditMode) -> bool {
    if !world.rlva_can_edit(idx) || linking::permanent(world, idx) || linking::permanent(world, root_of(world, idx)) {
        return false;
    }
    // LLSelectMgr::selectGetEditMoveLinksetPermissions: the seat the agent is
    // held on under @unsit or @sittp neither moves nor changes.
    if world.rlva_restrained_seat(idx) || worn_by_other(world, idx) {
        return false;
    }
    use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_MOVE};
    let Some(root) = world.objects.get(root_of(world, idx)) else {
        return false;
    };
    root.update_flags & OBJECT_MOVE != 0 && (!(linked || mode == EditMode::Stretch) || root.update_flags & OBJECT_MODIFY != 0)
}

/// LLSelectMgr::canUndo / canRedo (indra/newview/llselectmgr.cpp): Undo
/// needs Modify, or Move on an object that is not permanent
/// (getFirstUndoEnabledObject); Redo needs Modify (getFirstEditableObject).
/// Read on the root's flags, as `can_transform` does. Another avatar's
/// attachment is never undone, whatever its flags (`worn_by_other`).
pub fn undo_allowed(world: &World, idx: usize, redo: bool) -> bool {
    use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_MOVE};
    if worn_by_other(world, idx) {
        return false;
    }
    let root = root_of(world, idx);
    let Some(flags) = world.objects.get(root).map(|o| o.update_flags) else {
        return false;
    };
    flags & OBJECT_MODIFY != 0 || !redo && flags & OBJECT_MOVE != 0 && !linking::permanent(world, root)
}

/// A copy of this object can be rezzed: its root has Copy and it is not
/// worn (getFirstCopyableObject: permCopy and not an attachment).
pub fn copyable_object(world: &World, idx: usize) -> bool {
    use crate::ui::context::flags::OBJECT_COPY;
    select_type(world, idx) == SelectType::World
        && world
            .objects
            .get(root_of(world, idx))
            .is_some_and(|root| root.update_flags & OBJECT_COPY != 0)
}

/// SelectOwnedOnly / SelectMovableOnly, FSSelectLockedOnly and
/// FSSelectCopyableOnly in LLSelectMgr::canSelectObject
/// (indra/newview/llselectmgr.cpp, originally LGPL 2.1). permYouOwner,
/// permMove and permCopy read the root's flags; a permanent (pathfinding)
/// object only counts as movable in the agent's region
/// (isPermanentEnforced), and counts as locked elsewhere. The right-click
/// menu's temporary selection skips this check, as
/// LLToolSelect::handleObjectSelection does with temp_select.
pub fn passes_select_filters(world: &World, s: &BuildSettings, idx: usize) -> bool {
    use crate::ui::context::flags::{AFFECTS_NAVMESH, OBJECT_COPY, OBJECT_MOVE, OBJECT_YOU_OWNER};
    if !s.select_owned_only && !s.select_movable_only && !s.select_locked_only && !s.select_copyable_only {
        return true;
    }
    let Some(root) = world.objects.get(root_of(world, idx)) else {
        return false;
    };
    let flags = root.update_flags;
    let permanent_enforced = flags & AFFECTS_NAVMESH != 0 && world.main_region != Some(root.key.region);
    let movable = flags & OBJECT_MOVE != 0 && !permanent_enforced;
    !(s.select_owned_only && flags & OBJECT_YOU_OWNER == 0)
        && !(s.select_movable_only && !movable)
        && !(s.select_locked_only && movable)
        && !(s.select_copyable_only && flags & OBJECT_COPY == 0)
}

/// The switches of Build > Options (menu_viewer.xml), as the menu shows and
/// sets them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MenuOptions {
    pub owned_only: bool,
    pub movable_only: bool,
    pub locked_only: bool,
    pub copyable_only: bool,
    pub probes: bool,
    pub surrounding: bool,
    pub group_owned: bool,
    pub highlight: bool,
    pub hidden_selection: bool,
    pub light_radius: bool,
    pub probe_volumes: bool,
}

impl MenuOptions {
    pub fn of(s: &BuildSettings) -> Self {
        Self {
            owned_only: s.select_owned_only,
            movable_only: s.select_movable_only,
            locked_only: s.select_locked_only,
            copyable_only: s.select_copyable_only,
            probes: s.select_probes,
            surrounding: s.select_surrounding,
            group_owned: s.select_group_owned,
            highlight: s.show_highlight,
            hidden_selection: !s.occlude_selection,
            light_radius: s.show_light_radius,
            probe_volumes: s.show_probe_volumes,
        }
    }

    pub fn apply(self, s: &mut BuildSettings) {
        s.select_owned_only = self.owned_only;
        s.select_movable_only = self.movable_only;
        s.select_locked_only = self.locked_only;
        s.select_copyable_only = self.copyable_only;
        s.select_probes = self.probes;
        s.select_surrounding = self.surrounding;
        s.select_group_owned = self.group_owned;
        s.show_highlight = self.highlight;
        s.occlude_selection = !self.hidden_selection;
        s.show_light_radius = self.light_radius;
        s.show_probe_volumes = self.probe_volumes;
    }
}

/// The selection rectangle's filters: the click's, then
/// FSSelectIncludeGroupOwned (LLSelectMgr::highlightObjectOnly, which
/// leaves a group-owned root out while the switch is off).
pub fn passes_rect_filters(world: &World, s: &BuildSettings, idx: usize) -> bool {
    use crate::ui::context::flags::OBJECT_GROUP_OWNED;
    passes_select_filters(world, s, idx)
        && (s.select_group_owned
            || world
                .objects
                .get(root_of(world, idx))
                .is_some_and(|root| root.update_flags & OBJECT_GROUP_OWNED == 0))
}

/// LLSelectMgr::highlightObjectAndFamily for the objects of ForceObjectSelect:
/// each one's linkset, its root first.
fn land_highlighted(world: &World) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (region, local_id) in &world.land.highlight {
        let key = crate::world::objects::ObjKey {
            region: *region,
            local_id: *local_id,
        };
        let Some(idx) = world.objects.index_of(&key) else {
            continue;
        };
        let root_key = match world.objects.get(idx) {
            Some(o) if o.parent_id != 0 => crate::world::objects::ObjKey {
                region: *region,
                local_id: o.parent_id,
            },
            _ => key,
        };
        let root = world.objects.index_of(&root_key).unwrap_or(idx);
        if seen.insert(root) {
            out.push((root, true));
        }
        for child in world.objects.children_of(&root_key) {
            if seen.insert(*child) {
                out.push((*child, false));
            }
        }
    }
    out
}

/// The folder the selected roots were rezzed from, as their full
/// ObjectProperties give it (nil when unknown), when Take may send them back
/// there (handle_take): every root that knows its folder names the same
/// one, and that folder is still in the agent's inventory, outside the Trash
/// and the Library. None sends them to the Objects folder. The Inbox is
/// accepted, as the Legacy Viewer does.
pub(crate) fn take_folder(inv: &crate::world::inventory::Inventory, folders: impl IntoIterator<Item = Uuid>, trash: Uuid) -> Option<Uuid> {
    let mut chosen = None;
    for folder in folders.into_iter().filter(|f| !f.is_nil()) {
        match chosen {
            None => chosen = Some(folder),
            // two possible destinations: the default one
            Some(c) if c != folder => return None,
            Some(_) => {}
        }
    }
    let folder = chosen?;
    let known = inv.folders.get(&folder).is_some_and(|f| !f.library);
    let trashed = !trash.is_nil() && crate::world::inventory::actions::under(inv, folder, trash);
    (known && !trashed).then_some(folder)
}

/// The clicked surface that made a temporary menu selection reachable.
#[derive(Clone, Copy)]
pub struct TakeNearSurface {
    root: (ObjKey, Uuid),
    prim: (ObjKey, Uuid),
    local_point: Vec3,
    scale: Vec3,
    volume: aurora_prim::VolumeParams,
}

impl TakeNearSurface {
    pub fn capture(world: &World, index: usize, point: Vec3, now: Instant) -> Option<Self> {
        if !point.is_finite() || point.distance(world.agent.position) > 1.5 || select_type(world, index) != SelectType::World {
            return None;
        }
        let prim = world.objects.get(index)?;
        let root = world.objects.get(root_of(world, index))?;
        if prim.is_avatar() || root.is_avatar() {
            return None;
        }
        let (position, rotation, hud) = Scene::object_transform_unshifted(world, index, now)?;
        let local_point = rotation.inverse() * (point - position);
        (!hud && local_point.is_finite()).then_some(Self {
            root: (root.key, root.full_id),
            prim: (prim.key, prim.full_id),
            local_point,
            scale: prim.visual_scale_at(now),
            volume: prim.visual_volume(),
        })
    }

    /// Re-evaluate the same surface against the current agent position.
    /// A replaced, relinked or reshaped prim loses its captured exception.
    fn reachable_root(self, world: &World, now: Instant) -> Option<ObjKey> {
        let index = world.objects.index_of(&self.prim.0)?;
        let prim = world.objects.get(index)?;
        let root = world.objects.get(root_of(world, index))?;
        if prim.full_id != self.prim.1
            || prim.visual_scale_at(now) != self.scale
            || prim.visual_volume() != self.volume
            || (root.key, root.full_id) != self.root
            || select_type(world, index) != SelectType::World
        {
            return None;
        }
        let (position, rotation, hud) = Scene::object_transform_unshifted(world, index, now)?;
        let point = position + rotation * self.local_point;
        (!hud && point.is_finite() && point.distance(world.agent.position) <= 1.5).then_some(root.key)
    }
}

/// A Take that is waiting for the user's answer. Keep the original roots
/// rather than the temporary menu selection (handle_take, MAINT-290).
pub struct PendingTake {
    roots: Vec<(ObjKey, Uuid)>,
    original_roots: Vec<(ObjKey, Uuid)>,
    region: Option<RegionHandle>,
    destination: Uuid,
    separate: bool,
    waiting_since: Option<Instant>,
    near: Option<Box<TakeNearSurface>>,
    pub warning: crate::ui::context::TakeWarning,
}

/// A Delete that is waiting for the user's answer: the roots the question
/// was asked about, by the id they keep when they cross into another region,
/// and what it warned of (LLSelectMgr::selectDelete).
#[derive(Debug, Clone)]
pub struct PendingDelete {
    roots: Vec<Uuid>,
    pub warning: crate::ui::context::DeleteWarning,
}

impl PendingTake {
    pub fn waiting_for_properties(&self) -> bool {
        self.waiting_since.is_some()
    }

    pub fn property_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.original_roots.iter().map(|(_, id)| *id)
    }
}

#[cfg(test)]
mod prim_limit_tests {
    use super::PrimLimits;
    use glam::Vec3;

    #[test]
    fn opensim_regions_widen_or_narrow_the_prim_sizes() {
        assert_eq!(PrimLimits::from_extras(None), PrimLimits::default());
        let big = aurora_net::OpenSimExtras {
            max_prim_scale: Some(256.0),
            min_prim_scale: Some(0.001),
            ..Default::default()
        };
        let limits = PrimLimits::from_extras(Some(&big));
        assert_eq!(limits.clamp3(Vec3::new(0.0005, 100.0, 300.0)), Vec3::new(0.001, 100.0, 256.0));
        // only one side given: the other stays Second Life's
        let only_max = aurora_net::OpenSimExtras {
            max_prim_scale: Some(128.0),
            ..Default::default()
        };
        assert_eq!(PrimLimits::from_extras(Some(&only_max)).min, 0.01);
        // a region contradicting itself keeps the usual limits
        let broken = aurora_net::OpenSimExtras {
            min_prim_scale: Some(10.0),
            max_prim_scale: Some(1.0),
            ..Default::default()
        };
        assert_eq!(PrimLimits::from_extras(Some(&broken)), PrimLimits::default());
    }
}

#[cfg(test)]
mod hud_tests {
    use super::*;

    fn world() -> World {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::hud::events()) {
            world.apply(ev);
        }
        world
    }

    #[test]
    fn typed_hud_moves_allow_no_modify_root_but_reject_no_modify_linked_part() {
        use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_MOVE};
        let mut world = world();
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let child = family(&world, root)[1];
        for idx in [root, child] {
            world.objects.get_mut(idx).unwrap().update_flags = OBJECT_MOVE;
        }
        let mut tool = BuildTool::default();
        let mut settings = BuildSettings::default();
        tool.click_select(&mut world, &settings, Some(root), false);
        tool.out.clear();
        let position = Vec3::new(0.0, 0.22, 0.16);
        tool.set_transform(&mut world, &settings, Some(position), None, None, true);
        assert_eq!(world.objects.get(root).unwrap().position, position);
        assert_eq!(tool.out.len(), 1);
        settings.edit_linked = true;
        tool.click_select(&mut world, &settings, Some(child), false);
        tool.out.clear();
        let before = world.objects.get(child).unwrap().position;
        tool.set_transform(&mut world, &settings, Some(position), None, None, true);
        assert_eq!(world.objects.get(child).unwrap().position, before);
        assert!(tool.out.is_empty());
        world.objects.get_mut(root).unwrap().update_flags |= OBJECT_MODIFY;
        tool.set_transform(&mut world, &settings, Some(position), None, None, true);
        // typed relative to the HUD point, as its root is (getPositionEdit)
        assert!(worn_edit_values(&world, child).unwrap().0.abs_diff_eq(position, 1e-5));
        assert_eq!(tool.out.len(), 1);
    }

    #[test]
    fn hud_selection_uses_linkset_root_and_survives_avatar_distance() {
        let mut world = world();
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let child = family(&world, root)[1];
        let other = world.objects.iter().find(|(_, o)| o.key.local_id == 8241).map(|(i, _)| i).unwrap();
        assert_eq!(BuildTool::unit_of(&world, child, false), Some(world.objects.get(root).unwrap().key));
        assert!(BuildTool::unit_of(&world, other, false).is_none());
        let s = BuildSettings::default();
        let mut tool = BuildTool::default();
        assert!(tool.select_for_menu(&mut world, &s, child));
        tool.open_build(Tool::Edit);
        world.agent.position = Vec3::splat(1000.0);
        tool.prune(
            &world,
            &BuildSettings {
                limit_select_distance: true,
                ..Default::default()
            },
            Instant::now(),
        );
        assert!(tool.hud_selected(&world));
        tool.close(&mut world, &mut BuildSettings::default());
        assert!(tool.selection.is_empty());
    }

    #[test]
    fn typed_hud_position_is_attachment_local_for_roots_and_children() {
        let mut world = world();
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(32, false).full_id).unwrap();
        let child_root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let child = family(&world, child_root)[1];
        world.objects.get_mut(child_root).unwrap().rotation = Quat::from_rotation_x(0.7);
        for idx in [root, child] {
            let s = BuildSettings {
                edit_linked: idx == child,
                ..Default::default()
            };
            let mut tool = BuildTool::default();
            tool.click_select(&mut world, &s, Some(idx), false);
            tool.out.clear();
            let pos = Vec3::new(0.02, -0.24, 0.12);
            // about another axis than the root's turn: the order of the
            // quaternions shows
            let rotation = Quat::from_rotation_y(0.3);
            let state = world.objects.get(idx).unwrap().state;
            tool.set_transform(&mut world, &s, Some(pos), None, Some(rotation), true);
            // the root and its child alike read back what was typed,
            // relative to the HUD point (getPositionEdit / getRotationEdit)
            let (shown_pos, shown_rot) = worn_edit_values(&world, idx).unwrap();
            assert!(shown_pos.abs_diff_eq(pos, 1e-5));
            assert!(shown_rot.abs_diff_eq(rotation, 1e-5) || shown_rot.abs_diff_eq(-rotation, 1e-5));
            let o = world.objects.get(idx).unwrap();
            assert_eq!(o.state, state);
            // the simulator gets the prim's own values: a child's off its root
            let (sent_pos, sent_rot) = (o.position, o.rotation);
            if idx == child {
                let r = world.objects.get(child_root).unwrap();
                assert!(sent_rot.abs_diff_eq((r.rotation.inverse() * rotation).normalize(), 1e-5));
                assert!(sent_pos.abs_diff_eq(r.rotation.inverse() * (pos - r.position), 1e-5));
            }
            assert!(matches!(&tool.out[..], [NetCommand::Build(BuildCmd::Transform { updates, .. })]
                if updates[0].linked == (idx == root)
                    && updates[0].position.unwrap().abs_diff_eq(sent_pos, 1e-5)
                    && updates[0].rotation.unwrap().abs_diff_eq(sent_rot, 1e-5)));
        }
    }

    #[test]
    fn shift_selection_does_not_mix_hud_and_world_coordinates() {
        let mut world = world();
        let root = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let ground = world
            .objects
            .iter()
            .find(|(idx, _)| {
                selectable(&world, *idx)
                    && crate::scene::Scene::object_transform(&world, *idx, Instant::now(), 0).is_some_and(|(_, _, hud)| !hud)
            })
            .map(|(i, _)| i)
            .unwrap();
        let mut tool = BuildTool::default();
        tool.click_select(&mut world, &BuildSettings::default(), Some(root), false);
        tool.click_select(&mut world, &BuildSettings::default(), Some(ground), true);
        assert_eq!(tool.selection, vec![world.objects.get(ground).unwrap().key]);
    }

    #[test]
    fn shift_face_selection_does_not_mix_hud_and_world_coordinates() {
        let mut world = world();
        let hud = world.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        let ground = world
            .objects
            .iter()
            .find(|(idx, _)| {
                selectable(&world, *idx)
                    && crate::scene::Scene::object_transform(&world, *idx, Instant::now(), 0).is_some_and(|(_, _, hud)| !hud)
            })
            .unwrap()
            .0;
        let mut tool = BuildTool::default();
        tool.open_build(Tool::Edit);
        tool.edit_mode = EditMode::Face;
        tool.face_click(&mut world, Some(hud), Some(0), false);
        tool.face_click(&mut world, Some(ground), Some(0), true);
        assert_eq!(tool.selection, vec![world.objects.get(ground).unwrap().key]);
        assert_eq!(tool.sel_te(&world), [(ground, 0)]);
        tool.face_click(&mut world, Some(hud), Some(0), true);
        assert_eq!(tool.selection, vec![world.objects.get(hud).unwrap().key]);
        assert_eq!(tool.sel_te(&world), [(hud, 0)]);
    }
}

impl Default for BuildSettings {
    fn default() -> Self {
        BuildSettings {
            legacy_window: false,
            layout: layout::Layout::default(),
            transform_expanded: true,
            detached: Default::default(),
            color_picker: crate::ui::color_picker::Preferences::default(),
            grid_resolution: 0.5,
            grid_draw_size: 12.0,
            grid_sub_unit: false,
            grid_opacity: 0.7,
            grid_mode: 0,
            snap: true,
            object_snap: false,
            snap_objects_preferred: false,
            place_rotate: false,
            place_side: place::Side::Bottom,
            place_offset: 0.0,
            move_hologram: MoveHologram::Off,
            rotation_step: 1.0,
            edit_linked: false,
            scale_uniform: false,
            scale_stretch_textures: true,
            stretch_linksets: false,
            follow_edit_object: false,
            wheel_on_hover: false,
            shift_click: face_buttons::ModifierClick::Object,
            ctrl_click: face_buttons::ModifierClick::Object,
            ctrl_right_click: CtrlRightClick::Edit,
            double_click_linked: true,
            show_highlight: true,
            show_detailed_selection: true,
            occlude_selection: true,
            show_light_radius: false,
            show_probe_volumes: false,
            create_shape: 0,
            keep_tool: false,
            create_options_shown: true,
            create_opens_main: true,
            create_closes_with_main: true,
            captured_shapes: Vec::new(),
            rez_under_land_group: true,
            new_prim_size: [0.5; 3],
            new_prim_material: 3,
            new_prim_color: [255; 4],
            new_prim_transparency: 0.0,
            new_prim_glow: 0.0,
            new_prim_fullbright: false,
            new_prim_shiny: 0,
            new_prim_physical: false,
            new_prim_temporary: false,
            new_prim_phantom: false,
            parcel_selection_outline: true,
            land_action: 6,
            land_brush_size: 2.0,
            land_brush_force: 1.0,
            actual_root: false,
            select_probes: false,
            select_owned_only: false,
            select_movable_only: false,
            select_locked_only: false,
            select_copyable_only: false,
            select_group_owned: true,
            select_surrounding: true,
            decimal_precision: 5,
            copy_selection: false,
            copy_centers: true,
            copy_rotates: false,
            create_centers: false,
            create_rotates: false,
            create_aligns: false,
            last_tree: String::new(),
            last_grass: String::new(),
            expanded: true,
            show_parcel_owners: false,
            sync_materials: false,
            warn_live_preview: true,
            auto_material_tab: true,
            show_physics_shape: false,
            copy_key_separator: ",".into(),
            limit_select_distance: true,
            max_select_distance: MAX_SELECT_DISTANCE,
            limit_drag_distance: true,
            max_drag_distance: MAX_DRAG_DISTANCE,
            gizmo_scale: 1.0,
            export: export::Settings::default(),
        }
    }
}

impl BuildSettings {
    /// LLManip::updateGridSettings: finest subdivision allowed.
    pub fn max_subdivision(&self) -> f32 {
        if self.grid_sub_unit { 32.0 } else { 1.0 }
    }
}

/// The five tools of the floater (LLToolCamera, LLToolGrab,
/// LLToolCompTranslate, LLToolCompCreate, LLToolSelectLand).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Focus,
    Grab,
    Edit,
    Create,
    Land,
}

/// The Edit tool's radio: the three manipulators, LLToolFace and QToolAlign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditMode {
    Move,
    Rotate,
    Stretch,
    Face,
    Align,
}

impl EditMode {
    /// Uses the move / rotate / stretch manipulators.
    pub fn is_manip(self) -> bool {
        matches!(self, EditMode::Move | EditMode::Rotate | EditMode::Stretch)
    }
}

/// Focus tool radio (gCameraBtnZoom / Orbit / Pan).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusMode {
    Zoom,
    Orbit,
    Pan,
}

/// Grab tool radio (gGrabBtnVertical / gGrabBtnSpin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrabMode {
    Move,
    Lift,
    Spin,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// The grid the manipulators snap to (LLSelectMgr::getGrid).
#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub origin: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    pub world: bool,
}

/// Oriented bounds of the selection (LLSelectMgr::getBBoxOfSelection).
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    pub center: Vec3,
    pub rotation: Quat,
    pub half: Vec3,
}

/// The prims of an unlinked whole-object selection. The Legacy Viewer keeps
/// one LLSelectNode per prim, so after LLSelectMgr::sendDelink every former
/// child is still selected as its own object; Aurora selects roots only, so
/// each prim joins the selection once the simulator makes it a root.
#[derive(Debug)]
struct PendingUnlink {
    /// Every prim of the unlink, the former roots included.
    prims: Vec<ObjKey>,
    /// Prims still waiting for the update that makes them roots.
    waiting: Vec<ObjKey>,
    started: Instant,
}

/// The key `key` has after the key changes `pairs` (old, new), taken in
/// order: an object can cross twice between two frames.
pub(crate) fn rekeyed(key: ObjKey, pairs: &[(ObjKey, ObjKey)]) -> ObjKey {
    pairs.iter().fold(key, |k, &(old, new)| if k == old { new } else { k })
}

/// [`rekeyed`] on every key of a list.
pub(crate) fn rekey_all(keys: &mut [ObjKey], pairs: &[(ObjKey, ObjKey)]) {
    for k in keys {
        *k = rekeyed(*k, pairs);
    }
}

/// [`rekeyed`] on the keys of a map.
pub(crate) fn rekey_map<V>(map: &mut HashMap<ObjKey, V>, pairs: &[(ObjKey, ObjKey)]) {
    if pairs.iter().any(|(old, _)| map.contains_key(old)) {
        *map = map.drain().map(|(k, v)| (rekeyed(k, pairs), v)).collect();
    }
}

pub struct BuildTool {
    /// Capability of the active renderer, including after device recovery.
    pub wireframe_supported: bool,
    /// The asset ids our inventory lets be exported, for Build › General's
    /// Export box, with the inventory generation and agent they were read
    /// for: rebuilt when the inventory changes, never walked each frame.
    pub(crate) export_assets: Option<(u64, Uuid, HashSet<Uuid>)>,
    wheel_selection: cycle::Wheel,
    /// Faces last inspected and their mode (object -> one bit per face shown
    /// in Blinn-Phong); object display choices live in the world.
    material_preview_faces: HashMap<Uuid, u64>,
    material_preview_mode: Option<bool>,
    /// Selection the Texture tab was last chosen for (`auto_material_tab`).
    material_tab_for: Option<MaterialTabKey>,
    /// `keep_texture_tab`: the next selection keeps the tab asked for.
    keep_material_tab: bool,
    /// The build floater is open (build mode).
    pub open: bool,
    pub tool: Tool,
    /// The Aurora style's main window is shown (the Edit tool's: its
    /// sections); the Legacy style's single window, whenever `open`.
    pub main_open: bool,
    /// The Aurora style's tool windows shown (Camera, Move, Create,
    /// Land), in the order they opened (tool_windows.rs).
    tool_windows: Vec<Tool>,
    pub edit_mode: EditMode,
    pub focus_mode: FocusMode,
    pub grab_mode: GrabMode,
    /// Selected units (linksets, or prims with "Edit linked"), latest first.
    pub selection: Vec<ObjKey>,
    /// Whether the last frame edited HUDs; leaving that selection resets view zoom.
    hud_editing: bool,
    /// Last world pick, retained in the object's frame while it moves.
    pub(crate) point_pick: Option<(ObjKey, glam::DVec3)>,
    /// "Select face" mode: the faces chosen on each selected prim (missing
    /// = all its faces; LLSelectNode::isTESelected).
    pub faces: HashMap<ObjKey, Vec<u8>>,
    /// Last face picked (LLSelectMgr::getLastOperatedTE, ◄ ► part buttons).
    pub last_face: Option<u8>,
    /// The press `mouse_down` is given is the second of a double click
    /// (set by the app before it).
    pub double_press: bool,
    /// The Create tool's press selects instead of placing (Shift or Ctrl),
    /// until its release: `LLToolCompCreate::handleMouseDown` hands it to
    /// `LLToolSelectRect`, which holds the mouse, so the build windows step
    /// aside for it (ui/held.rs).
    pub create_selects: bool,
    /// Number of faces of the selected prims (filled by the app from the
    /// meshes / volumes: the texture entry always carries all of them).
    pub face_counts: HashMap<uuid::Uuid, usize>,
    /// The shape each count of `face_counts` was taken from: a prim whose
    /// shape has changed since (hollow, cut, twist, another mesh) is counted
    /// again, as LLPrimitive::setVolume sets the TE count to the new
    /// volume's faces (indra/llprimitive/llprimitive.cpp). A count with no
    /// shape (set by a test) holds whatever the shape.
    pub face_count_shapes: HashMap<uuid::Uuid, aurora_prim::params::VolumeParams>,
    /// Objects used as the reference grid (LLSelectMgr::mGridObjects).
    pub grid_objects: Vec<ObjKey>,
    /// Physics shape and material values of selected prims
    /// (ObjectPhysicsProperties / GetObjectPhysicsData), by object: a local
    /// id names another prim in each region, and changes at a crossing.
    pub physics: HashMap<Uuid, aurora_net::build::PhysicsParams>,
    /// Materials actually received from the server, rather than defaults
    /// accompanying a GetObjectPhysicsData reply containing only shape type.
    pub physics_materials_known: HashSet<Uuid>,
    /// Whether a mesh has a physics shape of its own (the Features tab's
    /// Prim entry), and the collision blocks asked for to find out.
    pub mesh_physics: mesh_physics::MeshPhysics,
    /// Land impact, weights and parcel capacity.
    pub costs: costs::Costs,
    /// Object inventories (Contents tab).
    pub contents: contents::Contents,
    pub replacement: replace::Replacement,
    pub grab: grab::Grab,
    pub align: align::Align,
    /// The "Place on surface" button and its preview.
    pub place: place::Place,
    /// Everything the floater keeps between frames (tabs, clipboards,
    /// fields being typed, secondary floaters).
    pub ui: ui::FloaterState,
    /// Ask before items leave an object's contents: the inventory's
    /// `inventory.confirm_delete` (the DeleteItems ignore box), given by the
    /// app each frame.
    pub confirm_contents_delete: bool,
    /// Capability requests in flight (tag -> what for).
    pub caps: HashMap<u64, edits::CapPurpose>,
    next_tag: u64,
    /// The selection only lives while a right-click menu is open (the pie
    /// menu selection of LLViewerMenuHolderGL, dropped by deselectUnused
    /// when the menu closes outside build mode). Outlined like in build mode.
    pub menu_selection: bool,
    /// Selection mode of `selection`.
    pub selection_linked: bool,
    /// Pose the last recorded stretch-undo step went out with. The Object tab
    /// restating the same numbers is not a later edit.
    stretch_sent: Vec<StretchSent>,
    /// Stretches and later Transforms of those prims, newest last: each
    /// stretch names the children, a later move names the roots alone.
    stretch_stack: Vec<StretchStep>,
    /// Those steps already undone (simulator redo stack), newest last.
    stretch_redo: Vec<StretchStep>,
    /// A preview written by a field drag (`set_transform` with commit false)
    /// still waits for its commit: the same value on release must go out.
    transform_preview: bool,
    /// Ordered link instruction awaiting confirmed simulator parents.
    pending_link: Option<(Vec<Uuid>, Instant)>,
    /// Mesh-header estimates refreshed from the scene before editor input.
    link_triangles: HashMap<Uuid, f32>,
    /// Full property replies received since each root was selected.
    link_properties: HashSet<Uuid>,
    /// Unlink awaiting the simulator's new roots.
    pending_unlink: Option<PendingUnlink>,
    /// ObjectProperties of selected objects.
    pub props: HashMap<Uuid, ObjectProps>,
    pub cam: Cam,
    /// Commands to send (drained by the app).
    pub out: Vec<NetCommand>,
    /// Materials saved from the PBR panel, waiting for their upload's answer.
    pub material_uploads: std::collections::HashSet<uuid::Uuid>,
    /// The worn attachment renamed or described from the General tab, whose
    /// inventory item takes the same text (drained by the app with `out`):
    /// (item, description, text). See [`BuildTool::set_name`].
    pub worn_item_edits: Vec<(Uuid, bool, String)>,
    /// Client-only picker bindings, drained into the local preview registry.
    pub local_appearance_changes: Vec<(Uuid, Option<u8>, Option<LocalAppearance>)>,
    /// Latest color updates kept local until the pointer is released.
    color_preview: Vec<NetCommand>,
    pub manip: manip::Manip,
    pub land: land::LandTool,
    /// Objects created / duplicated with FLAGS_CREATE_SELECTED: select them
    /// when they arrive (LLViewerObjectList). (Sent at, objects already flagged.)
    pending_create: Option<(Instant, HashSet<Uuid>)>,
    /// The Create window's picker is armed: the next world click captures
    /// the shape of the prim under it (`capture_shape`); Escape, the
    /// window closed or the picker's button again put it down.
    pub shape_capture: bool,
    /// The Objects default permissions a new prim is given itself
    /// (FSCommon::applyDefaultBuildPreferences): while the region was not
    /// told them this session (LLFloaterPermsDefault::getCapSent), and on
    /// OpenSim always. None once Second Life has them. Set by the app.
    pub default_object_perms: Option<crate::creation_permissions::Rights>,
    /// A post of them succeeded this session (sCapSent): a later failure
    /// is told (the DefaultObjectPermissions alert).
    pub default_object_perms_posted: bool,
    /// Prims asked of the region still awaited, oldest first: when, the
    /// place and rotation each is put at once it arrives when the Aurora
    /// window's Center or Rotate chose them (the region's own placement is
    /// not exact: FSFloaterImport::processPrimCreated sends the position
    /// again the same way), and whether it is the import window's preview
    /// anchor (new_defaults.rs).
    new_asked: std::collections::VecDeque<new_defaults::Asked>,
    /// Prims asked that the build tools stopped waiting for, which may still
    /// come (`take_late`).
    late: std::collections::VecDeque<new_defaults::Late>,
    /// The sizes of late requests no longer remembered (`LATE_KEPT`
    /// exceeded): their place is gone, so an anchor of such a size asks the
    /// person first wherever it goes (`late_unsure_near`).
    late_evicted: Vec<Vec3>,
    /// When the copies and rezzes the build tools stopped waiting for were
    /// asked (`expire`): their prims can still come, anywhere.
    late_copies: std::collections::VecDeque<std::time::Instant>,
    /// A copy or a rez was asked while a preview anchor was on its way: the
    /// anchor was given up (`expect_copies`), for the import window to say
    /// so (`take_anchor_abandoned`).
    anchor_abandoned: bool,
    /// The world frame's origin the places above are in (`follow_frame`).
    frame: Option<(u32, u32)>,
    /// Copies selected as they come (Ctrl+D) and inventory rezzes still
    /// awaited: they arrive created-selected too (`creating`).
    copies_asked: std::collections::VecDeque<std::time::Instant>,
    /// The created-selected prims already seen when those were asked for
    /// or since: a new one answers one of them.
    copies_known: std::collections::HashSet<Uuid>,
    /// A prim the import window took as an anchor's while a copy or a rez
    /// was also on its way: it may have been the copy, so the anchor is
    /// still held until its own wait ends.
    held_until: Option<std::time::Instant>,
    /// What is under the Create tool's click (`place::creation_hit`), given
    /// by the app with the click.
    pub creation_hit: Option<CreationHit>,
    /// Selection rectangle being dragged (start, current in pixels, extend).
    pub rect: Option<((f32, f32), (f32, f32), bool)>,
    /// The press behind `rect`, until it is known to be a click: the object
    /// under it, selected on release (LLToolSelect::handleMouseUp). A drag
    /// past the slop drops it, so the object it started on has to be taken
    /// by the rectangle like any other (LLToolSelectRect::handleHover).
    press: Option<Option<ObjKey>>,
    /// What a click (not a drag) of `press` does with the face under it,
    /// outside "Select face": Ctrl+Shift, or Shift / Ctrl set to select a
    /// face (face_buttons.rs).
    press_face: Option<(u8, face_buttons::FaceClick)>,
    /// Space of the object under the press. A press on empty space can
    /// extend the current selection in its own space.
    rect_space: Option<SelectType>,
    /// The press has left the click's slop (`rect_dragged`): a rectangle
    /// until its release, even if the cursor comes back.
    rect_walked: bool,
    /// Compact section (Rights, Transform, Features, Materials, Contents, Shape).
    pub tab: usize,
    /// Last message for the floater's status line.
    pub status: String,
    last_frame: Option<Instant>,
}

impl Default for BuildTool {
    fn default() -> Self {
        BuildTool {
            wireframe_supported: true,
            export_assets: None,
            wheel_selection: cycle::Wheel::default(),
            material_preview_faces: HashMap::new(),
            material_preview_mode: None,
            material_tab_for: None,
            keep_material_tab: false,
            open: false,
            tool: Tool::Edit,
            main_open: false,
            tool_windows: Vec::new(),
            edit_mode: EditMode::Move,
            focus_mode: FocusMode::Zoom,
            grab_mode: GrabMode::Move,
            selection: Vec::new(),
            hud_editing: false,
            point_pick: None,
            faces: HashMap::new(),
            last_face: None,
            double_press: false,
            create_selects: false,
            face_counts: HashMap::new(),
            face_count_shapes: HashMap::new(),
            grid_objects: Vec::new(),
            physics: HashMap::new(),
            physics_materials_known: HashSet::new(),
            mesh_physics: mesh_physics::MeshPhysics::default(),
            costs: costs::Costs::default(),
            contents: contents::Contents::default(),
            replacement: replace::Replacement::default(),
            grab: grab::Grab::default(),
            align: align::Align::default(),
            place: place::Place::default(),
            ui: ui::FloaterState::default(),
            confirm_contents_delete: true,
            caps: HashMap::new(),
            next_tag: 1,
            menu_selection: false,
            selection_linked: false,
            stretch_sent: Vec::new(),
            stretch_stack: Vec::new(),
            stretch_redo: Vec::new(),
            transform_preview: false,
            pending_link: None,
            link_triangles: HashMap::new(),
            link_properties: HashSet::new(),
            pending_unlink: None,
            props: HashMap::new(),
            cam: Cam::default(),
            out: Vec::new(),
            material_uploads: Default::default(),
            worn_item_edits: Vec::new(),
            local_appearance_changes: Vec::new(),
            color_preview: Vec::new(),
            manip: manip::Manip::default(),
            land: land::LandTool::default(),
            pending_create: None,
            shape_capture: false,
            default_object_perms: None,
            default_object_perms_posted: false,
            new_asked: Default::default(),
            late: Default::default(),
            late_evicted: Vec::new(),
            late_copies: Default::default(),
            anchor_abandoned: false,
            frame: None,
            copies_asked: Default::default(),
            copies_known: Default::default(),
            held_until: None,
            creation_hit: None,
            rect: None,
            press: None,
            press_face: None,
            rect_space: None,
            rect_walked: false,
            tab: 6,
            status: String::new(),
            last_frame: None,
        }
    }
}

impl BuildTool {
    /// The session is over: nothing selected, typed, asked, copied or
    /// awaited in it reaches the next one, which may be another account's,
    /// in the same region with the same objects. A colour being tried is
    /// dropped as it is: putting the old one back would send it to the next
    /// session. The windows close, as `close` leaves them; a field added to
    /// the struct is not carried over unless it is named below.
    pub fn session_ended(&mut self) {
        // what these already sent stays done: nobody is left to finish it
        for (job, busy) in [
            ("object replacement", self.replacement_busy()),
            ("contents permissions", self.ui.bulk.job.is_some()),
            ("deep permissions", self.ui.bulk.deep.is_some()),
        ] {
            if busy {
                log::warn!("{job}: interrupted by the end of the session, the objects may be partly changed");
            }
        }
        let mut old = std::mem::take(self);
        old.ui.session_ended();
        *self = BuildTool {
            wireframe_supported: old.wireframe_supported,
            tool: old.tool,
            edit_mode: old.edit_mode,
            // (the view's zoom on a HUD is put back once it is not selected)
            hud_editing: old.hud_editing,
            confirm_contents_delete: old.confirm_contents_delete,
            // the choices, not the replacement prepared or under way
            replacement: replace::Replacement {
                options: old.replacement.options,
                ..Default::default()
            },
            // an answer to the old session's requests finds none here
            next_tag: old.next_tag,
            // this viewer's own local textures, nothing sent
            local_appearance_changes: old.local_appearance_changes,
            cam: old.cam,
            ui: old.ui,
            tab: old.tab,
            ..BuildTool::default()
        };
    }
}

pub fn root_of(world: &World, mut idx: usize) -> usize {
    for _ in 0..64 {
        let Some(o) = world.objects.get(idx) else {
            break;
        };
        if o.parent_id == 0 {
            break;
        }
        match world.objects.parent_of(o) {
            Some(p) if !world.objects.get(p).is_some_and(|po| po.is_avatar()) => idx = p,
            _ => break,
        }
    }
    idx
}

#[derive(Default)]
pub struct ObjectHighlights {
    /// Auxiliary highlights shown without a Build selection still follow scene depth.
    pub through_walls: bool,
    pub wire: HashMap<usize, bool>,
    /// Object index to root (true) or child (false), also in Edit linked mode.
    pub contours: HashMap<usize, bool>,
}

/// The three spaces a selection lives in (ESelectType of llselectmgr.h):
/// objects of one are never selected with those of another
/// (LLSelectMgr::canSelectObject).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectType {
    World,
    /// Worn on our avatar's body: edited relative to its attachment point.
    Attachment,
    Hud,
}

/// LLSelectMgr::getSelectTypeForObject: what `idx` hangs from.
pub fn select_type(world: &World, mut idx: usize) -> SelectType {
    for _ in 0..64 {
        let Some(o) = world.objects.get(idx) else { break };
        let Some(parent) = world.objects.parent_of(o) else { break };
        if world.objects.get(parent).is_some_and(|p| p.is_avatar()) {
            return if (31..=38).contains(&o.attachment_point()) {
                SelectType::Hud
            } else {
                SelectType::Attachment
            };
        }
        idx = parent;
    }
    SelectType::World
}

/// What RLVa lets stay selected: @edit's rules (RlvActions::canEdit), and
/// under @interact only a HUD (LLSelectMgr::deselectAllIfTooFar, whose
/// fall-back drops any other selection; LLViewerWindow::cursorIntersect
/// refuses the pick).
pub fn rlva_selectable(world: &World, idx: usize) -> bool {
    world.rlva_can_edit(idx) && (!world.rlva.has("interact") || world.hud_root(idx).is_some())
}

/// World objects and what avatars wear, our HUDs included. The attachments of
/// other avatars can be selected to be looked at, never changed
/// ([`worn_by_other`]).
pub fn selectable(world: &World, idx: usize) -> bool {
    world.rlva_within_fartouch(idx) && selectable_within(world, idx)
}

/// [`selectable`] without @fartouch's distance: what the build tools open
/// on from the menu of a right click on a surface within 1.5 m.
pub fn selectable_within(world: &World, idx: usize) -> bool {
    rlva_selectable(world, idx) && selectable_kind(world, idx)
}

/// What a right click selects for the time of its menu (`temp_select` in
/// LLToolSelect::handleObjectSelection, indra/newview/lltoolselect.cpp):
/// an object RLVa keeps from edits too (RlvActions::canEdit only refuses a
/// selection that is not temporary), and under @fartouch one whose own
/// place is too far when the surface clicked is within 1.5 m (`near`).
/// @interact leaves a HUD alone.
pub fn menu_selectable(world: &World, idx: usize, near: bool) -> bool {
    (!world.rlva.has("interact") || world.hud_root(idx).is_some())
        && (near || world.rlva_within_fartouch(idx))
        && selectable_kind(world, idx)
}

/// What RLVa lets the menu's own selection keep
/// (LLSelectMgr::deselectAllIfTooFar: a transient node is not asked
/// RlvActions::canEdit; under @interact only a HUD stays).
pub fn rlva_keeps_menu_selection(world: &World, idx: usize) -> bool {
    !world.rlva.has("interact") || world.hud_root(idx).is_some()
}

/// `idx` hangs from an avatar that is not ours. LLSelectNode::allowOperationOnNode
/// (indra/newview/llselectmgr.cpp): "only owners can move or modify their
/// attachments, no proxy allowed", whatever rights the simulator reports (a
/// friend's modify right, a group). `can_transform`, `can_modify`, Align and
/// Undo / Redo refuse such an object. The manipulators' lock is stricter than
/// the Legacy Viewer, whose LLManipTranslate::canAffectSelection only reads
/// the simulator's permMove / permModify. The Contents tab keeps its god
/// exception (`contents_modifiable`, as LLPanelContents::getState).
pub fn worn_by_other(world: &World, mut idx: usize) -> bool {
    for _ in 0..64 {
        let Some(o) = world.objects.get(idx) else { return false };
        let Some(parent) = world.objects.parent_of(o) else { return false };
        if let Some(p) = world.objects.get(parent).filter(|p| p.is_avatar()) {
            return p.full_id != world.agent_id;
        }
        idx = parent;
    }
    false
}

/// An object of a kind that can be selected: a prim or a tree, in the world
/// or worn by an avatar.
fn selectable_kind(world: &World, idx: usize) -> bool {
    let mut i = idx;
    for _ in 0..64 {
        let Some(o) = world.objects.get(i) else {
            return false;
        };
        if (o.is_client_preview() && !o.is_editable_preview())
            || o.is_avatar()
            || o.pcode != aurora_prim::params::LL_PCODE_VOLUME && !o.is_tree()
        {
            return false;
        }
        if o.parent_id == 0 {
            return true;
        }
        match world.objects.parent_of(o) {
            Some(p) => {
                if let Some(parent) = world.objects.get(p)
                    && parent.is_avatar()
                {
                    // Another avatar's attachment is selectable too
                    // (LLSelectMgr::canSelectObject only refuses avatars); what
                    // may be changed is `worn_by_other`'s to refuse. Its HUDs
                    // are never ours to pick (cursorIntersect with a HUD pick
                    // only takes our own).
                    return parent.full_id == world.agent_id || !(31..=38).contains(&o.attachment_point());
                }
                i = p;
            }
            None => return true,
        }
    }
    false
}

/// Editing uses the attachment point, never the avatar's world transform
/// (LLViewerJointAttachment / LLSelectMgr::sendMultipleUpdate).
pub fn edit_parent(world: &World, idx: usize, now: Instant) -> Option<(Vec3, Quat)> {
    let o = world.objects.get(idx)?;
    let parent_idx = world.objects.parent_of(o)?;
    let (p, r, _) = crate::scene::Scene::object_transform(world, idx, now, 0)?;
    if world.objects.get(parent_idx)?.is_avatar() {
        // the attachment point as posed now, on the body or in the HUD (the
        // root is drawn at most 3.5 m from it, scene/draw_limits.rs)
        let rotation = (r * o.rotation.inverse()).normalize();
        Some((p - rotation * crate::scene::draw_limits::attachment_offset(o.position), rotation))
    } else {
        crate::scene::Scene::object_transform(world, parent_idx, now, 0).map(|(p, r, _)| (p, r))
    }
}

/// A worn prim's position and rotation relative to its attachment point
/// (LLViewerObject::getPositionEdit / getRotationEdit): the root's own, a
/// child's composed with its root's. Firestorm and Alchemy show and type a
/// worn child's values this way (LLPanelObject::getState, sendPosition and
/// sendRotation, indra/newview/llpanelobject.cpp). None for an object in the
/// world, whose values are the region's.
pub fn worn_edit_values(world: &World, idx: usize) -> Option<(Vec3, Quat)> {
    if select_type(world, idx) == SelectType::World {
        return None;
    }
    let o = world.objects.get(idx)?;
    let root = root_of(world, idx);
    if root == idx {
        return Some((o.position, o.rotation));
    }
    let r = world.objects.get(root)?;
    Some((r.position + r.rotation * o.position, (r.rotation * o.rotation).normalize()))
}

/// Editable linkset, excluding seated avatars and everything they wear.
/// LLViewerObject::addThisAndNonJointChildren (indra/newview/llviewerobject.cpp).
pub fn family(world: &World, root: usize) -> Vec<usize> {
    let mut out = Vec::new();
    family_into(world, root, &mut out);
    out
}

fn family_into(world: &World, root: usize, out: &mut Vec<usize>) {
    out.clear();
    out.push(root);
    let mut i = 0;
    while i < out.len() && out.len() < 4096 {
        if let Some(o) = world.objects.get(out[i])
            && !o.is_avatar()
        {
            out.extend(
                world
                    .objects
                    .children_of(&o.key)
                    .iter()
                    .copied()
                    .filter(|&child| world.objects.get(child).is_some_and(|o| !o.is_avatar())),
            );
        }
        i += 1;
    }
}

/// UI points a press may wander and still be a click, with or without
/// Shift / Ctrl: the hand moves a little as it clicks, and a 3 pixel slop
/// turned such clicks into a tiny rectangle that selected or deselected
/// (the human's report, 2026-11-22). The same radius as a right click
/// that does not orbit (app.rs, RightGesture).
pub(crate) const CLICK_SLOP_POINTS: f32 = 10.0;

/// Whether a press moved from `a` to `b` (physical pixels, `ppp` of them
/// per UI point) left the click's slop.
fn rect_dragged(a: (f32, f32), b: (f32, f32), ppp: f32) -> bool {
    let (dx, dy) = ((a.0 - b.0) / ppp, (a.1 - b.1) / ppp);
    dx * dx + dy * dy >= CLICK_SLOP_POINTS * CLICK_SLOP_POINTS
}

/// LLToolSelectRect::handleMouseUp and `draw` (indra/newview/lltoolselectrect.cpp,
/// originally LGPL 2.1): Ctrl alone, `mask == MASK_CONTROL`, makes the
/// rectangle deselect and paints it red; Shift, or Ctrl with it, still adds.
fn rect_deselect(mods: Mods) -> bool {
    mods.ctrl && !mods.shift && !mods.alt
}

/// Object indices of a selection with their highlight (true = root color):
/// whole linksets, or the selected prims with "Edit linked".
pub fn highlighted_of(world: &World, selection: &[ObjKey], linked: bool) -> Vec<(usize, bool)> {
    let mut out = Vec::with_capacity(selection.len());
    let mut seen = crate::fast_hash::FastSet::default();
    let mut members = Vec::new();
    for key in selection {
        let Some(idx) = world.objects.index_of(key) else {
            continue;
        };
        if linked {
            let root = root_of(world, idx) == idx;
            out.push((idx, root));
        } else {
            let root = root_of(world, idx);
            if seen.insert(root) {
                out.push((root, true));
                family_into(world, root, &mut members);
                out.extend(members[1..].iter().copied().filter(|&p| seen.insert(p)).map(|p| (p, false)));
            }
        }
    }
    out
}

/// Bounds of a selection in the primary object's frame (LLBBox::addBBoxAgent).
/// Rotating region coordinates loses the small corner offsets of an
/// attachment high above the ground (#2137).
pub fn bounds_of(world: &World, selection: &[ObjKey], linked: bool, now: Instant) -> Option<Bounds> {
    selection_bounds(world, selection, linked, now).map(|(bounds, _, _)| bounds)
}

fn selection_bounds(world: &World, selection: &[ObjKey], linked: bool, now: Instant) -> Option<(Bounds, glam::DVec3, usize)> {
    let primary = world.objects.index_of(selection.first()?)?;
    let (origin, rot, _) = crate::scene::anchors::edit_transform(world, primary, now)?;
    let prims = highlighted_of(world, selection, linked);
    let count = prims.len();
    let inv = rot.inverse();
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (idx, _) in prims {
        let Some((p, r, _)) = crate::scene::anchors::edit_transform(world, idx, now) else {
            continue;
        };
        let center = inv * (p - origin).as_vec3();
        // The three projected half axes give the extremes of all eight corners.
        let half = glam::Mat3::from_quat(inv * r).abs() * (world.visual_scale(idx).abs() * 0.5);
        lo = lo.min(center - half);
        hi = hi.max(center + half);
    }
    if lo.x > hi.x {
        return None;
    }
    let center = origin + (rot * ((lo + hi) * 0.5)).as_dvec3();
    Some((
        Bounds {
            center: center.as_vec3(),
            rotation: rot,
            half: (hi - lo) * 0.5,
        },
        center,
        count,
    ))
}

/// LLSelectMgr::getGrid: world grid, the selection's own frame ("local"),
/// or the frame of the objects chosen as reference ("Use Selection for
/// Grid").
pub fn grid_of(s: &BuildSettings, bounds: Option<&Bounds>, reference: Option<&Bounds>) -> Grid {
    let bounds = if s.grid_mode == 2 { reference } else { bounds };
    match (s.grid_mode, bounds) {
        (1 | 2, Some(b)) => Grid {
            origin: b.center,
            rotation: b.rotation,
            scale: b.half.max(Vec3::splat(0.001)),
            world: false,
        },
        _ => Grid {
            origin: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::splat(s.grid_resolution.max(0.001)),
            world: true,
        },
    }
}

impl BuildTool {
    pub fn send(&mut self, c: BuildCmd) {
        self.send_inner(c, None);
    }

    /// `send` for a drag release: `stretch` says whether the drag was a
    /// one-axis linkset stretch, so that Edit-linked stretches of several
    /// prims do not record a stretch step of their own.
    fn send_release(&mut self, c: BuildCmd, stretch: bool) {
        self.send_inner(c, Some(stretch));
    }

    fn send_inner(&mut self, c: BuildCmd, stretch: Option<bool>) {
        if let BuildCmd::Transform { handle, updates } = &c {
            self.note_stretch_transform(*handle, updates, stretch);
        }
        self.out.push(NetCommand::Build(c));
    }

    /// A one-axis linkset stretch sends each prim itself (no UPD_LINKED_SETS).
    /// The simulator then holds an undo step per prim, so Ctrl+Z / Ctrl+Y name
    /// every one. Each such stretch is its own step: a second stretch does not
    /// replace the first, so two undos name the children twice. A later
    /// Transform of those prims (a move) sits on top: the next undo names the
    /// selection's roots alone (LLSelectMgr::undo, SEND_ONLY_ROOTS); the
    /// stretch steps stay, so the undo after that names the children again.
    /// Restating the numbers the last step already sent (the Object tab as the
    /// drag ends) is not that later step. A later Transform after every stretch
    /// has been undone drops the batch: the simulator has cleared that redo.
    fn note_stretch_transform(&mut self, handle: RegionHandle, updates: &[TransformUpdate], stretch: Option<bool>) {
        if self.restates_stretch(handle, updates) {
            // A restated packet of a drag already open keeps its Later marker
            // alive, so a still handle does not split one edit in two.
            let now = Instant::now();
            let keys: Vec<ObjKey> = updates
                .iter()
                .map(|u| ObjKey {
                    region: handle,
                    local_id: u.local_id,
                })
                .collect();
            for step in &mut self.stretch_stack {
                // Each linkset keeps its own edit time: a restated packet
                // refreshes only the prims it names.
                let StretchStep::Later { times, .. } = step else { continue };
                let fresh: Vec<ObjKey> = times
                    .iter()
                    .filter(|(k, at)| keys.contains(k) && now.saturating_duration_since(*at) < STRETCH_EDIT_GAP)
                    .map(|(k, _)| *k)
                    .collect();
                for (k, at) in times.iter_mut() {
                    if fresh.contains(k) {
                        *at = now;
                    }
                }
            }
            return;
        }
        let stretch =
            stretch.unwrap_or_else(|| updates.len() >= 2 && updates.iter().any(|u| u.scale.is_some()) && updates.iter().all(|u| !u.linked));
        if stretch {
            let prims: Vec<ObjKey> = updates
                .iter()
                .map(|u| ObjKey {
                    region: handle,
                    local_id: u.local_id,
                })
                .collect();
            let sent: Vec<StretchSent> = updates.iter().map(|u| StretchSent::from_update(handle, u)).collect();
            self.stretch_sent = sent.clone();
            self.stretch_redo.retain(|step| !shares_prims(step.prims(), &prims));
            self.stretch_stack.push(StretchStep::Stretch { prims, sent });
            return;
        }
        let keys: Vec<ObjKey> = updates
            .iter()
            .map(|u| ObjKey {
                region: handle,
                local_id: u.local_id,
            })
            .collect();
        let sent: Vec<StretchSent> = updates.iter().map(|u| StretchSent::from_update(handle, u)).collect();
        // A Transform of prims from more than one linkset (a joint move of two
        // selected roots) is a later step for each linkset it moves: each gets
        // its own marker and sent poses, so undoing one names its moved roots
        // alone instead of the children of its newest stretch step.
        let mut covered: Vec<ObjKey> = Vec::new();
        let mut markers: Vec<(usize, Vec<ObjKey>, Vec<StretchSent>)> = Vec::new();
        for (index, step) in self.stretch_stack.iter().enumerate().rev() {
            let prims = step.prims();
            let mine: Vec<ObjKey> = keys.iter().filter(|k| prims.contains(k) && !covered.contains(k)).copied().collect();
            if mine.is_empty() {
                continue;
            }
            covered.extend(mine.iter().copied());
            let my_sent: Vec<StretchSent> = sent
                .iter()
                .filter(|s| mine.iter().any(|k| k.region == s.region && k.local_id == s.local_id))
                .cloned()
                .collect();
            markers.push((index, prims.to_vec(), my_sent));
        }
        if markers.is_empty() {
            // A move after an undone stretch: the simulator cleared that redo
            // on the moved prims, so the stretch branch they were in is gone.
            self.stretch_redo.retain(|step| !shares_prims(step.prims(), &keys));
            self.remember_stretch_sent(&sent);
            return;
        }
        self.remember_stretch_sent(&sent);
        let touched: Vec<ObjKey> = markers.iter().flat_map(|(_, prims, _)| prims.clone()).collect();
        self.stretch_redo
            .retain(|step| !shares_prims(step.prims(), &touched) && !shares_prims(step.prims(), &keys));
        // Streamed packets of one edit sit on one Later marker, not one each,
        // and edits more than STRETCH_EDIT_GAP apart get their own marker (as
        // the simulator's 400 ms edit boundary in demo_sim.rs). The undo
        // before the stretch still names the children. Each moved prim keeps
        // its own edit time, so an edit of one linkset cannot keep another
        // linkset's marker active past its gap.
        let now = Instant::now();
        let mut added: Vec<StretchStep> = Vec::new();
        for (index, prims, my_sent) in markers.into_iter().rev() {
            let key_of = |s: &StretchSent| ObjKey {
                region: s.region,
                local_id: s.local_id,
            };
            if let Some(StretchStep::Later { sent: last, times, .. }) = self.stretch_stack.get_mut(index) {
                let mut fresh_keys: Vec<ObjKey> = Vec::new();
                let mut fresh: Vec<StretchSent> = Vec::new();
                let mut stale_keys: Vec<ObjKey> = Vec::new();
                let mut stale: Vec<StretchSent> = Vec::new();
                for s in my_sent {
                    let k = key_of(&s);
                    // A prim of this marker with no time was closed by Undo
                    // or Redo (`undo` drops its time): a new move opens its own
                    // marker, even while another prim keeps this one active.
                    let key_fresh = match times.iter().find(|(tk, _)| *tk == k) {
                        Some((_, at)) => now.saturating_duration_since(*at) < STRETCH_EDIT_GAP,
                        None => false,
                    };
                    if key_fresh {
                        fresh_keys.push(k);
                        fresh.push(s);
                    } else {
                        stale_keys.push(k);
                        stale.push(s);
                    }
                }
                if !fresh.is_empty() {
                    // Keep the other moved prims' poses: each keeps its own marker.
                    last.retain(|s| !fresh_keys.contains(&key_of(s)));
                    last.extend(fresh);
                    for k in fresh_keys {
                        if let Some((_, at)) = times.iter_mut().find(|(tk, _)| *tk == k) {
                            *at = now;
                        } else {
                            times.push((k, now));
                        }
                    }
                }
                if !stale.is_empty() {
                    added.push(StretchStep::Later {
                        prims: stale_keys.clone(),
                        sent: stale,
                        times: stale_keys.into_iter().map(|k| (k, now)).collect(),
                    });
                }
            } else {
                let times = my_sent.iter().map(|s| (key_of(s), now)).collect();
                added.push(StretchStep::Later {
                    prims,
                    sent: my_sent,
                    times,
                });
            }
        }
        self.stretch_stack.extend(added);
    }

    /// Record what the last Transform sent, keeping the fields of prims a
    /// partial update (a root-only move) did not send: a later face drag back
    /// to the same pose then restates the whole linkset and is not a stretch.
    fn remember_stretch_sent(&mut self, sent: &[StretchSent]) {
        for s in sent {
            if let Some(old) = self
                .stretch_sent
                .iter_mut()
                .find(|e| e.region == s.region && e.local_id == s.local_id)
            {
                if s.position.is_some() {
                    old.position = s.position;
                }
                if s.rotation.is_some() {
                    old.rotation = s.rotation;
                }
                if s.scale.is_some() {
                    old.scale = s.scale;
                }
            } else {
                self.stretch_sent.push(s.clone());
            }
        }
    }

    fn restates_stretch(&self, handle: RegionHandle, updates: &[TransformUpdate]) -> bool {
        !self.stretch_sent.is_empty()
            && updates.iter().all(|u| {
                self.stretch_sent
                    .iter()
                    .any(|sent| sent.region == handle && sent.local_id == u.local_id && sent.matches(u))
            })
    }

    /// Prims of the newest stretch step (walking through Later markers).
    #[cfg(test)]
    fn last_stretch_prims(&self, redo: bool) -> Option<&[ObjKey]> {
        let (primary, secondary) = if redo {
            (self.stretch_redo.as_slice(), self.stretch_stack.as_slice())
        } else {
            (self.stretch_stack.as_slice(), self.stretch_redo.as_slice())
        };
        primary.iter().rev().chain(secondary.iter().rev()).find_map(|step| match step {
            StretchStep::Stretch { prims, .. } => Some(prims.as_slice()),
            StretchStep::Later { .. } => None,
        })
    }

    #[cfg(test)]
    pub(crate) fn stretch_prims(&self) -> &[ObjKey] {
        self.last_stretch_prims(false).unwrap_or(&[])
    }

    /// The edit manipulator in use, with the modifier keys of the Edit tool
    /// (lltoolcomp: Ctrl = rotate, Ctrl+Shift = stretch).
    pub fn effective_mode(&self, m: Mods) -> EditMode {
        match (self.edit_mode, m.ctrl, m.shift) {
            (EditMode::Move, true, false) => EditMode::Rotate,
            (EditMode::Move, true, true) => EditMode::Stretch,
            (EditMode::Stretch, true, false) => EditMode::Rotate,
            (EditMode::Rotate, true, true) => EditMode::Stretch,
            (m, _, _) => m,
        }
    }

    /// Give object handles precedence over overlapping local pose handles.
    /// Floaters still own their input; this only arbitrates the world overlays.
    pub fn manipulator_at(&self, world: &World, settings: &BuildSettings, cursor: (f32, f32), mods: Mods) -> bool {
        let mode = self.effective_mode(mods);
        if !self.open
            || self.tool != Tool::Edit
            || !mode.is_manip()
            || !manip::can_transform_selection(world, &self.selection, self.selection_linked, mode)
        {
            return false;
        }
        manip::frame(
            world,
            settings,
            &self.selection,
            self.selection_linked,
            Instant::now(),
            self.manip.grid_ref.as_ref(),
        )
        .is_some_and(|frame| self.manip.pick(&self.cam, &frame, mode, cursor).is_some())
    }

    /// Opens the build tools on `tool`, which becomes the one in use: in
    /// the Aurora style the main window for Edit, the tool's own window
    /// for the others (tool_windows.rs); the Legacy style's single window.
    pub fn open_build(&mut self, tool: Tool) {
        self.open = true;
        // a right-click selection becomes the build selection
        self.menu_selection = false;
        self.set_tool(tool);
        if self.ui.legacy() || tool == Tool::Edit {
            self.main_open = true;
        } else {
            self.tool_windows.retain(|t| *t != tool);
            self.tool_windows.push(tool);
        }
    }

    /// LLFloaterTools::onClose: everything is deselected, the tools reset
    /// (resetToolState: zoom, no spin / lift).
    pub fn close(&mut self, world: &mut World, s: &mut BuildSettings) {
        if self.replacement_busy() {
            self.status = aurora_i18n::tr!("replace-waiting-server").into();
            return;
        }
        self.shape_capture = false;
        self.cancel_replacement(world);
        self.cancel_color_picker(world);
        self.commit_color_edit();
        self.open = false;
        self.main_open = false;
        self.tool_windows.clear();
        self.place.stop();
        self.manip.cancel();
        self.manip.restore_cancelled(world);
        self.land.cancel();
        self.grab_up();
        self.rect = None;
        self.press = None;
        self.deselect_all(world);
        self.faces.clear();
        self.sync_hud_zoom(world);
        s.edit_linked = false;
        self.focus_mode = FocusMode::Zoom;
        self.grab_mode = GrabMode::Move;
        self.update_material_preview(world, s);
    }

    // ---- selection

    /// Object indices of the selection with their highlight (true = root
    /// color): whole linksets, or the selected prims with "Edit linked".
    pub fn highlighted(&self, world: &World) -> Vec<(usize, bool)> {
        let mut out = highlighted_of(world, &self.selection, self.selection_linked);
        if let Some((idx, root)) = self.replacement_highlight(world)
            && !out.iter().any(|(i, _)| *i == idx)
        {
            out.push((idx, root));
        }
        out
    }

    fn replacement_highlight(&self, world: &World) -> Option<(usize, bool)> {
        let source = self
            .replacement
            .draft
            .as_ref()
            .and_then(|d| d.source)
            .or_else(|| self.replacement.job.as_ref().filter(|j| !j.stage.terminal()).map(|j| j.source));
        let idx = world.objects.index_of_uuid(&source?)?;
        Some((idx, world.objects.get(idx)?.parent_id == 0))
    }

    /// Whether editing this selection can change the camera's focus object.
    pub fn edits_object(&self, world: &World, id: &Uuid) -> bool {
        if !self.open || self.tool != Tool::Edit {
            return false;
        }
        let Some(idx) = world.objects.index_of_uuid(id) else { return false };
        let Some(o) = world.objects.get(idx) else { return false };
        self.selection.contains(&o.key)
            || (!self.selection_linked
                && self.selection.iter().any(|key| {
                    world
                        .objects
                        .index_of(key)
                        .is_some_and(|selected| root_of(world, selected) == root_of(world, idx))
                }))
    }

    /// Local ids to send ObjectSelect / ObjectDeselect for, per region.
    fn wire_ids(&self, world: &World, keys: &[ObjKey], linked: bool) -> HashMap<RegionHandle, Vec<u32>> {
        let mut by_region: HashMap<RegionHandle, Vec<u32>> = HashMap::new();
        for key in keys {
            let Some(idx) = world.objects.index_of(key) else {
                continue;
            };
            let prims = if linked { vec![idx] } else { family(world, idx) };
            for p in prims {
                if let Some(o) = world.objects.get(p) {
                    by_region.entry(o.key.region).or_default().push(o.key.local_id);
                }
            }
        }
        by_region
    }

    pub fn is_selected(&self, key: &ObjKey) -> bool {
        self.selection.contains(key)
    }

    /// The unit a click on object `idx` selects.
    pub fn unit_of(world: &World, idx: usize, linked: bool) -> Option<ObjKey> {
        if !selectable(world, idx) {
            return None;
        }
        let i = if linked { idx } else { root_of(world, idx) };
        world.objects.get(i).map(|o| o.key)
    }

    /// Click on an object (lltoolselect): replace the selection, or with
    /// Shift / Ctrl add it or take it out.
    pub fn click_select(&mut self, world: &mut World, s: &BuildSettings, idx: Option<usize>, extend: bool) {
        if self.replacement_active() {
            return;
        }
        if self.selection_linked != s.edit_linked && !self.selection.is_empty() {
            self.deselect_all(world);
        }
        self.selection_linked = s.edit_linked;
        // LLToolSelect::handleObjectSelection: a click on an object RLVa
        // keeps from edits (RlvActions::canEdit) leaves the selection as it
        // is, where a click on nothing clears it.
        if let Some(i) = idx
            && !world.rlva_can_edit(i)
            && selectable_kind(world, i)
        {
            return;
        }
        let unit = idx.and_then(|i| Self::unit_of(world, i, s.edit_linked));
        self.click_select_unit(world, s, idx, unit, extend);
    }

    fn click_select_unit(&mut self, world: &mut World, s: &BuildSettings, idx: Option<usize>, unit: Option<ObjKey>, extend: bool) {
        let Some(unit) = unit else {
            if !extend {
                self.deselect_all(world);
            }
            return;
        };
        // LLSelectMgr keeps world, worn and HUD selections in separate spaces.
        if let Some(i) = idx
            && !self.selection.is_empty()
            && select_type(world, i) != self.select_type(world)
        {
            self.deselect_all(world);
        }
        if extend {
            if self.is_selected(&unit) {
                self.deselect(world, &[unit]);
            } else {
                self.add(world, unit);
            }
        } else if !self.is_selected(&unit) || (s.edit_linked && self.selection.len() > 1) {
            // LLToolSelect::handleObjectSelection clears the other selected
            // parts when ignore_group is true, even if this part is selected.
            self.deselect_all(world);
            self.add(world, unit);
        } else {
            // clicking a selected object makes it the primary one
            self.selection.retain(|k| *k != unit);
            self.selection.insert(0, unit);
        }
    }

    /// Several objects selected at once, replacing the selection: the
    /// Area Search menu's selectObjectAndFamily on each row, the first one
    /// primary. Objects of another kind than the first (worn, HUD) are left
    /// out, as LLSelectMgr keeps them in separate selections.
    pub fn select_many(&mut self, world: &mut World, s: &BuildSettings, idxs: &[usize]) {
        if self.replacement_active() {
            return;
        }
        self.deselect_all(world);
        self.selection_linked = s.edit_linked;
        let kind = idxs.first().map(|&i| select_type(world, i));
        let mut seen = std::collections::HashSet::new();
        let units: Vec<ObjKey> = idxs
            .iter()
            .filter(|&&i| Some(select_type(world, i)) == kind && passes_select_filters(world, s, i))
            .filter_map(|&i| Self::unit_of(world, i, s.edit_linked))
            .filter(|u| seen.insert(*u))
            .collect();
        for id in units
            .iter()
            .filter_map(|key| world.objects.index_of(key))
            .filter_map(|i| world.objects.get(root_of(world, i)).map(|o| o.full_id))
        {
            self.link_properties.remove(&id);
        }
        // each comes in with all its faces, as in `add`
        for (idx, _) in highlighted_of(world, &units, self.selection_linked) {
            if let Some(o) = world.objects.get(idx) {
                self.faces.remove(&o.key);
            }
        }
        // one ObjectSelect per region and 254 prims (sendListToRegions)
        for (handle, ids) in self.wire_ids(world, &units, self.selection_linked) {
            self.send(BuildCmd::Select { handle, local_ids: ids });
        }
        self.selection = units;
    }

    /// Right click on an object: select it like a click while the menu is
    /// open (LLToolPie::handleRightClickPick -> LLToolSelect::handleObjectSelection
    /// with temp_select). Returns whether something got selected.
    pub fn select_for_menu(&mut self, world: &mut World, s: &BuildSettings, idx: usize) -> bool {
        self.select_for_menu_with(world, s, idx, false)
    }

    /// Whether a right click extends the selection: Shift alone or Ctrl
    /// alone, nothing else held (`pick.mKeyMask == MASK_SHIFT ||
    /// pick.mKeyMask == MASK_CONTROL` in
    /// LLToolSelect::handleObjectSelection).
    pub fn menu_extends(shift: bool, ctrl: bool, alt: bool) -> bool {
        shift != ctrl && !alt
    }

    /// As [`Self::select_for_menu`], with the click's modifiers: Shift or
    /// Ctrl alone adds the object to the selection or takes it out
    /// (`extend_select` in LLToolSelect::handleObjectSelection, which
    /// LLToolPie::handleRightClickPick calls with the click's mask).
    pub fn select_for_menu_with(&mut self, world: &mut World, s: &BuildSettings, idx: usize, extend: bool) -> bool {
        self.select_for_menu_near(world, s, idx, extend, false)
    }

    /// Whether the right click's selection of `idx` can only be temporary:
    /// RLVa keeps the object from edits, or @fartouch finds it too far. The
    /// build tools close first on such an object
    /// (LLToolMgr::leaveBuildMode in LLToolSelect::handleObjectSelection).
    pub fn menu_only(world: &World, idx: usize) -> bool {
        !world.rlva_can_edit(idx) || !world.rlva_within_fartouch(idx)
    }

    /// As [`Self::select_for_menu_with`], with `near`: the surface clicked
    /// is within 1.5 m. The selection is temporary, so it takes what RLVa
    /// keeps from edits and, with `near`, what @fartouch finds too far
    /// (`menu_selectable`), once the build tools are closed (`menu_only`).
    pub fn select_for_menu_near(&mut self, world: &mut World, s: &BuildSettings, idx: usize, extend: bool, near: bool) -> bool {
        if !menu_selectable(world, idx, near) || self.replacement_active() || (self.open && Self::menu_only(world, idx)) {
            return false;
        }
        if self.selection_linked != s.edit_linked && !self.selection.is_empty() {
            self.deselect_all(world);
        }
        self.selection_linked = s.edit_linked;
        let unit = world
            .objects
            .get(if s.edit_linked { idx } else { root_of(world, idx) })
            .map(|o| o.key);
        self.click_select_unit(world, s, Some(idx), unit, extend);
        if !self.open {
            self.menu_selection = true;
        }
        !self.selection.is_empty()
    }

    /// The object an entry of the right-click menu acts on (Take, Delete,
    /// Return…), selected for the time of the action. The Legacy Viewer
    /// still holds the menu's temporary selection when the entry runs; here
    /// the menu released it as it closed, so it is taken again the same
    /// way, and not as a click of the build tools, which selects nothing of
    /// what RLVa keeps from edits (`click_select`). The entry was enabled
    /// on its own test, @fartouch included (rlvCanDeleteOrReturn for Take,
    /// Delete and Return), and what is sent is tested again
    /// (`World::rlva_allows_command`).
    pub fn select_for_action(&mut self, world: &mut World, s: &BuildSettings, idx: usize) -> bool {
        self.select_for_menu_near(world, s, idx, false, true)
    }

    /// The right-click menu closed: drop its selection unless the build
    /// tools took it over (LLSelectMgr::deselectUnused).
    pub fn release_menu_selection(&mut self, world: &World) {
        if std::mem::take(&mut self.menu_selection) && !self.open {
            self.deselect_all(world);
        }
    }

    pub fn add(&mut self, world: &World, unit: ObjKey) {
        if self.is_selected(&unit) {
            return;
        }
        // A unit comes in with all its faces: the picks its prims kept from
        // an earlier selection would narrow the texture edits unseen. The
        // callers that pick faces do it after adding.
        for (idx, _) in highlighted_of(world, &[unit], self.selection_linked) {
            if let Some(o) = world.objects.get(idx) {
                self.faces.remove(&o.key);
            }
        }
        self.selection.insert(0, unit);
        if let Some(id) = world
            .objects
            .index_of(&unit)
            .and_then(|i| world.objects.get(root_of(world, i)))
            .map(|o| o.full_id)
        {
            self.link_properties.remove(&id);
        }
        for (handle, ids) in self.wire_ids(world, &[unit], self.selection_linked) {
            self.send(BuildCmd::Select { handle, local_ids: ids });
        }
    }

    pub fn deselect(&mut self, world: &World, keys: &[ObjKey]) {
        for (handle, ids) in self.wire_ids(world, keys, self.selection_linked) {
            self.send(BuildCmd::Deselect { handle, local_ids: ids });
        }
        match keys {
            [] => {}
            [key] => self.selection.retain(|k| k != key),
            _ => {
                let removed: HashSet<_> = keys.iter().copied().collect();
                self.selection.retain(|k| !removed.contains(k));
            }
        }
    }

    /// A restriction takes these out of the selection: a drag of them stops
    /// with it, or it would go on moving what is no longer selected.
    pub fn drop_selected(&mut self, world: &World, keys: &[ObjKey]) {
        self.deselect(world, keys);
        self.manip.cancel();
    }

    pub fn deselect_all(&mut self, world: &World) {
        let keys = std::mem::take(&mut self.selection);
        for (handle, ids) in self.wire_ids(world, &keys, self.selection_linked) {
            self.send(BuildCmd::Deselect { handle, local_ids: ids });
        }
        self.manip.cancel();
    }

    /// "Edit linked" toggled: select the same objects the other way
    /// (demoteSelectionToIndividuals / promoteSelectionToRoot).
    pub fn set_edit_linked(&mut self, world: &mut World, s: &mut BuildSettings, on: bool) {
        if s.edit_linked == on {
            return;
        }
        let old: Vec<usize> = self.highlighted(world).into_iter().map(|(i, _)| i).collect();
        let faces = self.faces.clone();
        self.deselect_all(world);
        s.edit_linked = on;
        self.selection_linked = on;
        let mut seen = HashSet::new();
        for idx in old {
            if let Some(unit) = Self::unit_of(world, idx, on)
                && seen.insert(unit)
            {
                self.add(world, unit);
            }
        }
        self.faces = faces;
    }

    /// What a menu entry that works on the selection acts on, for a menu
    /// opened on object `idx`: every selected linkset when `idx` is one of
    /// them (derenderObject takes each root of the selection), else only
    /// `idx`'s own linkset.
    pub fn menu_roots(&self, world: &World, idx: usize) -> Vec<usize> {
        let roots = self.roots(world);
        let own = root_of(world, idx);
        if roots.contains(&own) { roots } else { vec![own] }
    }

    /// Selected roots (whole linksets), latest first.
    pub fn roots(&self, world: &World) -> Vec<usize> {
        let mut seen = crate::fast_hash::FastSet::default();
        self.selection
            .iter()
            .filter_map(|key| {
                let root = root_of(world, world.objects.index_of(key)?);
                seen.insert(root).then_some(root)
            })
            .collect()
    }

    /// Bounds of the selection, oriented like its primary object.
    pub fn bounds(&self, world: &World, now: Instant) -> Option<Bounds> {
        bounds_of(world, &self.selection, self.selection_linked, now)
    }

    pub fn hud_selected(&self, world: &World) -> bool {
        if self.rect.is_some()
            && let Some(space) = self.rect_space
        {
            return space == SelectType::Hud;
        }
        self.selection
            .first()
            .and_then(|key| world.objects.index_of(key))
            .and_then(|idx| crate::scene::Scene::object_transform(world, idx, Instant::now(), 0))
            .is_some_and(|(_, _, hud)| hud)
    }

    /// A rectangle started on an object in a different selection space.
    fn rect_crosses_spaces(&self, world: &World) -> bool {
        !self.selection.is_empty() && self.rect_space.is_some_and(|space| space != self.select_type(world))
    }

    /// LLSelectMgr::updateSelectionCenter / resetAgentHUDZoom
    /// (indra/newview/llselectmgr.cpp): leaving HUD editing restores 100%.
    /// Track the transition so World > HUDs zoom still works outside editing.
    pub fn sync_hud_zoom(&mut self, world: &mut World) {
        // A rectangle can be drawn in the other space while Ctrl keeps
        // the original selection. Only its release can end that HUD edit.
        if self.rect.is_some() && self.rect_crosses_spaces(world) {
            return;
        }
        let editing = self.open && self.hud_selected(world);
        if self.hud_editing && !editing {
            world.hud_zoom = 1.0;
        }
        self.hud_editing = editing;
    }

    /// The space of the selection (LLObjectSelection::getSelectType).
    pub fn select_type(&self, world: &World) -> SelectType {
        self.selection
            .first()
            .and_then(|key| world.objects.index_of(key))
            .map_or(SelectType::World, |idx| select_type(world, idx))
    }

    /// Something we wear is selected, on the body or in the HUD
    /// (LLObjectSelection::isAttachment): it cannot be deleted, taken,
    /// copied, linked or sold, and has no land impact.
    pub fn attachment_selected(&self, world: &World) -> bool {
        self.select_type(world) != SelectType::World
    }

    /// LLSelectMgr::selectDuplicate when !canDuplicate: the
    /// NoCopyPermsNoObject notice, naming the first selected root as its
    /// properties gave it (LLSelectNode::mName). Before they come the
    /// reference viewers name it ''; Aurora leaves the name out.
    fn copy_refused_notice(&self, world: &mut World, key: ObjKey) {
        let name = world
            .objects
            .index_of(&key)
            .and_then(|idx| world.objects.get(idx))
            .and_then(|o| self.props.get(&o.full_id))
            .map(|p| p.name.clone())
            .filter(|name| !name.trim().is_empty());
        let text: String = match name {
            Some(name) => aurora_i18n::tr!("build-copy-no-permission", name = name),
            None => aurora_i18n::tr!("build-copy-no-permission-unnamed").into(),
        };
        // a "notify" notification in the reference viewers: one toast,
        // shown whatever the chat's settings, kept in the Notifications
        // window; no nearby chat line (it would toast a second time)
        world.notifications.push(
            crate::world::notifications::Kind::Alert,
            aurora_i18n::tr!("common-build"),
            text,
            crate::world::notifications::Data::None,
        );
    }

    /// The selected roots a copy can be made of (LLSelectMgr::canDuplicate).
    pub fn copyable_roots(&self, world: &World) -> Vec<usize> {
        if self.attachment_selected(world) {
            return Vec::new();
        }
        self.roots(world).into_iter().filter(|&r| copyable_object(world, r)).collect()
    }

    /// LLSelectMgr::enableUnlinkObjects: a selected prim we may modify,
    /// outside attachments, and under @unsit no linkset the agent sits on.
    pub fn can_unlink(&self, world: &World) -> bool {
        !self.attachment_selected(world)
            && self.highlighted(world).iter().any(|&(i, _)| self.can_modify(world, i))
            && self.roots(world).iter().all(|&r| world.rlva_can_unlink(r))
    }

    fn advance_link(&mut self, world: &mut World, now: Instant) {
        if let Some((members, started)) = &self.pending_link {
            if let Some(root) = members.first()
                && world.objects.remember_link_order(*root, &members[1..])
            {
                self.status = aurora_i18n::tr!("build-mod-objects-linked", value0 = format!("{}", members.len()));
                self.pending_link = None;
                self.costs_stale();
            } else if now.saturating_duration_since(*started) > Duration::from_secs(30) {
                self.pending_link = None;
                self.status = aurora_i18n::tr!("build-link-unconfirmed").into();
            }
        }
    }

    /// Objects that changed key without being removed (a border crossing
    /// gives an object the number of its new region): the selection and
    /// what is kept for it follow, as the Legacy Viewer's LLSelectMgr keeps
    /// the same LLViewerObject (LLViewerObjectList::processObjectUpdate,
    /// indra/newview/llviewerobjectlist.cpp). Nothing is sent: the Legacy
    /// Viewer does not select the object again in its new region.
    fn follow_rekeyed(&mut self, world: &World, pairs: &[(ObjKey, ObjKey)]) {
        if pairs.is_empty() {
            return;
        }
        rekey_all(&mut self.selection, pairs);
        // a stale key could already stand for the new one
        let mut seen = HashSet::new();
        self.selection.retain(|k| seen.insert(*k));
        rekey_map(&mut self.faces, pairs);
        rekey_all(&mut self.grid_objects, pairs);
        if let Some((key, _)) = &mut self.point_pick {
            *key = rekeyed(*key, pairs);
        }
        if let Some(Some(key)) = &mut self.press {
            *key = rekeyed(*key, pairs);
        }
        if let Some(pending) = &mut self.pending_unlink {
            rekey_all(&mut pending.prims, pairs);
            rekey_all(&mut pending.waiting, pairs);
        }
        // the stretch steps and the last sent packet follow their objects
        for stack in [&mut self.stretch_stack, &mut self.stretch_redo] {
            for step in stack {
                match step {
                    StretchStep::Stretch { prims, sent } => {
                        rekey_all(prims, pairs);
                        for s in sent {
                            rekey_sent(s, pairs);
                        }
                    }
                    StretchStep::Later { prims, sent, times } => {
                        rekey_all(prims, pairs);
                        for s in sent {
                            rekey_sent(s, pairs);
                        }
                        for (k, _) in times {
                            *k = rekeyed(*k, pairs);
                        }
                    }
                }
            }
        }
        for s in &mut self.stretch_sent {
            rekey_sent(s, pairs);
        }
        self.manip.follow_rekeyed(world, pairs);
        if let Some(g) = &mut self.grab.state {
            g.follow_rekeyed(pairs);
        }
        self.ui.follow_rekeyed(pairs);
    }

    /// Prims of an unlink join the selection as the simulator makes them
    /// roots, after the selected former root (PendingUnlink).
    fn advance_unlink(&mut self, world: &World, now: Instant) {
        let Some(mut pending) = self.pending_unlink.take() else {
            return;
        };
        // a selection changed in the meantime is the user's: leave it alone
        if self.selection_linked || !pending.prims.iter().any(|k| self.is_selected(k)) {
            return;
        }
        let mut joined = Vec::new();
        pending.waiting.retain(|key| match world.objects.index_of(key) {
            None => false,
            Some(i) if root_of(world, i) != i => true,
            Some(_) => {
                joined.push(*key);
                false
            }
        });
        for key in &joined {
            if !self.is_selected(key) {
                self.selection.push(*key);
            }
        }
        // ObjectSelect brings the new roots' properties to the edit floater
        for (handle, ids) in self.wire_ids(world, &joined, false) {
            self.send(BuildCmd::Select { handle, local_ids: ids });
        }
        if !pending.waiting.is_empty() && now.saturating_duration_since(pending.started) < Duration::from_secs(30) {
            self.pending_unlink = Some(pending);
        }
    }

    /// Forget objects that are gone; drop a selection left far behind
    /// (LLSelectMgr::deselectAllIfTooFar).
    fn prune(&mut self, world: &World, s: &BuildSettings, now: Instant) {
        self.advance_unlink(world, now);
        // Parent changes are authoritative only after simulator object updates.
        // Former roots become one whole-object selection after a successful link.
        if !self.selection_linked
            && self
                .selection
                .iter()
                .any(|key| world.objects.index_of(key).is_some_and(|i| root_of(world, i) != i))
        {
            let roots = self.roots(world);
            self.selection = roots.into_iter().filter_map(|i| world.objects.get(i).map(|o| o.key)).collect();
        }
        self.selection.retain(|k| world.objects.index_of(k).is_some());
        if !self.selection.is_empty()
            && !self.attachment_selected(world)
            && !self.manip.dragging()
            // deselectAllIfTooFar: in the tools, @fartouch stands for the limit
            && let Some(max) = self.open.then(|| world.rlva_select_limit()).flatten().or(s.select_limit())
            && let Some(b) = self.bounds(world, now)
            && b.center.distance(world.agent.position) > max
        {
            self.deselect_all(world);
            self.status = aurora_i18n::tr!("build-mod-selection-too-far-away-deselected").into();
        }
    }

    // ---- actions on the selection

    fn group_by_region(&self, world: &World, idxs: &[usize]) -> HashMap<RegionHandle, Vec<u32>> {
        let mut m: HashMap<RegionHandle, Vec<u32>> = HashMap::new();
        for &i in idxs {
            if let Some(o) = world.objects.get(i) {
                m.entry(o.key.region).or_default().push(o.key.local_id);
            }
        }
        m
    }

    /// Take's folder: where the roots were rezzed from (`take_folder`), else
    /// the Objects folder; a copy always goes to Objects (handle_take_copy).
    fn take_destination(&self, world: &World, roots: &[usize], copy: bool) -> Uuid {
        let rezzed_from = (!copy)
            .then(|| {
                let folders = roots
                    .iter()
                    .filter_map(|&r| world.objects.get(r))
                    .map(|o| self.props.get(&o.full_id).map_or(Uuid::nil(), |p| p.folder_id));
                take_folder(&world.inventory, folders, Self::folder_of_type(world, 14))
            })
            .flatten();
        rezzed_from.unwrap_or_else(|| Self::folder_of_type(world, 6))
    }

    fn folder_of_type(world: &World, t: i32) -> Uuid {
        world
            .inventory
            .folders
            .values()
            .find(|f| !f.library && f.info.type_default == t)
            .map(|f| f.info.id)
            .unwrap_or_default()
    }

    /// The root "Save back to object contents" sends, and the object it was
    /// rezzed from (enable_save_into_task_inventory,
    /// indra/newview/llviewermenu.cpp): the first root node of the
    /// selection, the latest linkset selected, once its full properties
    /// name a source object, never an attachment. With "Edit linked parts"
    /// the prims are individual selections, which are no root nodes
    /// (LLObjectSelection::is_root): nothing.
    pub fn save_to_contents_target(&self, world: &World) -> Option<(usize, Uuid)> {
        if self.selection_linked {
            return None;
        }
        let root = root_of(world, world.objects.index_of(self.selection.first()?)?);
        let object = world.objects.get(root)?;
        if object.parent_id != 0 {
            return None;
        }
        let from = self.props.get(&object.full_id).filter(|p| p.full)?.from_task_id;
        (!from.is_nil()).then_some((root, from))
    }

    /// Build › Save back to object contents (LLToolsSaveToObjectInventory,
    /// save_object_back_to_contents and derez_objects): a copy of the
    /// target root alone goes into the contents of the object it was
    /// rezzed from, in one DeRezObject (DRD_SAVE_INTO_TASK_INVENTORY) with
    /// the active group. Like the Legacy Viewer, the other selected roots
    /// stay out, no permission is asked here (the simulator decides) and
    /// the selection stays.
    ///
    /// Unlike the Legacy Viewer, which says nothing, a notice in the nearby
    /// chat names the object being saved (the simulator sends no reply to
    /// a save), and the source object's Contents list is read again.
    pub fn save_to_contents(&mut self, world: &mut World) {
        let Some((root, from)) = self.save_to_contents_target(world) else {
            return;
        };
        let Some(object) = world.objects.get(root) else {
            return;
        };
        let (handle, local_id) = (object.key.region, object.key.local_id);
        let name = self
            .props
            .get(&object.full_id)
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| aurora_i18n::tr!("common-object").to_string());
        self.send(BuildCmd::DeRez {
            handle,
            local_ids: vec![local_id],
            destination: derez::SAVE_INTO_TASK_INVENTORY,
            destination_id: from,
            group_id: world.groups.active,
        });
        world.ui_sounds.push(crate::ui_sound::UiSound::ObjectRezOut);
        world.system_notice(
            aurora_i18n::tr!("ui-bars-save-to-object-contents-sent", name = name),
            crate::world::notice_topics::Topic::Items,
        );
        self.contents_changed(from);
    }

    /// Whether the Delete key does anything: objects selected, none of them
    /// worn, and at least one that is ours, modifiable or no one's (the
    /// Second Life viewer's, Firestorm's and Alchemy's
    /// LLSelectMgr::canDoDelete, which greys Delete out otherwise). None may
    /// be one that RLVa keeps from it (rlvCanDeleteOrReturn,
    /// indra/newview/rlvcommon.cpp, there too in Firestorm and Alchemy).
    /// Unlike canDoDelete, it does not ask for every face to be selected, nor
    /// leave out the navmesh objects of other regions (isPermanentEnforced).
    pub fn can_delete(&self, world: &World) -> bool {
        let roots = self.roots(world);
        !self.attachment_selected(world)
            && roots
                .iter()
                .filter_map(|&r| world.objects.get(r))
                .any(|o| crate::ui::context::deletable(o.update_flags))
            && roots.iter().all(|&r| world.rlva_can_delete_or_return(r))
    }

    /// The Delete key: LLSelectMgr::selectDelete (indra/newview/
    /// llselectmgr.cpp) asks the same question in the Second Life viewer,
    /// Firestorm and Alchemy when a selected object is locked, not copyable
    /// or not ours, else deletes at once. The rights are each root's: a
    /// child prim answers with its root's (LLViewerObject::permMove,
    /// permCopy and permYouOwner, indra/newview/llviewerobject.cpp).
    /// Returns the question; the selection stays while it is open.
    pub fn request_delete(&mut self, world: &mut World) -> Option<PendingDelete> {
        if !self.can_delete(world) {
            return None;
        }
        let roots = self.roots(world);
        let pending = Self::pending_delete(world, &roots);
        if pending.is_none() {
            self.delete(world);
        }
        pending
    }

    fn pending_delete(world: &World, roots: &[usize]) -> Option<PendingDelete> {
        let objects = || roots.iter().filter_map(|&r| world.objects.get(r));
        let warning = crate::ui::context::DeleteWarning::from_flags(objects().map(|o| o.update_flags))?;
        Some(PendingDelete {
            roots: objects().map(|o| o.full_id).collect(),
            warning,
        })
    }

    /// LLSelectMgr::confirmDelete (indra/newview/llselectmgr.cpp), once the
    /// user said yes. Like there, what left the selection meanwhile is not
    /// deleted; unlike there, neither is what the question was not about:
    /// what joined the selection, or objects that now need a warning it did
    /// not give, which are asked about again (the returned question).
    pub fn confirm_delete(&mut self, world: &mut World, pending: &PendingDelete) -> Option<PendingDelete> {
        if !self.can_delete(world) {
            return None;
        }
        let asked: HashSet<Uuid> = pending.roots.iter().copied().collect();
        let mut roots = self.roots(world);
        roots.retain(|&r| world.objects.get(r).is_some_and(|o| asked.contains(&o.full_id)));
        if roots.is_empty() {
            return None;
        }
        if let Some(now) = Self::pending_delete(world, &roots)
            && !pending.warning.covers(now.warning)
        {
            return Some(now);
        }
        let deleted: HashSet<usize> = roots.iter().copied().collect();
        let units: Vec<ObjKey> = self
            .selection
            .iter()
            .copied()
            .filter(|key| world.objects.index_of(key).is_some_and(|i| deleted.contains(&root_of(world, i))))
            .collect();
        self.send_delete(world, &roots);
        self.drop_selected(world, &units);
        None
    }

    /// Delete (to the trash), already confirmed when it has to be: roots
    /// only (LLSelectMgr::confirmDelete).
    /// The active group goes in DeRezObject, like LLSelectMgr::packDeRezHeader
    /// (indra/newview/llselectmgr.cpp), regardless of the parcel group.
    pub fn delete(&mut self, world: &mut World) {
        let roots = self.roots(world);
        if self.attachment_selected(world) || roots.is_empty() {
            return;
        }
        self.send_delete(world, &roots);
        self.deselect_all(world);
    }

    fn send_delete(&mut self, world: &mut World, roots: &[usize]) {
        let trash = Self::folder_of_type(world, 14);
        let own = world.agent_id;
        let not_owned = roots
            .iter()
            .filter(|&&i| {
                world.objects.get(i).is_some_and(|o| {
                    let owner = self.props.get(&o.full_id).map_or(o.owner_id, |p| p.owner_id);
                    o.update_flags & crate::ui::context::flags::OBJECT_YOU_OWNER == 0 && !owner.is_nil() && owner != own
                })
            })
            .count();
        for (handle, ids) in self.group_by_region(world, roots) {
            self.send(BuildCmd::DeRez {
                handle,
                local_ids: ids,
                destination: derez::TRASH,
                destination_id: trash,
                group_id: world.groups.active,
            });
        }
        // LLSelectMgr::confirmDelete
        world.ui_sounds.push(crate::ui_sound::UiSound::ObjectDelete);
        self.status = if not_owned > 0 {
            aurora_i18n::tr!(
                "build-mod-deletion-requested-object-s-owned-by-others-likely-to",
                not_owned = format!("{}", not_owned)
            )
        } else {
            String::new()
        };
    }

    fn take_seat(world: &World) -> Option<usize> {
        world
            .objects
            .index_of_uuid(&world.agent_id)
            .and_then(|a| world.objects.get(a))
            .and_then(|a| world.objects.parent_of(a))
            .map(|i| root_of(world, i))
    }

    // None is a candidate whose owner permissions have not arrived yet.
    fn take_root_permission(&self, world: &World, i: usize, seat: Option<usize>) -> Option<bool> {
        let Some(o) = world.objects.get(i) else {
            return Some(false);
        };
        let f = o.update_flags;
        if o.is_avatar()
            || o.is_attachment()
            || root_of(world, i) != i
            || select_type(world, i) != SelectType::World
            || linking::permanent(world, i)
            || !crate::ui::context::ObjectFacts::from_flags(f, 0, f, &[], seat == Some(i), false).take
            || !world.rlva_can_delete_or_return(i)
        {
            return Some(false);
        }
        crate::world::inventory::actions::object_take_transfer(
            f & crate::ui::context::flags::OBJECT_YOU_OWNER != 0,
            self.props.get(&o.full_id),
        )
    }

    fn take_saved_indices(world: &World, saved: &[(ObjKey, Uuid)]) -> Option<Vec<usize>> {
        saved
            .iter()
            .map(|(key, id)| {
                let i = world.objects.index_of(key)?;
                let o = world.objects.get(i)?;
                (o.full_id == *id && root_of(world, i) == i).then_some(i)
            })
            .collect()
    }

    fn take_saved_policy(world: &World, pending: &PendingTake, now: Instant) -> bool {
        !world.rlva.enabled()
            || Self::take_saved_indices(world, &pending.original_roots).is_some_and(|roots| {
                let near = pending.near.as_deref().and_then(|surface| surface.reachable_root(world, now));
                roots.into_iter().all(|r| {
                    let clicked_near = near.is_some() && world.objects.get(r).is_some_and(|o| Some(o.key) == near);
                    menu_selectable(world, r, clicked_near) && world.rlva_can_delete_or_return(r)
                })
            })
    }

    /// Resolve the saved selection before displaying the confirmation. A
    /// missing property reply is a wait, not a negative permission result.
    /// Once ready the eligible roots are immutable until the user's answer.
    pub fn advance_take(&mut self, world: &World, pending: &mut PendingTake, now: Instant) -> bool {
        let Some(started) = pending.waiting_since else {
            return true;
        };
        if world.main_region != pending.region {
            self.status = aurora_i18n::tr!("build-take-region-changed").into();
            return false;
        }
        let Some(roots) = Self::take_saved_indices(world, &pending.original_roots) else {
            self.status = aurora_i18n::tr!("build-take-objects-changed").into();
            return false;
        };
        if !Self::take_saved_policy(world, pending, now) {
            self.status = aurora_i18n::tr!("build-take-objects-changed").into();
            return false;
        }
        let seat = Self::take_seat(world);
        let mut eligible = Vec::new();
        let mut eligible_indices = Vec::new();
        let mut waiting = false;
        for (&r, saved) in roots.iter().zip(&pending.original_roots) {
            match self.take_root_permission(world, r, seat) {
                Some(true) => {
                    if !world.objects.get(r).is_some_and(|o| pending.warning.covers(o.update_flags)) {
                        self.status = aurora_i18n::tr!("build-take-objects-changed").into();
                        return false;
                    }
                    eligible.push(*saved);
                    eligible_indices.push(r);
                }
                Some(false) => {}
                None => waiting = true,
            }
        }
        if waiting {
            if now.saturating_duration_since(started) >= Duration::from_secs(30) {
                self.status = aurora_i18n::tr!("build-take-properties-unavailable").into();
                return false;
            }
            self.status = aurora_i18n::tr!("build-ui-general-waiting-for-simulator-properties").into();
            return true;
        }
        if eligible.is_empty() {
            self.status = aurora_i18n::tr!("build-take-no-permitted-objects").into();
            return false;
        }
        // The properties have arrived. Only roots that will actually be
        // taken determine the destination; freeze it with those roots.
        pending.destination = self.take_destination(world, &eligible_indices, false);
        pending.roots = eligible;
        pending.waiting_since = None;
        self.status.clear();
        true
    }

    /// handle_take: Take (including separate items) asks about locked or
    /// non-owned roots. Take Copy never asks. No DeRez is queued until OK.
    pub fn request_take(&mut self, world: &mut World, copy: bool, separate: bool, near: Option<TakeNearSurface>) -> Option<PendingTake> {
        if !copy && !self.attachment_selected(world) {
            let roots = self.roots(world);
            if !roots.is_empty() && self.group_by_region(world, &roots).len() == 1 {
                let objects: Vec<_> = roots.iter().filter_map(|&r| world.objects.get(r)).collect();
                if let Some(warning) = crate::ui::context::TakeWarning::from_flags(objects.iter().map(|o| o.update_flags)) {
                    let now = Instant::now();
                    let mut pending = PendingTake {
                        roots: Vec::new(),
                        original_roots: objects.iter().map(|o| (o.key, o.full_id)).collect(),
                        region: world.main_region,
                        destination: self.take_destination(world, &roots, false),
                        separate,
                        waiting_since: Some(now),
                        near: near.map(Box::new),
                        warning,
                    };
                    if !self.advance_take(world, &mut pending, now) {
                        return None;
                    }
                    if pending.waiting_for_properties() {
                        let seat = Self::take_seat(world);
                        for &r in &roots {
                            if self.take_root_permission(world, r, seat).is_none()
                                && let Some(o) = world.objects.get(r)
                            {
                                let commands = self.prim_properties_query(world, o.key);
                                self.out.extend(commands);
                            }
                        }
                    }
                    return Some(pending);
                }
            }
        }
        if separate {
            self.take_separate(world, copy);
        } else {
            self.take(world, copy);
        }
        None
    }

    /// confirm_take / confirm_take_separate. Do not redirect a delayed
    /// answer to a new selection, a reused local ID or a changed region.
    /// Revalidate all initially eligible roots; none of the excluded roots
    /// can be added, even if its permissions change while the question is open.
    pub fn confirm_take(&mut self, world: &mut World, pending: PendingTake) {
        if world.main_region != pending.region {
            self.status = aurora_i18n::tr!("build-take-region-changed").into();
            return;
        }
        if pending.waiting_for_properties() {
            self.status = aurora_i18n::tr!("build-take-properties-unavailable").into();
            return;
        }
        if !Self::take_saved_policy(world, &pending, Instant::now()) {
            self.status = aurora_i18n::tr!("build-take-objects-changed").into();
            return;
        }
        let seat = Self::take_seat(world);
        let Some(roots) = pending
            .roots
            .iter()
            .map(|(key, id)| {
                let i = world.objects.index_of(key)?;
                let o = world.objects.get(i)?;
                (o.full_id == *id && self.take_root_permission(world, i, seat) == Some(true) && pending.warning.covers(o.update_flags))
                    .then_some(i)
            })
            .collect::<Option<Vec<_>>>()
        else {
            self.status = aurora_i18n::tr!("build-take-objects-changed").into();
            return;
        };
        // The destination was frozen with the eligible roots before the
        // question. Do not send into a folder that became unavailable,
        // trashed or a library folder.
        if !pending.destination.is_nil()
            && take_folder(&world.inventory, [pending.destination], Self::folder_of_type(world, 14)) != Some(pending.destination)
        {
            self.status = aurora_i18n::tr!("build-take-folder-changed").into();
            return;
        }
        // Compare with the original whole selection, not the allowed subset.
        // Clearing the unchanged selection must not clear a different one.
        let deselect = self
            .roots(world)
            .into_iter()
            .filter_map(|r| world.objects.get(r).map(|o| (o.key, o.full_id)))
            .eq(pending.original_roots.iter().copied());
        self.send_take(world, &roots, false, pending.separate, pending.destination);
        self.status.clear();
        if deselect {
            self.deselect_all(world);
        }
    }

    /// Take into the folder the objects were rezzed from (handle_take), take
    /// a copy into the Objects folder (handle_take_copy; derez_objects).
    /// DeRezObject uses the active group (indra/newview/llviewermenu.cpp).
    pub fn take(&mut self, world: &mut World, copy: bool) {
        self.take_selection(world, copy, false);
    }

    /// One DeRezObject per root (derez_objects_separate).
    pub fn take_separate(&mut self, world: &mut World, copy: bool) {
        self.take_selection(world, copy, true);
    }

    fn take_selection(&mut self, world: &mut World, copy: bool, separate: bool) {
        if self.attachment_selected(world) {
            return;
        }
        let roots = self.roots(world);
        if roots.is_empty() {
            return;
        }
        if self.group_by_region(world, &roots).len() > 1 {
            self.status = aurora_i18n::tr!("build-mod-cannot-take-objects-from-multiple-regions-at-once").into();
            return;
        }
        let objects = self.take_destination(world, &roots, copy);
        self.send_take(world, &roots, copy, separate, objects);
        if !copy {
            self.deselect_all(world);
        }
    }

    fn send_take(&mut self, world: &mut World, roots: &[usize], copy: bool, separate: bool, objects: Uuid) {
        let destination = if copy {
            derez::ACQUIRE_TO_AGENT_INVENTORY
        } else {
            derez::TAKE_INTO_AGENT_INVENTORY
        };
        if separate {
            for &r in roots {
                if let Some(o) = world.objects.get(r) {
                    self.send(BuildCmd::DeRez {
                        handle: o.key.region,
                        local_ids: vec![o.key.local_id],
                        destination,
                        destination_id: objects,
                        group_id: world.groups.active,
                    });
                    world.ui_sounds.push(crate::ui_sound::UiSound::ObjectRezOut);
                }
            }
        } else {
            for (handle, local_ids) in self.group_by_region(world, roots) {
                self.send(BuildCmd::DeRez {
                    handle,
                    local_ids,
                    destination,
                    destination_id: objects,
                    group_id: world.groups.active,
                });
            }
            world.ui_sounds.push(crate::ui_sound::UiSound::ObjectRezOut);
        }
    }

    /// Ctrl+D: copies 0.5 m away, selected (LLSelectMgr::duplicate).
    /// Group selection follows packDuplicateHeader (indra/newview/llselectmgr.cpp).
    pub fn duplicate(&mut self, world: &mut World, s: &BuildSettings, offset: Vec3, select_copy: bool) {
        if self.attachment_selected(world) || self.roots(world).is_empty() {
            return;
        }
        let roots = self.copyable_roots(world);
        if roots.is_empty() {
            self.status = aurora_i18n::tr!("build-mod-no-copyable-object").into();
            return;
        }
        if select_copy {
            self.expect_created(world);
            self.deselect_all(world);
            self.expect_copies(world, roots.len());
        }
        let flags = if select_copy { FLAGS_CREATE_SELECTED } else { 0 };
        for (handle, ids) in self.group_by_region(world, &roots) {
            world.objects.expect_local_duplicates(handle, &ids, offset, select_copy, None);
            self.send(BuildCmd::Duplicate {
                handle,
                local_ids: ids,
                offset,
                flags,
                group_id: world.group_for_rez(s.rez_under_land_group),
            });
        }
    }

    /// Ctrl+Shift+L: every selected prim (SEND_INDIVIDUALS).
    pub fn unlink(&mut self, world: &mut World) {
        if self.attachment_selected(world) || !self.roots(world).iter().all(|&r| world.rlva_can_unlink(r)) {
            return;
        }
        let prims: Vec<usize> = self
            .highlighted(world)
            .into_iter()
            .map(|(i, _)| i)
            .filter(|&i| self.can_modify(world, i))
            .collect();
        if prims.is_empty() {
            return;
        }
        for (handle, ids) in self.group_by_region(world, &prims) {
            self.send(BuildCmd::Delink { handle, local_ids: ids });
        }
        // with "Edit linked" the selection already holds each prim
        if !self.selection_linked {
            let keys: Vec<ObjKey> = highlighted_of(world, &self.selection, false)
                .into_iter()
                .filter_map(|(i, _)| world.objects.get(i).map(|o| o.key))
                .collect();
            self.pending_unlink = Some(PendingUnlink {
                waiting: keys.iter().copied().filter(|k| !self.is_selected(k)).collect(),
                prims: keys,
                started: Instant::now(),
            });
        }
        self.status = aurora_i18n::tr!("build-mod-object-unlinked").into();
        self.costs_stale();
    }

    /// What Undo / Redo would send: the selected roots, or the highlighted
    /// prims with Edit linked parts (SEND_ONLY_ROOTS / SEND_CHILDREN_FIRST),
    /// and the prims a one-axis linkset stretch changed beside them.
    fn undo_units(&self, world: &World) -> Vec<usize> {
        if self.selection_linked {
            self.highlighted(world).into_iter().map(|(i, _)| i).collect()
        } else {
            self.roots(world)
        }
    }

    /// LLSelectMgr::canUndo / canRedo: one selected object the rule allows
    /// enables the button.
    pub fn can_undo(&self, world: &World, redo: bool) -> bool {
        self.undo_units(world).into_iter().any(|i| undo_allowed(world, i, redo))
    }

    /// Ctrl+Z / Ctrl+Y: the simulator's undo history of the selected roots.
    /// Only the objects `undo_allowed` accepts are sent: stricter than
    /// LLSelectMgr::undo, which sends the whole selection once canUndo holds
    /// for one of them, so that another avatar's attachment is never sent.
    pub fn undo(&mut self, world: &World, redo: bool) {
        let units: Vec<usize> = self
            .undo_units(world)
            .into_iter()
            .filter(|&i| undo_allowed(world, i, redo))
            .collect();
        let mut by_region: HashMap<RegionHandle, Vec<Uuid>> = HashMap::new();
        for &i in &units {
            if let Some(o) = world.objects.get(i) {
                by_region.entry(o.key.region).or_default().push(o.full_id);
            }
        }
        // A linkset stretched on one axis has an undo step of its own on every
        // prim: the roots alone would leave the children stretched, and a child
        // turned 90 degrees cannot get its size back from the root's step.
        // Each stretch is a step; later edits sit on top: name the roots until
        // those are undone, then the children of that stretch again. History is
        // per linkset: each selected linkset advances its own newest step (with
        // Edit linked parts, each selected prim its own), and only the prims
        // that traversal undoes move between the two stacks: a step shared by
        // several linksets keeps the prims of the ones not selected.
        let stack = if redo { &self.stretch_redo } else { &self.stretch_stack };
        let mut matched: Vec<usize> = Vec::new();
        let mut affected: Vec<ObjKey> = Vec::new();
        for &i in &units {
            let Some(key) = world.objects.get(i).map(|o| o.key) else {
                continue;
            };
            // with Edit linked parts the prim itself is undone; otherwise the
            // roots undo every linkset they head
            let root_key = world.objects.get(root_of(world, i)).map(|o| o.key).unwrap_or(key);
            let mine = |k: &ObjKey| {
                if self.selection_linked {
                    *k == key
                } else {
                    *k == root_key
                        || world
                            .objects
                            .index_of(k)
                            .is_some_and(|idx| world.objects.get(root_of(world, idx)).is_some_and(|o| o.key == root_key))
                }
            };
            if let Some((index, step)) = stack
                .iter()
                .enumerate()
                .rev()
                .find(|(_, step)| step.touched_keys().iter().any(&mine))
            {
                if !matched.contains(&index) {
                    matched.push(index);
                }
                affected.extend(step.touched_keys().into_iter().filter(|k| mine(k)));
            }
        }
        for key in &affected {
            let Some(idx) = world.objects.index_of(key) else {
                continue;
            };
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            let ids = by_region.entry(o.key.region).or_default();
            if !ids.contains(&o.full_id) {
                ids.push(o.full_id);
            }
        }
        if by_region.is_empty() {
            return;
        }
        if !matched.is_empty() {
            matched.sort_unstable();
            let (from, to) = if redo {
                (&mut self.stretch_redo, &mut self.stretch_stack)
            } else {
                (&mut self.stretch_stack, &mut self.stretch_redo)
            };
            let mut advanced: Vec<StretchStep> = Vec::new();
            for &index in matched.iter().rev() {
                let step = from.remove(index);
                let (taken, left) = split_stretch_step(step, &affected);
                if let Some(left) = left {
                    from.insert(index, left);
                }
                if let Some(taken) = taken {
                    advanced.push(taken);
                }
            }
            advanced.reverse();
            // What the last send was: undo restores the placement before that
            // step, so nothing restates it; redo restores the step's own
            // placement, which the Object tab may restate as its drag ends.
            self.stretch_sent = if redo {
                advanced.iter().flat_map(|s| s.sent().iter().cloned()).collect()
            } else {
                Vec::new()
            };
            for step in advanced {
                // Each linkset's part of a shared step is its own redo branch:
                // clearing the redo of one linkset must keep the other's.
                to.extend(split_step_by_linkset(step, world));
            }
        }
        // History traversal closes every edit: the simulator clears its edit
        // grouping on Undo and Redo, so a move after them must not merge into
        // a restored Later marker. The sent poses stay for restatement checks.
        if !affected.is_empty() {
            for stack in [&mut self.stretch_stack, &mut self.stretch_redo] {
                for step in stack {
                    if let StretchStep::Later { times, .. } = step {
                        times.retain(|(k, _)| !affected.contains(k));
                    }
                }
            }
        }
        for (handle, ids) in by_region {
            let group_id = world.groups.active;
            self.send(if redo {
                BuildCmd::Redo { handle, ids, group_id }
            } else {
                BuildCmd::Undo { handle, ids, group_id }
            });
        }
    }

    /// Inventory drops replace the selection (LLToolDragAndDrop::dropObject).
    /// Leave Create immediately so its preview cannot cover the rezzed object;
    /// keep-tool applies only to primitives placed with the Create tool.
    pub fn edit_inventory_rez(&mut self, world: &World) {
        self.set_tool(Tool::Edit);
        self.deselect_all(world);
        self.expect_created(world);
    }

    /// Remember the objects already flagged "create selected" so that only
    /// new ones get selected when they arrive.
    pub fn expect_created(&mut self, world: &World) {
        let flagged = world
            .objects
            .iter()
            .filter(|(_, o)| o.update_flags & FLAGS_CREATE_SELECTED != 0)
            .map(|(_, o)| o.full_id)
            .collect();
        self.pending_create = Some((Instant::now(), flagged));
    }

    fn pick_up_created(&mut self, world: &mut World, s: &BuildSettings) {
        let Some((at, known)) = &self.pending_create else {
            return;
        };
        if at.elapsed().as_secs_f32() > 15.0 {
            self.pending_create = None;
            return;
        }
        // FLAGS_CREATE_SELECTED is addressed to the creating client, as in
        // LLViewerObjectList::processObjectUpdate. OwnerID is absent from
        // ordinary updates until sound / particles or ObjectProperties arrive.
        let new: Vec<usize> = world
            .objects
            .iter()
            .filter(|(_, o)| o.parent_id == 0 && o.update_flags & FLAGS_CREATE_SELECTED != 0 && !known.contains(&o.full_id))
            .map(|(i, _)| i)
            .collect();
        if new.is_empty() {
            return;
        }
        if let Some((_, known)) = self.pending_create.as_mut() {
            for &i in &new {
                if let Some(o) = world.objects.get(i) {
                    known.insert(o.full_id);
                }
            }
        }
        self.selection_linked = s.edit_linked;
        for i in new {
            // the import window's preview anchor: its own, neither selected
            // nor a copy's reply (`awaited_anchor`)
            if self.awaited_anchor(world, i) {
                if let Some(o) = world.objects.get(i) {
                    self.copies_known.insert(o.full_id);
                }
                continue;
            }
            // a prim the Create tool asked for, else a copy or a rez
            if !self.apply_new_defaults(world, i, s, false) {
                self.copies_asked.pop_front();
            }
            if let Some(o) = world.objects.get(i) {
                self.copies_known.insert(o.full_id);
            }
            if let Some(unit) = Self::unit_of(world, i, false) {
                self.add(world, unit);
            }
        }
    }

    /// LLToolSelectRect::handleRectangleSelection (indra/newview/llglsandbox.cpp,
    /// originally LGPL 2.1): each prim, children included, whose drawn shape
    /// the dragged rectangle takes (in front of the camera, within the
    /// selection distance). A prim's box decides when it is wholly inside or
    /// outside; across an edge its vertices do, all of them with "Select by
    /// surrounding", one otherwise (LLViewerCamera::areVertsVisible). Outside
    /// linked editing a prim brings its linkset, as
    /// LLSelectMgr::updateSelectionSilhouette roots the rect selection.
    /// Without `scene` (tests) or geometry yet, a prim across the edge is
    /// taken only without "Select by surrounding".
    /// `deselect` is `LLToolSelectRect::handleMouseUp`'s `mask == MASK_CONTROL`
    /// (indra/newview/lltoolselectrect.cpp, originally LGPL 2.1), whose
    /// `deselectHighlightedObjects` takes the highlighted objects out of the
    /// selection: only the selected roots the highlighted set holds leave, as
    /// `highlightObjectOnly` applies the picking filters in both modes
    /// (indra/newview/llselectmgr.cpp).
    fn rect_select(&mut self, world: &mut World, s: &BuildSettings, scene: Option<&Scene>, a: (f32, f32), b: (f32, f32), deselect: bool) {
        // a press that left the slop, or a rectangle given whole
        if !(std::mem::take(&mut self.rect_walked) || rect_dragged(a, b, self.cam.ppp)) {
            return; // a click, handled by `mouse_up`
        }
        // LLToolSelectRect::handleRectangleSelection (llglsandbox.cpp): no
        // rectangle selects anything under @interact, a HUD's included
        if world.rlva_drops_picks() {
            return;
        }
        if self.rect_crosses_spaces(world) {
            // Ctrl kept the selection in its original space when the drag
            // started. If released before the button, start adding in the
            // rectangle's space. A subtraction there has nothing to remove.
            if deselect {
                return;
            }
            self.deselect_all(world);
        }
        // …and under @fartouch its distance stands for MaxSelectDistance,
        // whether "Limit select distance" is on or not, farther or nearer
        let limit = world.rlva_select_limit().or(s.select_limit());
        let rect = egui::Rect::from_two_pos(egui::pos2(a.0, a.1), egui::pos2(b.0, b.1));
        let now = Instant::now();
        self.selection_linked = s.edit_linked;
        let covered_unit = |idx| -> Option<ObjKey> {
            let o = world.objects.get(idx)?;
            if o.is_avatar() || (!s.select_probes && o.extra.reflection_probe.is_some()) {
                return None;
            }
            let (p, rot, hud) = Scene::object_transform(world, idx, now, 0)?;
            if hud != self.cam.hud.is_some() || (!hud && limit.is_some_and(|max| p.distance(world.agent.position) > max)) {
                return None;
            }
            // what avatars wear is left out of a rectangle drawn in the
            // world (LLToolSelectRect::handleRectangleSelection skips isAttachment)
            if !hud && select_type(world, idx) != SelectType::World {
                return None;
            }
            let drawn = scene
                .and_then(|scene| scene.drawn_geometry(world, idx, now))
                .filter(|(_, g)| g.pick_faces.iter().flatten().any(|f| !f.positions.is_empty()));
            let (model, min, max) = match &drawn {
                Some((model, g)) => (*model, g.min, g.max),
                None => {
                    let scale = world.visual_scale_at(idx, now);
                    (
                        glam::Mat4::from_scale_rotation_translation(scale, rot, p),
                        Vec3::splat(-0.5),
                        Vec3::splat(0.5),
                    )
                }
            };
            let taken = match self.cam.box_in_rect(model, min, max, rect) {
                RectCover::Inside => true,
                RectCover::Outside => false,
                RectCover::Across => drawn.as_ref().map_or(!s.select_surrounding, |(model, g)| {
                    let vertices = g.pick_faces.iter().flatten().flat_map(|f| &f.positions);
                    verts_in_rect(
                        vertices.map(|v| self.cam.in_rect(model.transform_point3(Vec3::from(*v)), rect)),
                        s.select_surrounding,
                    )
                }),
            };
            if !taken || !passes_rect_filters(world, s, idx) {
                return None;
            }
            Self::unit_of(world, idx, s.edit_linked)
        };
        if deselect {
            // LLToolSelectRect::handleRectangleSelection skips unselected
            // prims. A single covered part removes its selected linkset.
            let units: Vec<_> = self
                .selection
                .iter()
                .copied()
                .filter(|unit| {
                    let Some(idx) = world.objects.index_of(unit) else { return false };
                    if covered_unit(idx) == Some(*unit) {
                        return true;
                    }
                    !s.edit_linked
                        && !world.objects.children_of(unit).is_empty()
                        && family(world, idx).into_iter().skip(1).any(|part| covered_unit(part) == Some(*unit))
                })
                .collect();
            self.deselect(world, &units);
        } else {
            let mut seen = HashSet::new();
            let units: Vec<_> = world
                .objects
                .iter()
                .filter_map(|(idx, _)| covered_unit(idx))
                .filter(|unit| seen.insert(*unit))
                .take(1024)
                .collect();
            for u in units {
                self.add(world, u);
            }
        }
    }

    /// Shared full/family reply merge. A pinned single-object profile has
    /// no world selection to trim and only receives its own UUID's replies.
    pub(crate) fn merge_properties(&mut self, props: Vec<ObjectProps>) {
        for p in props {
            // the family reply has no creator: keep a full one we already have
            if !p.full && self.props.get(&p.object_id).is_some_and(|o| o.full) {
                continue;
            }
            if p.full {
                self.link_properties.insert(p.object_id);
            }
            self.props.insert(p.object_id, p);
        }
    }

    /// LLSelectMgr::processObjectPhysicsProperties
    /// (indra/newview/llselectmgr.cpp): the values of the prims of the region
    /// that answers; those of a prim gone meanwhile are dropped.
    pub fn on_physics_properties(&mut self, world: &World, region: RegionHandle, prims: Vec<(u32, aurora_net::build::PhysicsParams)>) {
        for (local_id, params) in prims {
            let key = ObjKey { region, local_id };
            if let Some(o) = world.objects.index_of(&key).and_then(|i| world.objects.get(i)) {
                self.physics.insert(o.full_id, params);
                self.physics_materials_known.insert(o.full_id);
            }
        }
    }

    pub fn on_properties(&mut self, world: &World, props: Vec<ObjectProps>, take_ids: impl IntoIterator<Item = Uuid>) {
        // Retain the active selection, pending Take and this reply when trimming the cache.
        // Clearing everything used to lose the first property replies of a
        // large OpenSim selection before the remaining replies could arrive.
        let trim = self.props.len().saturating_add(props.len()) > 4096;
        let keep: HashSet<_> = if trim {
            self.roots(world)
                .into_iter()
                .flat_map(|root| linking::members(world, root))
                .filter_map(|i| world.objects.get(i).map(|o| o.full_id))
                .chain(props.iter().map(|p| p.object_id))
                .chain(take_ids)
                .collect()
        } else {
            HashSet::new()
        };
        self.merge_properties(props);
        if trim {
            self.props.retain(|id, _| keep.contains(id));
            self.link_properties.retain(|id| self.props.contains_key(id));
            // (the physics of an object still there stay: a replacement under
            // way reads those of objects out of the selection, and a shape
            // chosen before a new answer would go with default materials)
            let held = |id: &Uuid| keep.contains(id) || world.objects.index_of_uuid(id).is_some();
            self.physics.retain(|id, _| held(id));
            self.physics_materials_known.retain(held);
        }
    }

    // ---- per frame

    /// Mouse, drags and land brush, once per frame (before the UI).
    pub fn update(&mut self, world: &mut World, s: &BuildSettings, scene: Option<&Scene>, cursor: (f32, f32), over_ui: bool, mods: Mods) {
        self.manip.restore_cancelled(world);
        let now = Instant::now();
        let dt = self
            .last_frame
            .map(|t| now.duration_since(t).as_secs_f32())
            .unwrap_or(0.016)
            .clamp(0.001, 0.25);
        self.last_frame = Some(now);
        self.follow_frame(world.main_origin());
        self.land.drop_unreachable(world);
        let rekeys = world.take_rekeyed();
        self.follow_rekeyed(world, &rekeys);
        self.update_replacement(world, now);
        self.advance_bulk_permissions(world, now);
        self.advance_deep_permissions(world, now);
        self.advance_link(world, now);
        self.update_material_preview(world, s);
        // "Place on surface" lives in the Edit tool of the open tools
        if !self.open || self.replacement_active() || self.tool != Tool::Edit {
            self.place.stop();
        }
        if !self.open || self.replacement_active() {
            self.settle_copies(world, s);
            self.sync_hud_zoom(world);
            return;
        }
        self.prune(world, s, now);
        self.pick_up_created(world, s);
        self.sync_hud_zoom(world);
        self.refresh_costs(world);
        // the reference grid follows its objects
        self.grid_objects.retain(|k| world.objects.index_of(k).is_some());
        self.manip.grid_ref = if self.grid_objects.is_empty() {
            None
        } else {
            bounds_of(world, &self.grid_objects, false, now)
        };
        match self.tool {
            Tool::Edit => {
                let mode = self.effective_mode(mods);
                if self.place.active {
                    self.place_hover(world, s, scene, cursor, over_ui);
                }
                if mode == EditMode::Align {
                    self.align_hover(world, cursor, mods.shift);
                }
                if mode.is_manip() {
                    let mut cmds = Vec::new();
                    self.manip.update(
                        world,
                        s,
                        &self.cam,
                        &self.selection,
                        self.selection_linked,
                        mode,
                        cursor,
                        over_ui,
                        mods,
                        now,
                        &mut cmds,
                        scene,
                    );
                    for c in cmds {
                        self.send(c);
                    }
                    if let Some(key) = self.manip.take_copy_refused() {
                        self.copy_refused_notice(world, key);
                    }
                    for idx in self.manip.take_te_dirty() {
                        self.send_te(world, idx);
                        self.send_stretch_materials(world, scene, idx, s.scale_stretch_textures);
                    }
                }
                self.drag_rect(world, cursor, mods);
            }
            Tool::Grab => self.grab_hover(world, cursor, mods),
            Tool::Land => {
                let mut cmds = Vec::new();
                self.land.update(world, s, &self.cam, cursor, over_ui, dt, &mut cmds);
                for c in cmds {
                    self.send(c);
                }
            }
            Tool::Create | Tool::Focus => self.drag_rect(world, cursor, mods),
        }
    }

    /// LLToolSelectRect::handleHover reads Shift and Ctrl when the cursor
    /// first leaves the slop. Only an additive rectangle changes spaces.
    fn drag_rect(&mut self, world: &World, cursor: (f32, f32), mods: Mods) {
        let ppp = self.cam.ppp;
        let Some(r) = self.rect.as_mut() else { return };
        r.1 = cursor;
        self.rect_walked |= rect_dragged(r.0, r.1, ppp);
        if self.rect_walked && self.press.take().is_some() {
            self.press_face = None;
            if (!mods.shift && !mods.ctrl) || (!rect_deselect(mods) && self.rect_crosses_spaces(world)) {
                self.deselect_all(world);
            }
        }
    }

    /// LLToolSelect::onMouseCaptureLost: the real button release will not
    /// arrive. Discard both a pending click and a rectangle in progress.
    pub fn drop_press(&mut self) {
        self.press = None;
        self.press_face = None;
        self.rect = None;
        self.rect_space = None;
        self.rect_walked = false;
    }

    /// Left press in the world while building. `hit` is the picked surface
    /// point, `target` the object there and `surface` its face under the
    /// cursor (scene picking). Returns whether it was used. The Focus tool
    /// is the app's (camera).
    #[allow(clippy::too_many_arguments)]
    pub fn mouse_down(
        &mut self,
        world: &mut World,
        s: &mut BuildSettings,
        hit: Option<Vec3>,
        target: Option<usize>,
        surface: Option<aurora_net::TouchSurface>,
        cursor: (f32, f32),
        mods: Mods,
    ) -> bool {
        if !self.open {
            return false;
        }
        if self.replacement.draft.as_ref().is_some_and(|d| d.picking) {
            self.pick_replacement(world, target);
            return true;
        }
        if self.replacement_active() {
            return true;
        }
        let now = Instant::now();
        self.point_pick = target.zip(hit).and_then(|(idx, point)| {
            let o = world.objects.get(idx)?;
            let (at, rot, _) = Scene::object_transform(world, idx, now, 0)?;
            Some((o.key, crate::world::lookat::local_offset(point, at, rot)))
        });
        // what a click may select; Create still places on any surface
        let pick = target.filter(|&idx| passes_select_filters(world, s, idx));
        match self.tool {
            Tool::Focus => false,
            Tool::Grab => {
                if let (Some(idx), Some(point)) = (target, hit) {
                    self.grab_down(world, idx, point, surface.unwrap_or_default(), cursor, mods);
                } else if !mods.shift {
                    self.deselect_all(world);
                }
                true
            }
            Tool::Edit if self.place.active => {
                self.place_click(world);
                true
            }
            Tool::Edit => {
                let double = std::mem::take(&mut self.double_press);
                let mode = self.effective_mode(mods);
                match mode {
                    EditMode::Face => {
                        let face = surface.and_then(|s| u8::try_from(s.face).ok());
                        self.face_click(world, pick, face, mods.shift);
                        true
                    }
                    EditMode::Align => {
                        if !self.align_apply(world) {
                            // QToolAlign::pickCallback: whole linksets
                            s.edit_linked = false;
                            self.click_select(world, s, pick, mods.shift);
                        }
                        true
                    }
                    _ => {
                        if self
                            .manip
                            .try_grab(world, s, &self.cam, &self.selection, self.selection_linked, mode, cursor, now)
                        {
                            return true;
                        }
                        if double && s.double_click_linked && !mods.shift && !mods.ctrl && pick.is_some() {
                            self.double_click_linked(world, s, pick);
                            return true;
                        }
                        // not on a handle: select, or drag a selection rectangle
                        // (LLToolCompTranslate -> LLToolSelectRect)
                        let extend = mods.shift || mods.ctrl;
                        self.press = Some(pick.and_then(|idx| world.objects.get(idx)).map(|o| o.key));
                        self.press_face = face_buttons::FaceClick::of(s, mods)
                            .zip(surface.and_then(|s| u8::try_from(s.face).ok()))
                            .map(|(click, face)| (face, click));
                        self.rect_space = pick.map(|idx| select_type(world, idx));
                        self.rect = Some((cursor, cursor, extend));
                        self.rect_walked = false;
                        true
                    }
                }
            }
            Tool::Create => {
                self.create_selects = mods.shift || mods.ctrl;
                if self.create_selects {
                    // Shift / Ctrl click selects instead (LLToolCompCreate)
                    self.click_select(world, s, pick, true);
                    return true;
                }
                // LLToolPlacer::placeObject: under @rez or @interact the
                // click does nothing, and plays no sound.
                if !world.rlva_can_rez(None) {
                    return true;
                }
                if s.copy_selection {
                    self.place_copy(world, s, hit, target, cursor);
                } else {
                    self.place(world, s, hit, target, cursor);
                }
                true
            }
            Tool::Land => {
                let mut cmds = Vec::new();
                let used = self.land.mouse_down(world, s, &self.cam, hit, target, cursor, &mut cmds);
                for c in cmds {
                    self.send(c);
                }
                if let Some(m) = self.land.take_message() {
                    world.system_message(m);
                }
                used
            }
        }
    }

    /// LLSelectMgr::updatePointAt / LLAgentCamera::setPointAt: selected
    /// world objects only; attachments and avatars never raise the arm.
    pub fn pointing_target(&self, world: &World, now: Instant) -> Option<crate::world::lookat::Target> {
        if !(self.open || self.menu_selection) || self.select_type(world) != SelectType::World {
            return None;
        }
        let picked = self.point_pick.and_then(|(key, offset)| {
            let idx = world.objects.index_of(&key)?;
            let selected = Self::unit_of(world, idx, self.selection_linked).is_some_and(|unit| self.is_selected(&unit));
            (selected || self.tool == Tool::Grab && self.grab.state.is_some()).then_some((idx, offset))
        });
        let (idx, offset) = picked.or_else(|| Some((world.objects.index_of(self.selection.first()?)?, glam::DVec3::ZERO)))?;
        let o = world.objects.get(idx)?;
        if o.is_avatar() || select_type(world, idx) != SelectType::World || Scene::object_transform(world, idx, now, 0)?.2 {
            return None;
        }
        Some(crate::world::lookat::Target {
            kind: if self.tool == Tool::Grab && self.grab.state.is_some() {
                crate::world::pointat::GRAB
            } else {
                crate::world::pointat::SELECT
            },
            object: Some(o.full_id),
            offset,
        })
    }

    /// Entering face selection from a whole linkset keeps all its selected
    /// prims and faces (LLToolFace::pickCallback): each prim becomes a
    /// selection unit of its own, so that its faces can be chosen apart.
    fn select_prims_individually(&mut self, world: &mut World) {
        if self.selection_linked {
            return;
        }
        let prims: Vec<_> = self
            .sel_prims(world)
            .into_iter()
            .filter_map(|i| Self::unit_of(world, i, true))
            .collect();
        // the faces picked outside "Select face" (face buttons, Ctrl+Shift
        // click) stay picked
        let kept: Vec<_> = prims.iter().filter_map(|k| self.faces.get(k).map(|f| (*k, f.clone()))).collect();
        self.deselect_all(world);
        self.faces.clear();
        self.selection_linked = true;
        for prim in prims {
            self.add(world, prim);
        }
        self.faces.extend(kept);
    }

    /// A double click on prim `pick` with BuildSettings::double_click_linked:
    /// "Edit linked parts" switched, and that prim selected alone when it
    /// comes on (the first press already selected its linkset).
    fn double_click_linked(&mut self, world: &mut World, s: &mut BuildSettings, pick: Option<usize>) {
        let on = !s.edit_linked;
        self.set_edit_linked(world, s, on);
        if on {
            self.click_select(world, s, pick, false);
        }
    }

    /// LLToolFace::pickCallback: a click selects that face of that prim
    /// alone; Shift adds it or takes it out.
    fn face_click(&mut self, world: &mut World, target: Option<usize>, face: Option<u8>, shift: bool) {
        let unit = target.and_then(|i| Self::unit_of(world, i, true));
        let (Some(unit), Some(face)) = (unit, face) else {
            if !shift {
                self.deselect_all(world);
                self.faces.clear();
            }
            return;
        };
        let Some(idx) = world.objects.index_of(&unit) else { return };
        if face as usize >= self.num_faces(world, idx) {
            return;
        }
        // LLSelectMgr keeps world, worn and HUD selections in separate spaces.
        if shift && !self.selection.is_empty() && self.select_type(world) != select_type(world, idx) {
            self.deselect_all(world);
            self.faces.clear();
        }
        if !shift {
            if !self.selection_linked || self.selection != vec![unit] {
                self.deselect_all(world);
                self.selection_linked = true;
                self.add(world, unit);
            }
            self.faces.clear();
            self.faces.insert(unit, vec![face]);
        } else {
            self.select_prims_individually(world);
            if !self.is_selected(&unit) {
                self.add(world, unit);
                self.faces.insert(unit, vec![face]);
            } else {
                let n = world.objects.index_of(&unit).map(|i| self.num_faces(world, i)).unwrap_or(1);
                let list = self.faces.entry(unit).or_insert_with(|| (0..n as u8).collect());
                if let Some(pos) = list.iter().position(|f| *f == face) {
                    list.remove(pos);
                    if list.is_empty() {
                        self.faces.remove(&unit);
                        self.deselect(world, &[unit]);
                    }
                } else {
                    list.push(face);
                }
            }
        }
        self.last_face = Some(face);
    }

    /// `scene` gives the selection rectangle the drawn vertices of the prims.
    /// The modifiers of the release decide, as LLToolSelectRect::handleMouseUp:
    /// `mods` is the mask of the mouse-up event.
    pub fn mouse_up(&mut self, world: &mut World, s: &BuildSettings, scene: Option<&Scene>, cursor: (f32, f32), mods: Mods) {
        // A fast drag can finish before a frame updates the rectangle or
        // even before the GPU resolves the original press.
        self.drag_rect(world, cursor, mods);
        self.create_selects = false;
        if let Some((a, b, extend)) = self.rect.take() {
            match self.press.take() {
                Some(pick) => {
                    let pick = pick.and_then(|key| world.objects.index_of(&key));
                    match (pick, self.press_face.take()) {
                        (Some(idx), Some((face, click))) => self.face_pick_click(world, s, idx, face, click),
                        _ => self.click_select(world, s, pick, extend),
                    }
                }
                None => self.rect_select(world, s, scene, a, b, rect_deselect(mods)),
            }
            self.rect_space = None;
        }
        let mut cmds = Vec::new();
        let stretch = self.manip.is_linkset_stretch();
        self.manip.release(world, s, self.selection_linked, &mut cmds);
        self.land.mouse_up();
        for c in cmds {
            self.send_release(c, stretch);
        }
        for idx in self.manip.take_te_dirty() {
            self.send_te(world, idx);
            self.send_stretch_materials(world, scene, idx, s.scale_stretch_textures);
        }
        self.grab_up();
    }

    /// The region under a point and its offset.
    pub(crate) fn region_at(world: &World, point: Vec3) -> Option<(RegionHandle, Vec3)> {
        world.regions.keys().find_map(|&h| {
            let off = world.region_offset(h)?;
            let r = world.regions.get(&h)?;
            let (lx, ly) = (point.x - off.x, point.y - off.y);
            (lx >= 0.0 && ly >= 0.0 && lx < r.heightmap.size_x as f32 && ly < r.heightmap.size_y as f32).then_some((h, off))
        })
    }

    /// The ray of LLToolPlacer::raycastForNewObjPos (region-local): from the
    /// camera to the land point, or through the object hit.
    #[allow(clippy::too_many_arguments)]
    fn placement_ray(
        &self,
        world: &World,
        s: &BuildSettings,
        point: Vec3,
        target: Option<usize>,
        cursor: (f32, f32),
        off: Vec3,
    ) -> (Vec3, Vec3, Uuid, bool) {
        // flora and avatars are not surfaces to build on
        let target = target.filter(|&i| world.objects.get(i).is_some_and(|o| !o.is_avatar() && !o.is_tree()));
        let (_, dir) = self.cam.ray(cursor.0, cursor.1);
        let ray_start = self.cam.eye - off + self.cam.at * (0.1 + 0.01);
        match target.and_then(|i| world.objects.get(i)) {
            Some(o) => {
                // Without the limit, the Legacy Viewer's 129 m ray stops short
                // of a surface seen from farther away: reach past the hit.
                let length = s
                    .select_limit()
                    .unwrap_or_else(|| UNLIMITED_PLACEMENT_RAY.max((point - off).distance(ray_start) + 1.0));
                (ray_start, ray_start + dir * length, o.full_id, false)
            }
            None => (ray_start, point - off, Uuid::nil(), true),
        }
    }

    /// The settings of an import preview's anchor: the new prims' material
    /// and look, but always the plain cube, the tool kept, never a copy of
    /// the selection, and the mesh's own size when it is known (a local mesh
    /// fills its prim: a cube of another shape would stretch it).
    pub fn anchor_settings(s: &BuildSettings, size: Option<Vec3>) -> BuildSettings {
        let mut out = BuildSettings {
            create_shape: 0,
            keep_tool: true,
            copy_selection: false,
            ..s.clone()
        };
        if let Some(size) = size.filter(|v| v.is_finite() && v.min_element() > 0.0) {
            out.new_prim_size = size.to_array();
        }
        out
    }

    /// The import window's "Preview" click (human design,
    /// 2026-12-04): a Create tool click with a plain cube
    /// (LLToolPlacer::placeObject), on the surface under the pointer, but
    /// with the build tools closed. The same limits as a Create click
    /// apply (RLVa's @rez, the selection distance, the region's refusal).
    /// Whether an ObjectAdd was sent.
    #[allow(clippy::too_many_arguments)]
    pub fn place_anchor(
        &mut self,
        world: &mut World,
        s: &BuildSettings,
        size: Option<Vec3>,
        hit: Option<Vec3>,
        target: Option<usize>,
        cursor: (f32, f32),
    ) -> bool {
        if !world.rlva_can_rez(None) {
            return false;
        }
        let before = self.out.len();
        self.place(world, &Self::anchor_settings(s, size), hit, target, cursor);
        let sent = self.out.len() > before;
        if sent {
            self.mark_anchor();
        }
        sent
    }

    /// Create tool click: ObjectAdd (LLToolPlacer::addObject).
    fn place(&mut self, world: &mut World, s: &BuildSettings, hit: Option<Vec3>, target: Option<usize>, cursor: (f32, f32)) {
        let Some(point) = hit else {
            return;
        };
        if s.select_limit().is_some_and(|max| point.distance(world.agent.position) > max) || !world.rlva_can_place_at(point) {
            self.status = aurora_i18n::tr!("build-mod-too-far-away-to-create-an-object-here").into();
            return;
        }
        let Some((handle, off)) = Self::region_at(world, point) else {
            return;
        };
        let (ray_start, ray_end, target_id, bypass) = self.placement_ray(world, s, point, target, cursor, off);
        let random = Uuid::new_v4().as_u128() as u32;
        let n = shapes::shapes().len();
        let plant = s.create_shape == n || s.create_shape == n + 1;
        let mut exact = None;
        let (pcode, shape, rotation, state, scale, flags) = if plant {
            // trees and grass: not created selected (LLToolPlacer)
            let tree = s.create_shape == n;
            let state = if tree {
                shapes::plant_species(&shapes::tree_species(), &s.last_tree, random)
            } else {
                shapes::plant_species(&shapes::grass_species(), &s.last_grass, random)
            };
            let scale = if tree {
                Vec3::from_array(s.new_prim_size)
            } else {
                // random grass patch: 10..30 × 10..30 × 1..3
                let r = |k: u32| ((random >> k) & 0xff) as f32 / 255.0;
                Vec3::new(10.0 + r(0) * 20.0, 10.0 + r(8) * 20.0, 1.0 + r(16) * 2.0)
            };
            let pcode = if tree {
                aurora_prim::params::LL_PCODE_LEGACY_TREE
            } else {
                aurora_prim::params::LL_PCODE_LEGACY_GRASS
            };
            (pcode, aurora_prim::RawShape::default(), glam::Quat::IDENTITY, state, scale, 0)
        } else {
            let Some((shape, rotation, own_size)) = s.create_volume() else {
                return;
            };
            let scale = world.prim_limits().clamp3(own_size.unwrap_or(Vec3::from_array(s.new_prim_size)));
            let hit = self
                .creation_hit
                .take()
                .filter(|hit| hit.point.abs_diff_eq(point, 1e-3))
                .unwrap_or(CreationHit {
                    point,
                    normal: Vec3::Z,
                    prim: None,
                });
            let (center, rotation) = s.creation_pose(rotation, scale, hit);
            if s.create_aligns || (hit.prim.is_some() && (s.create_centers || s.create_rotates)) {
                exact = Some((handle, center - off, rotation));
            }
            (
                aurora_prim::params::LL_PCODE_VOLUME,
                shape,
                rotation,
                0,
                scale,
                FLAGS_CREATE_SELECTED,
            )
        };
        let p = aurora_net::build::NewPrim {
            handle,
            group_id: world.group_for_rez(s.rez_under_land_group),
            pcode,
            material: s.new_prim_material,
            add_flags: flags,
            shape,
            ray_start,
            ray_end,
            ray_target: target_id,
            ray_end_is_intersection: false,
            bypass_raycast: bypass,
            scale,
            rotation,
            state,
        };
        self.deselect_all(world);
        self.send(BuildCmd::Add(Box::new(p)));
        if !plant {
            self.expect_created(world);
            // (trees and grass are not created selected: no look of their own)
            self.expect_new_defaults(exact);
            self.note_placed(scale, point);
        }
        // LLToolPlacer::addObject
        world.ui_sounds.push(crate::ui_sound::UiSound::ObjectCreate);
        if !s.keep_tool {
            self.set_tool(Tool::Edit);
            self.edit_mode = EditMode::Move;
        }
    }

    /// The Create window's picker: the shape of the prim `idx` clicked
    /// becomes a shape of its own, chosen (Aurora's own, human request
    /// 2026-11-24). The Legacy Viewer's rule for copying a prim's shape,
    /// LLPanelObject::onCopyParams and its button's state in
    /// LLPanelObject::getState: a prim we may modify, not a mesh. Stricter:
    /// no sculpted prim either (ObjectAdd carries no sculpt map), and not
    /// while RLVa forbids editing it (RlvActions::canEdit). False when
    /// refused, with the reason in `status`.
    pub fn capture_shape(&mut self, world: &World, s: &mut BuildSettings, idx: usize) -> bool {
        let Some(o) = world.objects.get(idx) else { return false };
        let refused = if o.pcode != aurora_prim::params::LL_PCODE_VOLUME {
            Some(aurora_i18n::tr!("build-capture-shape-not-a-prim"))
        } else if o.volume.sculpt.is_some() {
            Some(aurora_i18n::tr!("build-capture-shape-mesh-or-sculpt"))
        } else if !self.can_modify(world, idx) || !world.rlva_can_edit(idx) {
            Some(aurora_i18n::tr!("build-capture-shape-no-modify"))
        } else {
            None
        };
        if let Some(reason) = refused {
            self.status = reason.into();
            return false;
        }
        let mut volume = o.volume;
        // a flexible prim's path is a line once rezzed without its flexible
        // parameters (LLPanelObject::onPasteParams' rule)
        if volume.path.curve_type == aurora_prim::params::LL_PCODE_PATH_FLEXIBLE {
            volume.path.curve_type = aurora_prim::params::LL_PCODE_PATH_LINE;
        }
        let captured = shapes::CapturedShape {
            shape: volume.to_raw(),
            scale: o.scale.to_array(),
        };
        let k = match s.captured_shapes.iter().position(|c| *c == captured) {
            Some(k) => k,
            None if s.captured_shapes.len() >= shapes::MAX_CAPTURED => {
                self.status = aurora_i18n::tr!("build-capture-shape-full").into();
                return false;
            }
            None => {
                s.captured_shapes.push(captured);
                s.captured_shapes.len() - 1
            }
        };
        s.create_shape = shapes::shapes().len() + 2 + k;
        s.copy_selection = false;
        true
    }

    /// "Copy selection": ObjectDuplicateOnRay of the selected roots
    /// where the ray hits (LLToolPlacer::addDuplicate).
    fn place_copy(&mut self, world: &mut World, s: &BuildSettings, hit: Option<Vec3>, target: Option<usize>, cursor: (f32, f32)) {
        let Some(point) = hit else { return };
        if self.roots(world).is_empty() {
            self.status = aurora_i18n::tr!("build-mod-select-the-objects-to-copy-first").into();
            return;
        }
        let roots = self.copyable_roots(world);
        if roots.is_empty() {
            self.status = aurora_i18n::tr!("build-mod-no-copyable-object").into();
            return;
        }
        // raycastForNewObjPos refuses the duplicate's surface too
        if s.select_limit().is_some_and(|max| point.distance(world.agent.position) > max) || !world.rlva_can_place_at(point) {
            self.status = aurora_i18n::tr!("build-mod-too-far-away-to-create-an-object-here").into();
            return;
        }
        let Some((_, off)) = Self::region_at(world, point) else { return };
        let (ray_start, ray_end, ray_target, bypass) = self.placement_ray(world, s, point, target, cursor, off);
        // The simulator chooses the surface offset and, optionally, rotation.
        let radius = bounds_of(world, &self.selection, false, Instant::now()).map_or(1.0, |bounds| bounds.half.length() * 2.0 + 1.0);
        let mut by_region: HashMap<RegionHandle, Vec<u32>> = HashMap::new();
        for r in roots {
            if let Some(o) = world.objects.get(r) {
                by_region.entry(o.key.region).or_default().push(o.key.local_id);
            }
        }
        for (handle, local_ids) in by_region {
            world
                .objects
                .expect_local_duplicates(handle, &local_ids, Vec3::ZERO, false, Some((point - off, radius, s.copy_rotates)));
            self.send(BuildCmd::DuplicateOnRay {
                handle,
                local_ids,
                group_id: world.group_for_rez(s.rez_under_land_group),
                ray_start,
                ray_end,
                ray_target,
                bypass_raycast: bypass,
                copy_centers: s.copy_centers,
                copy_rotates: s.copy_rotates,
            });
        }
        world.ui_sounds.push(crate::ui_sound::UiSound::ObjectCreate);
        if !s.keep_tool {
            self.set_tool(Tool::Edit);
            self.edit_mode = EditMode::Move;
        }
    }

    /// Gather the selected geometry in its chosen style, preserving the root
    /// or child colour even when individual linked parts are selected.
    pub fn prepare_highlights(&self, world: &World, s: &BuildSettings, bare: bool) -> ObjectHighlights {
        let mut highlights = ObjectHighlights::default();
        if bare {
            return highlights;
        }
        if !self.face_mode() && (self.open || self.menu_selection) && s.show_highlight {
            let selected = highlighted_of(world, &self.selection, self.selection_linked);
            highlights.through_walls = !selected.is_empty() && !s.occlude_selection;
            if self.wireframe_supported && s.show_detailed_selection {
                highlights.wire.extend(selected);
            } else {
                highlights.contours.extend(selected);
            }
            let pipette = &self.ui.color_picker;
            let sampled = pipette
                .sampled
                .filter(|_| pipette.pipette)
                .and_then(|id| world.objects.index_of_uuid(&id));
            for (idx, root) in self.replacement_highlight(world).into_iter().chain(sampled.map(|i| (i, true))) {
                if !highlights.contours.contains_key(&idx) {
                    highlights.wire.entry(idx).or_insert(root);
                }
            }
        }
        // About Land's "Show" highlights have an independent lifetime.
        if !world.land.highlight.is_empty() {
            for (idx, root) in land_highlighted(world) {
                if !highlights.contours.contains_key(&idx) {
                    highlights.wire.entry(idx).or_insert(root);
                }
            }
        }
        highlights
    }

    /// The outlines that are no selection of the build tools: the prims a menu
    /// or Inspect marks (true = root colour) first, then the object of a Pay,
    /// Buy or Open window. A prim of both keeps its mark, so that Inspect's
    /// highlighted row stays the one in the root's colour.
    pub fn add_outlines(
        &self,
        highlights: &mut ObjectHighlights,
        s: &BuildSettings,
        marked: impl IntoIterator<Item = (usize, bool)>,
        window: impl FnOnce() -> Vec<(usize, bool)>,
    ) {
        for (idx, current) in marked {
            if !highlights.contours.contains_key(&idx) {
                highlights.wire.entry(idx).or_insert(current);
            }
        }
        self.add_window_outline(highlights, s, window);
    }

    /// Add the objects a Pay, Buy or Open window is about
    /// (`Interactions::outline`), drawn as the selection a right click makes:
    /// the style chosen for selections, "Show highlight" asked, and never
    /// through walls (LLSelectMgr::renderSilhouettes, a transient node;
    /// Firestorm, indra/newview/llselectmgr.cpp). It keeps the root and child
    /// colours of that right-click outline, where Firestorm gives a transient
    /// selection the single ContextSilhouetteColor. There is one selection in
    /// Firestorm: a real one takes its place, and here the outline comes back
    /// once it is gone if the window is still up. `outline` gathers the
    /// object's prims: it runs only when they are drawn.
    fn add_window_outline(&self, highlights: &mut ObjectHighlights, s: &BuildSettings, outline: impl FnOnce() -> Vec<(usize, bool)>) {
        if !s.show_highlight || !self.selection.is_empty() {
            return;
        }
        for (idx, root) in outline() {
            if self.wireframe_supported && s.show_detailed_selection {
                highlights.wire.entry(idx).or_insert(root);
            } else if !highlights.wire.contains_key(&idx) {
                highlights.contours.insert(idx, root);
            }
        }
    }

    /// LLToolCompCreate uses Shift / Ctrl to select instead of placing.
    /// The local loading hologram is an Aurora placement aid (#854).
    pub fn creation_preview_enabled(&self, s: &BuildSettings, over_ui: bool, mods: Mods) -> bool {
        self.open
            && self.tool == Tool::Create
            && !self.replacement_active()
            && !self.ui.color_picker.pipette
            && !s.copy_selection
            && !self.shape_capture
            && s.create_volume().is_some()
            && !over_ui
            && !(mods.shift || mods.ctrl || mods.alt)
    }

    /// The move under way and its hologram's kind, when the preference asks
    /// for one: in the world only (a HUD has its own space).
    pub fn move_hologram(&self, world: &World, s: &BuildSettings) -> Option<(MoveHologram, manip::MoveGhost)> {
        if s.move_hologram == MoveHologram::Off || self.select_type(world) != SelectType::World {
            return None;
        }
        Some((s.move_hologram, self.manip.move_ghost()?))
    }

    /// RenderLightRadius (LLViewerWindow::renderSelections, while the tools
    /// are open): around each selected light, a sphere of its radius in its
    /// colour at half opacity. The Legacy Viewer fills it; here three
    /// circles outline it, so the prims inside stay readable.
    fn light_radius_draw(&self, p: &draw::Painter3d, world: &World, now: Instant) {
        if self.select_type(world) != SelectType::World {
            return;
        }
        for idx in self.sel_prims(world) {
            let Some(light) = world.objects.get(idx).and_then(|o| o.extra.light) else {
                continue;
            };
            let Some((center, _, false)) = crate::scene::Scene::object_transform(world, idx, now, 0) else {
                continue;
            };
            // getLightSRGBColor: the packed colour is linear
            let srgb = |c: f32| c.clamp(0.0, 1.0).powf(1.0 / 2.2);
            let color = draw::rgba(srgb(light.color[0]), srgb(light.color[1]), srgb(light.color[2]), 0.5);
            for [a, b] in draw::light_radius_circles(center, light.radius) {
                p.line(a, b, color, 1.5);
            }
        }
    }

    /// RenderReflectionProbeVolumes (LLPipeline::renderDebug), whatever the
    /// tools show: the reach of every reflection probe. The Legacy Viewer
    /// shades it with a full-screen debug pass (reflectionProbeDisplay);
    /// here each probe's volume is outlined (LLReflectionMap::update: a box
    /// probe fills its prim, a sphere probe reaches half its X scale).
    pub fn draw_probe_volumes(&self, ctx: &egui::Context, pal: &crate::theme::Palette, world: &World, s: &BuildSettings) {
        if !s.show_probe_volumes || self.select_type(world) == SelectType::Hud {
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("build_probe_volumes")));
        let cam = self.cam;
        let p = draw::Painter3d::new(painter, &cam, *pal);
        let now = Instant::now();
        for (idx, o) in world.objects.iter() {
            let Some(probe) = o.extra.reflection_probe else {
                continue;
            };
            if !world.parcel_object_visible(idx) {
                continue;
            }
            let Some((pos, rot, false)) = crate::scene::Scene::object_transform(world, idx, now, 0) else {
                continue;
            };
            let scale = o.visual_scale();
            for [a, b] in draw::probe_volume_edges(pos, rot, scale, probe.flags & 1 != 0) {
                p.line(a, b, pal.teal, 1.0);
            }
        }
    }

    /// The Edit tool in Select face mode (LLSelectMgr::getTEMode).
    pub fn face_mode(&self) -> bool {
        self.open && self.tool == Tool::Edit && self.edit_mode == EditMode::Face
    }

    /// LLSelectMgr's TE mode: the selected surfaces, not whole-object outlines.
    /// (The frame gathers the picks once and calls `halo_faces` itself.)
    #[cfg(test)]
    pub fn face_selection(&self, world: &World, s: &BuildSettings) -> HashMap<usize, u64> {
        Self::halo_faces(|| self.face_picks(world), s)
    }

    /// The faces of `picks` (`face_picks`) that get the selection halo:
    /// none while "Show highlight" is off. `picks` is called only when
    /// needed, so a caller that already has the picks can clone them.
    pub fn halo_faces(picks: impl FnOnce() -> HashMap<usize, u64>, s: &BuildSettings) -> HashMap<usize, u64> {
        if !s.show_highlight {
            return HashMap::new();
        }
        picks()
    }

    /// The faces picked in Select face mode, whatever "Show highlight" says:
    /// the face-select pattern is drawn for them anyway
    /// (LLPipeline::renderHighlights draws renderSelectedFaces in TE mode;
    /// RenderHighlightSelections gates only the silhouettes, llselectmgr.cpp).
    /// Outside "Select face", once faces are picked on one selected prim
    /// (face buttons, ◄ ►, Ctrl+Shift click), every selected prim shows its
    /// faces, so that the objects that kept all theirs show it too (the
    /// human's request, 2026-11-22).
    pub fn face_picks(&self, world: &World) -> HashMap<usize, u64> {
        if !self.face_mode() && !self.picks_faces() {
            return HashMap::new();
        }
        let prims = self.sel_prims(world);
        let picked = |idx: &usize| world.objects.get(*idx).is_some_and(|o| self.faces.contains_key(&o.key));
        if !self.face_mode() && !(self.face_picking() && prims.iter().any(picked)) {
            return HashMap::new();
        }
        prims
            .into_iter()
            .map(|idx| {
                let mask = self
                    .sel_faces(world, idx)
                    .into_iter()
                    .fold(0, |mask, face| mask | 1u64.checked_shl(face.into()).unwrap_or(0));
                (idx, mask)
            })
            .collect()
    }

    pub fn draw_world_guides(&self, ctx: &egui::Context, pal: &crate::theme::Palette, world: &World, s: &BuildSettings, mods: Mods) {
        if !self.open || self.tool != Tool::Edit || self.cam.hud.is_some() || self.replacement_active() || self.ui.color_picker.pipette {
            return;
        }
        let p = draw::Painter3d::new(crate::ui::hud::world_painter(ctx), &self.cam, *pal);
        self.manip
            .draw_world_guides(&p, world, s, &self.selection, self.selection_linked, self.effective_mode(mods));
    }

    /// Manipulators, land brush and selection rectangle over the scene.
    pub fn draw_overlay(&mut self, ctx: &egui::Context, pal: &crate::theme::Palette, world: &World, s: &BuildSettings, mods: Mods) {
        if !self.open || self.replacement_active() || self.ui.color_picker.pipette {
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("build_overlay")));
        let cam = self.cam;
        let mut p = draw::Painter3d::new(painter, &cam, *pal);
        let now = Instant::now();
        if s.show_light_radius {
            self.light_radius_draw(&p, world, now);
        }
        match self.tool {
            Tool::Edit => {
                let mode = self.effective_mode(mods);
                if self.place.active {
                    self.place_draw(&mut p);
                }
                if mode == EditMode::Align {
                    self.align_draw(&mut p, world);
                } else if mode != EditMode::Face {
                    self.manip.draw(&mut p, world, s, &self.selection, self.selection_linked, mode, now);
                }
            }
            Tool::Land => {
                self.land.draw(&mut p, world, s);
            }
            Tool::Create | Tool::Grab | Tool::Focus => {}
        }
        if let Some((a, b, _)) = self.rect
            && self.rect_walked
        {
            // LLToolSelectRect::draw (lltoolselectrect.cpp): the rectangle
            // turns red while the Ctrl that deselects is held
            let (fill, border) = if rect_deselect(mods) {
                (draw::fade(pal.danger, 0.1), pal.danger)
            } else {
                (draw::rgba(1.0, 1.0, 1.0, 0.06), draw::rgba(1.0, 1.0, 1.0, 0.8))
            };
            let k = 1.0 / cam.ppp;
            let r = egui::Rect::from_two_pos(egui::pos2(a.0 * k, a.1 * k), egui::pos2(b.0 * k, b.1 * k));
            p.painter.rect_filled(r, 0.0, fill);
            p.painter
                .rect_stroke(r, 0.0, egui::Stroke::new(1.0, border), egui::StrokeKind::Inside);
        }
    }

    /// Apply typed values from the Object tab (position / size / rotation
    /// in region coordinates; LLPanelObject::sendPosition / sendScale / sendRotation).
    /// Changed locally at once; sent when `commit` (typed value, end of drag).
    /// A 3D handle drag owns the selection: the spinners still show the live
    /// values, but they must not write them back (they round, and a linked
    /// restatement of the root would scale a one-axis stretch uniformly).
    pub fn set_transform(
        &mut self,
        world: &mut World,
        s: &BuildSettings,
        pos: Option<Vec3>,
        size: Option<Vec3>,
        rot: Option<Quat>,
        commit: bool,
    ) {
        if self.manip.dragging() {
            return;
        }
        let Some(key) = self.selection.first().copied() else { return };
        let Some(idx) = world.objects.index_of(&key) else { return };
        let mode = if size.is_some() { EditMode::Stretch } else { EditMode::Move };
        if !can_transform(world, idx, s.edit_linked, mode) {
            return;
        }
        let now = Instant::now();
        let Some((wp, wr, _)) = crate::scene::Scene::object_transform(world, idx, now, 0) else {
            return;
        };
        let Some(o) = world.objects.get(idx) else { return };
        // what we wear is typed relative to its attachment point, as the
        // simulator stores it (LLPanelObject::sendPosition, isAttachment)
        let space = select_type(world, idx);
        let local = space != SelectType::World;
        // no further than MAX_ATTACHMENT_DIST from a point of the body, a
        // worn child's typed value too: it is relative to that point
        // (Firestorm's sendPosition clamps every attachment's vector)
        let pos = pos.map(|p| {
            if space == SelectType::Attachment {
                p.clamp_length_max(MAX_ATTACHMENT_DIST)
            } else {
                p
            }
        });
        // a worn child is typed relative to the attachment point, as its
        // root is: its values come off the root's (Firestorm and Alchemy,
        // LLPanelObject::sendPosition / sendRotation)
        let root = root_of(world, idx);
        let (pos, rot) = match world.objects.get(root).filter(|_| local && root != idx) {
            Some(r) => {
                let (rp, rr) = (r.position, r.rotation.inverse());
                (pos.map(|p| rr * (p - rp)), rot.map(|q| (rr * q).normalize()))
            }
            None => (pos, rot),
        };
        let Some(off) = world.region_offset(o.key.region) else { return };
        let parent = edit_parent(world, idx, now);
        let position_scale = world.hud_position_scale(idx);
        let new_world_pos = pos
            .map(|p| {
                if local {
                    parent.map_or(p, |(pp, pr)| pp + pr * (p * position_scale))
                } else {
                    p + off
                }
            })
            .unwrap_or(wp);
        let new_world_rot = rot
            .map(|r| if local { parent.map_or(r, |(_, pr)| pr * r) } else { r })
            .unwrap_or(wr);
        let (local_pos, local_rot) = match parent {
            Some((pp, pr)) => (
                pr.inverse() * (new_world_pos - pp) / position_scale,
                (pr.inverse() * new_world_rot).normalize(),
            ),
            None => (new_world_pos - off, new_world_rot.normalize()),
        };
        let limits = world.prim_limits();
        let scale = size.map(|v| limits.clamp3(v));
        // LLPanelObject::sendPosition / sendScale / sendRotation send only a
        // value that differs. A spinner restating the live numbers is not a
        // new edit: sending it as UPD_LINKED_SETS of the root would drop a
        // one-axis stretch's undo batch and rescale the children uniformly.
        // The threshold is fixed, not the field's decimals: Firestorm sends
        // any size change from 0.00005 m (LLPanelObject::sendScale), and a
        // small typed edit must not vanish when few decimals are shown.
        let eps = 5e-5;
        if let Some(o) = world.objects.get(idx) {
            let pos_same = pos.is_none() || local_pos.abs_diff_eq(o.position, eps);
            // 0.1 degree moves a quaternion axis component by about 0.00087:
            // the field's smallest supported step must stay a change. A
            // restatement rounded to the field's decimals moves it by under
            // 5e-6, so 1e-4 keeps that out and that step in.
            let rot_same = rot.is_none() || local_rot.abs_diff_eq(o.rotation, 1e-4);
            let scale_same = scale.is_none_or(|sc| sc.abs_diff_eq(o.scale, eps));
            // A previewed drag wrote the same value into the object; its
            // commit on release must still go out.
            if pos_same && rot_same && scale_same && !(commit && self.transform_preview) {
                return;
            }
        }
        if let Some(o) = world.objects.get_mut(idx) {
            o.position = local_pos;
            o.rotation = local_rot;
            if let Some(sc) = scale {
                o.scale = sc;
            }
            o.velocity = Vec3::ZERO;
            o.angular_velocity = Vec3::ZERO;
            o.render.needs_records = true;
        }
        if !commit {
            self.transform_preview = true;
            return;
        }
        self.transform_preview = false;
        // read back what is now in the object: a drag may have changed
        // another field before this commit
        let (local_pos, local_rot, scale) = match world.objects.get(idx) {
            Some(o) => (o.position, o.rotation, size.map(|_| o.scale)),
            None => (local_pos, local_rot, scale),
        };
        let u = TransformUpdate {
            local_id: key.local_id,
            position: Some(local_pos),
            rotation: rot.map(|_| local_rot),
            scale,
            linked: !s.edit_linked && root_of(world, idx) == idx,
            uniform: false,
        };
        self.send(BuildCmd::Transform {
            handle: key.region,
            updates: vec![u],
        });
    }
}

/// One step of the viewer's stretch undo grouping: a one-axis linkset stretch
/// (name every prim) or a later Transform of those prims (roots only).
#[derive(Clone)]
enum StretchStep {
    Stretch {
        prims: Vec<ObjKey>,
        sent: Vec<StretchSent>,
    },
    Later {
        prims: Vec<ObjKey>,
        sent: Vec<StretchSent>,
        /// Last edit time of each moved prim: each linkset keeps its own
        /// 400 ms grouping window, even when a stretch step is shared.
        times: Vec<(ObjKey, Instant)>,
    },
}

impl StretchStep {
    fn prims(&self) -> &[ObjKey] {
        match self {
            Self::Stretch { prims, .. } | Self::Later { prims, .. } => prims,
        }
    }

    fn sent(&self) -> &[StretchSent] {
        match self {
            Self::Stretch { sent, .. } | Self::Later { sent, .. } => sent,
        }
    }

    /// The prims whose transforms this step really sent: a Later move names
    /// only the roots it moved, though its `prims` name the linkset it sits on.
    fn touched_keys(&self) -> Vec<ObjKey> {
        let prims = self.prims();
        self.sent()
            .iter()
            .filter_map(|s| prims.iter().find(|k| k.region == s.region && k.local_id == s.local_id).copied())
            .collect()
    }
}

/// Split `step` between the prims of `taken` (the ones this traversal moved)
/// and the rest, each side keeping its sent poses. A full step gives
/// `(Some, None)`, a step shared with an unselected linkset `(Some, Some)`.
fn split_stretch_step(step: StretchStep, taken: &[ObjKey]) -> (Option<StretchStep>, Option<StretchStep>) {
    let touched = step.touched_keys();
    let mine: Vec<ObjKey> = touched.iter().filter(|k| taken.contains(k)).copied().collect();
    let rest: Vec<ObjKey> = touched.iter().filter(|k| !taken.contains(k)).copied().collect();
    if mine.is_empty() {
        return (None, Some(step));
    }
    if rest.is_empty() {
        return (Some(step), None);
    }
    let sent_for = |sent: &[StretchSent], keys: &[ObjKey]| -> Vec<StretchSent> {
        sent.iter()
            .filter(|s| keys.iter().any(|k| k.region == s.region && k.local_id == s.local_id))
            .cloned()
            .collect()
    };
    match step {
        StretchStep::Stretch { sent, .. } => {
            let (mine_sent, rest_sent) = (sent_for(&sent, &mine), sent_for(&sent, &rest));
            (
                Some(StretchStep::Stretch {
                    prims: mine,
                    sent: mine_sent,
                }),
                Some(StretchStep::Stretch {
                    prims: rest,
                    sent: rest_sent,
                }),
            )
        }
        StretchStep::Later { sent, times, .. } => {
            let (mine_sent, rest_sent) = (sent_for(&sent, &mine), sent_for(&sent, &rest));
            let (mine_times, rest_times) = (
                times.iter().filter(|(k, _)| mine.contains(k)).copied().collect(),
                times.iter().filter(|(k, _)| rest.contains(k)).copied().collect(),
            );
            (
                Some(StretchStep::Later {
                    prims: mine,
                    sent: mine_sent,
                    times: mine_times,
                }),
                Some(StretchStep::Later {
                    prims: rest,
                    sent: rest_sent,
                    times: rest_times,
                }),
            )
        }
    }
}

/// Split a step into one step per linkset it touches (by the prims' roots),
/// so redo history cleared for one linkset keeps the rest. A step of a single
/// linkset comes back unchanged.
fn split_step_by_linkset(step: StretchStep, world: &World) -> Vec<StretchStep> {
    let root_key = |k: &ObjKey| -> ObjKey {
        world
            .objects
            .index_of(k)
            .and_then(|idx| world.objects.get(root_of(world, idx)).map(|o| o.key))
            .unwrap_or(*k)
    };
    let mut roots: Vec<ObjKey> = Vec::new();
    for k in step.prims() {
        let r = root_key(k);
        if !roots.contains(&r) {
            roots.push(r);
        }
    }
    if roots.len() <= 1 {
        return vec![step];
    }
    let groups: Vec<Vec<ObjKey>> = roots
        .iter()
        .map(|r| step.prims().iter().filter(|k| root_key(k) == *r).copied().collect())
        .collect();
    let mut left = Some(step);
    let mut out = Vec::new();
    for group in groups {
        let Some(cur) = left.take() else { break };
        let (mine, rest) = split_stretch_step(cur, &group);
        if let Some(mine) = mine {
            out.push(mine);
        }
        left = rest;
    }
    if let Some(rest) = left {
        out.push(rest);
    }
    out
}

/// Whether two sets of prims share one (the same linkset, usually).
fn shares_prims(a: &[ObjKey], b: &[ObjKey]) -> bool {
    a.iter().any(|key| b.contains(key))
}

/// One prim of a one-axis linkset stretch, as MultipleObjectUpdate sent it.
#[derive(Clone)]
struct StretchSent {
    region: RegionHandle,
    local_id: u32,
    position: Option<Vec3>,
    rotation: Option<Quat>,
    scale: Option<Vec3>,
}

impl StretchSent {
    fn from_update(region: RegionHandle, u: &TransformUpdate) -> Self {
        Self {
            region,
            local_id: u.local_id,
            position: u.position,
            rotation: u.rotation,
            scale: u.scale,
        }
    }

    fn matches(&self, u: &TransformUpdate) -> bool {
        close_opt(self.position, u.position, POSE_POS_EPS)
            && close_quat(self.rotation, u.rotation)
            && close_opt(self.scale, u.scale, POSE_POS_EPS)
    }
}

/// A sent pose follows its object's key after a region crossing.
fn rekey_sent(s: &mut StretchSent, pairs: &[(ObjKey, ObjKey)]) {
    let key = rekeyed(
        ObjKey {
            region: s.region,
            local_id: s.local_id,
        },
        pairs,
    );
    s.region = key.region;
    s.local_id = key.local_id;
}

/// Tolerance for "the same pose": restating the numbers of the last step
/// (the Object tab as a drag ends) is not a new edit. The demo simulator
/// counts on the same values (its `same_placement`).
/// Bounds the commit thresholds of `set_transform` (5e-5 m and 1e-4 on a
/// quaternion component): an edit that goes out is never "the same pose".
pub(crate) const POSE_POS_EPS: f32 = 5e-5;
pub(crate) const POSE_ROT_EPS: f32 = 1e-4;

/// How long a later Transform still belongs to the edit its Later marker
/// covers: the simulator's edit gap (`EDIT_GAP` in demo_sim.rs). Separate
/// moves farther apart are separate undo steps and keep separate markers.
const STRETCH_EDIT_GAP: Duration = Duration::from_millis(400);

/// Whether two placements match within the "same pose" tolerance above.
pub(crate) fn same_pose(a: (Vec3, Quat, Vec3), b: (Vec3, Quat, Vec3)) -> bool {
    a.0.abs_diff_eq(b.0, POSE_POS_EPS) && a.1.abs_diff_eq(b.1, POSE_ROT_EPS) && a.2.abs_diff_eq(b.2, POSE_POS_EPS)
}

fn close_opt(stored: Option<Vec3>, sent: Option<Vec3>, eps: f32) -> bool {
    match sent {
        None => true,
        Some(v) => stored.is_some_and(|s| s.abs_diff_eq(v, eps)),
    }
}

fn close_quat(stored: Option<Quat>, sent: Option<Quat>) -> bool {
    match sent {
        None => true,
        Some(v) => stored.is_some_and(|s| s.abs_diff_eq(v, POSE_ROT_EPS)),
    }
}
