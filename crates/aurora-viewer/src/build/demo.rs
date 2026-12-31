//! Offline test script of the build tools (demo mode):
//! `AURORA_DEMO_BUILD="mode,x,y[,part,dx,dy]"`.
//!
//! - mode: move | copy | copy-no-rights | rotate | stretch | face | align |
//!   grab | focus | create | land | select | select-join (a simulated
//!   multi-parcel selection); `copy` is `move` with Shift held from the press
//!   on (a shift-drag copy, logged as `build: shift-drag`), `copy-no-rights`
//!   the same on an object whose copy right the script takes away first
//!   rect | rect-shift | rect-ctrl | rect-focus | rect-tool
//!   (`rect,x,y,-,dx,dy` or `rect,object:<id>,-,dx,dy`, then
//!   `keep:<id>` once per object): a press through the real click path, a
//!   drag and its release, logged as `demo rect:`. `keep` selects objects
//!   first; `rect-shift` holds Shift and `rect-ctrl` Ctrl (a deselect
//!   rectangle, whose box turns red and, with `object:<id>`, surrounds that
//!   prim); `focus` loses the focus and `tool` changes tool with the button
//!   down.
//!   cycle | cycle-linked: nested objects, three CTRL + wheel notches
//!   (deeper, deeper, nearer), centered on `object:99610`.
//!   linked-click | linked-click-ready: select a whole object, then switch
//!   to linked editing and click the requested part (ready stops before switching).
//!   faces | faces-invisible | faces-ready: plain / Shift face clicks on
//!   three prims of two objects (ready stops before the face clicks).
//!   mixed-face,object:<id>,<face>: select one prim, then pick one of its
//!   faces (AURORA_DEMO_PBR_MIXED, #4467).
//!   faces-picker | faces-picker-material: select one face and keep its picker open.
//!   faces-picker-local | faces-picker-material-local: the same, on its Local tab.
//!   faces-picker-normal-local | faces-picker-specular-local: local legacy maps.
//!   faces-picker-badges-local | faces-picker-material-badges-local: applied local previews.
//!   faces-close: close view of one selected face for material readability.
//!   faces-complex: closed torus and disconnected mesh islands, with holes.
//!   multi-mesh-materials: select two separate mesh roots in the Materials panel.
//!   faces-mapping: one face on each of three textured surfaces (repeats,
//!   offset and rotation; planar mapping; a PBR base color transform), for
//!   the face-select pattern.
//!   `,no-highlight` after any faces-* name turns "Show highlight" off when
//!   the Edit tool opens, at 600 (faces-mapping,object:99620,no-highlight).
//!   faces-texgen: frames A closely, selects a side face at 625, then
//!   switches its mapping Default <-> Planar at 655 with the Texture tab's
//!   edit (capture at 650 and 690).
//!   create-delete | create-ready: create and select a basic prim, then
//!   delete it (ready leaves the new prim for the human).
//!   contents-copy | contents-move | contents-move-plain | contents-ready:
//!   take an item into inventory or show the move warning (ready stops).
//!   contents-properties: open a task item in the shared properties panel.
//!   contents-properties-multi: open three items at once, one window each.
//!   contents-multi | contents-rename-ready: show task multi-selection or rename.
//!   contents-move-many: drop every item into inventory at once (two no-copy
//!   items share one move warning).
//!   contents-delete: select two items, then Delete: the DeleteItems question.
//!   contents-perf: open one object's Contents and its listing, doing
//!   nothing else; with `AURORA_DEMO_CONTENTS_ITEMS=<n>` the object holds
//!   `n` items, to profile the list at scale (one against a thousand).
//!   shared | shared-denied: another resident's object with granted / denied editing.
//!   place: `place,object:<id>,<target id>[,click][,rotate:<side>]` turns
//!   "Place on surface" on and holds the cursor over the target's top
//!   (`click` clicks there; `rotate:back` chooses Auto rotate and that side).
//!   multi-rename: select multiple roots and apply the same name to all of them.
//! - x, y: click (physical pixels) at frame 220: selects the object there,
//!   creates a prim, or presses the land brush (held until the capture)
//! - part: handle grabbed at frame 250 (move: x y z xy yz xz; rotate: rx ry
//!   rz roll free; stretch: c0..c7, fx fy fz (positive faces)), then dragged
//!   by dx, dy pixels over 40 frames and held for the capture.
//!
//! Frames are counted from AURORA_DEMO_BUILD_FRAME (600 by default: after
//! the loading fade; capture at about +90 frames).
//! `mode,object:<local_id>[,part,dx,dy]` selects a demo object directly,
//! so an animated flexible shape needs no fixed screen click coordinate.
//! `material-deselect,object:<local_id>` then closes the inspector to check
//! that its last local material display choice survives deselection.
//!
//! `AURORA_DEMO_BUILD_TAB` shows a section: general | rights | object | transform |
//! shape | features | texture | contents, the texture tab with `:pbr`, `:bp` or
//! `:media` (e.g. `texture:bp`); `:bp-alpha` paints the selection with the
//! built-in Transparent texture; `:bp-normal` / `:bp-specular` select empty
//! legacy map channels, and opens `+weights`, `+grid`, `+media`
//! (e.g. `general+weights+grid`); `contents+permissions` opens bulk rights;
//! `+camera`, `+move`, `+create`, `+land` open those tools' windows (the
//! Aurora style; the last one is the tool in use), `+edit` gives the tool
//! back to Edit, their windows staying.
//! `AURORA_DEMO_BUILD_HANDLES=<percent>` sets the edit handle size.
//! `AURORA_DEMO_BUILD_ARROWS=both|opposite` shows the move arrows on both
//! sides; `opposite` also drags x, y or z by its negative end.
//! `AURORA_DEMO_BUILD_FOCUS=off|on` focuses the selected object before the
//! drag, with edit camera tracking disabled/enabled.
//! `AURORA_DEMO_BUILD_EDGE=left|right|top|bottom` moves the cursor to an
//! edge, holds it for 60 frames and releases the move handle at base +136.

use super::manip::Part;
use super::{BuildSettings, BuildTool, EditMode, Tool};
use crate::world::World;
use glam::Vec3;
use std::time::Instant;

pub enum Step {
    Open(Tool, EditMode, u8),
    Select(usize),
    LinkSetup(bool),
    Link,
    SelectMany(Vec<usize>),
    RenameSelection(String),
    SharedRights(usize, bool),
    Face(usize, u8, bool),
    /// Target channel, Local tab.
    TexturePicker(super::ui::PickTarget, bool),
    BomPicker(Option<usize>),
    CloseView,
    /// "Show highlight" (RenderHighlightSelections) on or off.
    Highlight(bool),
    /// The selected faces' mapping switched Default <-> Planar, as the
    /// Texture tab's Mapping control does.
    TexGenToggle,
    CloseEditor,
    CreateAt(Vec3),
    CreationPreview(usize),
    Delete,
    Contents,
    /// Properties of the first n items, one window each.
    ContentsProperties(usize),
    ContentsSelection(bool),
    /// "New notecard" then "New script" in the Contents tab.
    ContentsNew,
    /// Delete on the Contents selection: the DeleteItems question opens.
    ContentsDelete,
    TakeTask(bool),
    /// Every item, selected and dropped together on the inventory root.
    TakeAll,
    Cursor(f32, f32),
    Press,
    Release,
    /// Shift held for the mouse.
    Shift(bool),
    /// The object loses its copy right (`copy-no-rights`).
    NoCopy(usize),
    /// Ctrl held for the mouse (a deselect rectangle).
    Ctrl(bool),
    /// The window loses the focus with the button down: the release that
    /// never comes is the app's own (WindowEvent::Focused).
    FocusLost,
    Focus(bool),
    Linked(bool),
    MeshLod(Option<u8>),
    Physics(bool, u8),
    Wheel(f32),
    /// Pause pick build admission (the select-traces benchmark's
    /// saturated round: picks stay linear and submit nothing).
    HoldSlots,
    /// Ask for the admission pause to end when the next build release
    /// completes (the press behind it may still be waiting for depth).
    RestoreSlots,
    ReplaceBegin(bool),
    ReplacePick(usize),
    ReplaceApply,
    /// "Place on surface" on or off.
    Place(bool),
    /// Paint the selection with the built-in Transparent texture.
    TransparentDiffuse,
    /// Its Auto rotate, with that side.
    PlaceRotate(super::place::Side),
}

fn part_of(s: &str) -> Option<Part> {
    Some(match s {
        "x" => Part::Arrow(0),
        "y" => Part::Arrow(1),
        "z" => Part::Arrow(2),
        "yz" => Part::Plane(0),
        "xz" => Part::Plane(1),
        "xy" => Part::Plane(2),
        "rx" => Part::Ring(0),
        "ry" => Part::Ring(1),
        "rz" => Part::Ring(2),
        "roll" => Part::Roll,
        "free" => Part::Free,
        "fx" => Part::Face(0, true),
        "fy" => Part::Face(1, true),
        "fz" => Part::Face(2, true),
        c if c.starts_with('c') => Part::Corner(c[1..].parse().ok()?),
        _ => return None,
    })
}

/// The screen rectangle around prim `idx` (its box), for a rectangle that
/// must surround it; none when it is behind the camera.
fn footprint_px(tool: &BuildTool, world: &World, idx: usize) -> Option<egui::Rect> {
    let now = Instant::now();
    let (position, rot, _) = crate::scene::Scene::object_transform(world, idx, now, 0)?;
    let model = glam::Mat4::from_scale_rotation_translation(world.visual_scale_at(idx, now), rot, position);
    let mut rect = egui::Rect::NOTHING;
    for i in 0..8 {
        let corner = Vec3::new([-0.5, 0.5][i & 1], [-0.5, 0.5][(i >> 1) & 1], [-0.5, 0.5][(i >> 2) & 1]);
        let (x, y) = tool.cam.project_px(model.transform_point3(corner))?;
        rect.extend_with(egui::pos2(x, y));
    }
    Some(rect)
}

/// Screen position (physical pixels) of a handle of the current selection.
fn handle_px(tool: &BuildTool, world: &World, s: &BuildSettings, part: Part) -> Option<(f32, f32)> {
    let now = Instant::now();
    let f = super::manip::frame(world, s, &tool.selection, tool.selection_linked, now, None)?;
    let b = f.bounds;
    let g = f.grid;
    let cam = &tool.cam;
    let c = f.pivot;
    let len = super::manip::arrow_length(cam, &f, c);
    let unit = |i: usize| {
        let mut v = Vec3::ZERO;
        v[i] = 1.0;
        v
    };
    let p = match part {
        Part::Arrow(i) => {
            let sign = if demo_arrows().as_deref() == Some("opposite") { -1.0 } else { 1.0 };
            c + g.rotation * unit(i) * len * 0.9 * sign
        }
        Part::Plane(i) => {
            let q = super::manip::plane_handles(cam, &f)[i]?;
            let p = q[0].lerp(q[2], 0.5);
            return Some((p.x * cam.ppp, p.y * cam.ppp));
        }
        Part::Ring(i) => {
            let r = super::manip::ring_radius(cam, &f, c);
            let a = g.rotation * unit(i);
            // the ring point facing the camera most
            let to_cam = (cam.eye - c).normalize_or_zero();
            let d = (to_cam - a * to_cam.dot(a)).try_normalize().unwrap_or(a.any_orthonormal_vector());
            c + d * r
        }
        Part::Free => c,
        Part::Roll => {
            let r = super::manip::ring_radius(cam, &f, c);
            c + cam.up * r * 1.08
        }
        Part::Corner(k) => {
            let sg = Vec3::new(
                if k & 1 != 0 { 1.0 } else { -1.0 },
                if k & 2 != 0 { 1.0 } else { -1.0 },
                if k & 4 != 0 { 1.0 } else { -1.0 },
            );
            b.center + b.rotation * (b.half * sg)
        }
        Part::Face(i, pos) => b.center + b.rotation * unit(i) * b.half[i] * if pos { 1.0 } else { -1.0 },
    };
    cam.project_px(p)
}

/// AURORA_DEMO_BUILD_ARROWS=both|opposite: the move arrows on both sides.
fn demo_arrows() -> Option<String> {
    std::env::var("AURORA_DEMO_BUILD_ARROWS").ok().map(|v| v.trim().to_owned())
}

/// AURORA_DEMO_BUILD_HANDLES: the edit handle size, in percent; and
/// AURORA_DEMO_BUILD_ARROWS.
pub fn apply_handle_size(s: &mut BuildSettings) {
    if let Some(percent) = std::env::var("AURORA_DEMO_BUILD_HANDLES")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
    {
        s.gizmo_scale = percent / 100.0;
    }
    if matches!(demo_arrows().as_deref(), Some("both" | "opposite")) {
        s.move_arrows_both_sides = true;
    }
}

/// AURORA_DEMO_OBJECT_SNAP=on: Snap › Objects for the build script.
pub fn apply_object_snap(s: &mut BuildSettings) {
    if std::env::var("AURORA_DEMO_OBJECT_SNAP").is_ok_and(|v| v.trim() == "on") {
        s.set_snap_mode(super::SnapMode::Objects);
    }
    // AURORA_DEMO_MOVE_HOLOGRAM=moving|start: the hologram of a move
    match std::env::var("AURORA_DEMO_MOVE_HOLOGRAM").as_deref().map(str::trim) {
        Ok("moving") => s.move_hologram = super::MoveHologram::Moving,
        Ok("start") => s.move_hologram = super::MoveHologram::Start,
        _ => {}
    }
}

/// AURORA_DEMO_BUILD_TAB: the floater tab (and texture sub-tab) to show.
pub fn apply_tab(tool: &mut BuildTool) {
    let Ok(v) = std::env::var("AURORA_DEMO_BUILD_TAB") else { return };
    // secondary floaters: +weights, +grid, +media
    let mut parts = v.split('+');
    let v = parts.next().unwrap_or("").to_owned();
    for extra in parts {
        match extra.trim() {
            "weights" => tool.ui.weights_open = true,
            "settings" => tool.ui.layout.open = true,
            "organize" => {
                tool.ui.layout.open = true;
                tool.ui.layout.organizing = true;
            }
            "grid" => tool.ui.grid_options_open = true,
            "media" => tool.ui.media_settings = Some(super::ui::MediaSettingsState::default()),
            "permissions" => tool.ui.bulk_perms_open = true,
            "next-owner" => tool.ui.contents_rights = crate::ui::inventory::permissions::Rights::Both,
            "camera" => tool.open_build(Tool::Focus),
            "move" => tool.open_build(Tool::Grab),
            "create" => tool.open_build(Tool::Create),
            "land" => tool.open_build(Tool::Land),
            "edit" => tool.activate(Tool::Edit),
            _ => {}
        }
    }
    let (tab, sub) = v.split_once(':').unwrap_or((v.as_str(), ""));
    tool.tab = match tab.trim() {
        "general" => 6,
        "rights" => 0,
        "object" | "transform" => 1,
        "shape" => 5,
        "features" => 2,
        "texture" => 3,
        "contents" => 4,
        _ => tool.tab,
    };
    tool.ui.tex_tab = match sub.trim() {
        "pbr" => 1,
        "bp" | "classic" | "bp-normal" | "bp-specular" | "bp-alpha" | "bp-pictures" | "bp-loading" => 0,
        "media" => 2,
        _ => tool.ui.tex_tab,
    };
    // The scenario's tab, not the one its selection would open on.
    if matches!(
        sub.trim(),
        "pbr" | "bp" | "classic" | "bp-normal" | "bp-specular" | "bp-alpha" | "bp-pictures" | "bp-loading" | "media"
    ) {
        tool.keep_texture_tab();
    }
    match sub.trim() {
        "bp-normal" => tool.ui.bp_channel = 1,
        "bp-specular" => tool.ui.bp_channel = 2,
        _ => {}
    }
}

/// `AURORA_DEMO_BUILD_TAB=texture:bp-pictures`: pictures with and without an
/// alpha channel in the inventory, for the texture picker.
pub fn alpha_pictures(world: &mut World) {
    use aurora_net::build::perm;
    if !texture_tab_demo("bp-pictures") {
        return;
    }
    texture_inventory(world);
    let pictures = [
        (crate::demo::TEX_GRADIENT, aurora_i18n::tr!("demo-auto-blend")),
        (crate::demo::TEX_HOLES, aurora_i18n::tr!("demo-auto-mask")),
        (crate::demo::TEX_TILES, aurora_i18n::tr!("build-demo-sim-light-wood")),
    ];
    let items = pictures
        .into_iter()
        .enumerate()
        .map(|(index, (asset_id, name))| aurora_net::inventory::InvItem {
            id: uuid::Uuid::from_u128(99880 + index as u128),
            parent: world.inventory.root,
            owner: world.agent_id,
            asset_id,
            inv_type: 0,
            owner_mask: perm::COPY | perm::MODIFY | perm::TRANSFER,
            name: name.to_owned(),
            ..Default::default()
        });
    let items = items.collect();
    world.inventory.add_items(items);
    world.inventory.generation += 1;
}

/// The material of `AURORA_DEMO_BUILD_TAB=texture:bp-loading`.
const LATE_MATERIAL: uuid::Uuid = uuid::Uuid::from_u128(0xDE40_3A70_0000_0000_0002_0000_0000_0000);

/// When `late_material` gave the faces their material.
static LATE_SINCE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// `AURORA_DEMO_BUILD_TAB=texture:bp-loading`: every face of the object the
/// script edits has a Blinn-Phong material the region has not given yet.
pub fn late_material(world: &mut World, spec: &str) {
    if !texture_tab_demo("bp-loading") || LATE_SINCE.get().is_some() {
        return;
    }
    let Some(object) = target_index(spec, world).and_then(|idx| world.objects.get_mut(idx)) else {
        return;
    };
    let Some(mut te) = object.te.as_deref().cloned() else { return };
    for face in &mut te.faces {
        face.material_id = LATE_MATERIAL;
    }
    object.te = Some(std::sync::Arc::new(te));
    object.material_dirty = true;
    object.render.needs_records = true;
    LATE_SINCE.get_or_init(std::time::Instant::now);
}

/// That material, once `AURORA_DEMO_MATERIAL_DELAY=<seconds>` (15 if not a
/// number) has passed: bumps repeated twice, a specular map, glossiness and
/// environment, which an edit made from an empty material would lose.
pub fn late_material_due() -> Option<(uuid::Uuid, crate::scene::legacy_mat::LegacyMaterial)> {
    static GIVEN: std::sync::Once = std::sync::Once::new();
    let since = LATE_SINCE.get()?;
    if GIVEN.is_completed() || since.elapsed().as_secs_f32() < material_delay() {
        return None;
    }
    GIVEN.call_once(|| {});
    let material = crate::scene::legacy_mat::LegacyMaterial {
        normal_map: crate::demo::TEX_BUMPS,
        normal_st: [2.0, 2.0, 0.0, 0.0],
        specular_map: crate::demo::TEX_TILES,
        specular_exp: 220,
        env_intensity: 120,
        ..Default::default()
    };
    Some((LATE_MATERIAL, material))
}

fn material_delay() -> f32 {
    let seconds = std::env::var("AURORA_DEMO_MATERIAL_DELAY").ok();
    let seconds = seconds.and_then(|value| value.trim().parse::<f32>().ok());
    seconds.filter(|seconds| *seconds >= 0.0).unwrap_or(15.0)
}

pub fn texture_inventory(world: &mut World) {
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::inventory::{InvFolder, InvItem};
    use uuid::Uuid;
    let project = Uuid::from_u128(99870);
    let wood = Uuid::from_u128(99872);
    for (id, parent, name) in [
        (project, world.inventory.root, aurora_i18n::tr!("demo-picker-texture-project")),
        (wood, project, aurora_i18n::tr!("build-demo-sim-light-wood")),
    ] {
        world.inventory.folders.insert(
            id,
            Folder {
                info: InvFolder {
                    id,
                    parent,
                    name: name.to_owned(),
                    type_default: -1,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        // (the picker scenarios and `alpha_pictures` may both call this)
        if let Some(folder) = world.inventory.folders.get_mut(&parent)
            && !folder.children.contains(&id)
        {
            folder.children.push(id);
        }
    }
    world.inventory.add_items(vec![InvItem {
        id: Uuid::from_u128(99871),
        parent: wood,
        asset_id: aurora_prim::te::BLANK_TEXTURE,
        inv_type: 0,
        owner_mask: aurora_net::build::perm::COPY,
        name: aurora_i18n::tr!("build-demo-sim-light-wood").repeat(20),
        ..Default::default()
    }]);
    // Distinct names and dates make the shared inventory order visible in
    // the existing texture/material picker scenarios.
    for (index, number) in [2, 10].into_iter().enumerate() {
        world.inventory.add_items(vec![InvItem {
            id: Uuid::from_u128(99874 + index as u128),
            parent: wood,
            asset_id: aurora_prim::te::BLANK_TEXTURE,
            inv_type: 0,
            owner_mask: aurora_net::build::perm::COPY,
            name: format!("{} {number}", aurora_i18n::tr!("build-demo-sim-light-wood")),
            created_at: 100 + index as i64,
            ..Default::default()
        }]);
    }
    world.inventory.generation += 1;
    if let Some((asset_id, _)) = crate::demo::pbr_materials().first() {
        world.inventory.add_items(vec![InvItem {
            id: Uuid::from_u128(99873),
            parent: project,
            asset_id: *asset_id,
            asset_type: 57,
            inv_type: 26,
            owner_mask: aurora_net::build::perm::COPY,
            name: aurora_i18n::tr!("build-ui-texture-material").to_owned(),
            ..Default::default()
        }]);
        for (index, number) in [2, 10].into_iter().enumerate() {
            world.inventory.add_items(vec![InvItem {
                id: Uuid::from_u128(99876 + index as u128),
                parent: project,
                asset_id: *asset_id,
                asset_type: 57,
                inv_type: 26,
                owner_mask: aurora_net::build::perm::COPY,
                name: format!("{} {number}", aurora_i18n::tr!("build-ui-texture-material")),
                created_at: 100 + index as i64,
                ..Default::default()
            }]);
        }
    }
}

const MULTI_MESH_MATERIALS: &str = "multi-mesh-materials";

pub fn uses_multi_mesh_materials(spec: &str) -> bool {
    spec.split(',').next().map(str::trim) == Some(MULTI_MESH_MATERIALS)
}

/// The overlapping sample prims used by the selection-cycle and rectangle demos.
pub fn uses_cycle_objects(spec: &str) -> bool {
    let mut parts = spec.split(',').map(str::trim);
    match parts.next() {
        Some("cycle" | "cycle-linked") => true,
        Some(mode) if mode.starts_with("rect") => parts
            .filter_map(|part| part.strip_prefix("object:").or_else(|| part.strip_prefix("keep:")))
            .filter_map(|id| id.parse::<u32>().ok())
            .any(|id| (99610..=99614).contains(&id)),
        _ => false,
    }
}

/// Optional direct object selection, used for animated-shape captures.
pub fn target_index(spec: &str, world: &World) -> Option<usize> {
    let target = spec.split(',').nth(1)?.trim().strip_prefix("object:")?;
    if target == "mirror" {
        return world
            .objects
            .iter()
            .filter(|(_, o)| o.extra.reflection_probe.is_some_and(|p| p.flags & 0x04 != 0))
            .min_by_key(|(_, o)| o.key.local_id)
            .map(|(idx, _)| idx);
    }
    let id = target.parse::<u32>().ok()?;
    world.objects.iter().find_map(|(i, o)| (o.key.local_id == id).then_some(i))
}

/// `copy-no-rights`: the object's root keeps every right but copy, as the
/// simulator's ObjectUpdate flags would say of a no-copy object.
pub fn no_copy(world: &mut World, idx: usize) {
    let root = super::root_of(world, idx);
    if let Some(o) = world.objects.get_mut(root) {
        o.update_flags &= !crate::ui::context::flags::OBJECT_COPY;
    }
}

/// Another resident's linkset, with effective rights supplied by the demo simulator.
pub fn shared_rights(world: &mut World, idx: usize, granted: bool) {
    use crate::ui::context::flags::{OBJECT_ANY_OWNER, OBJECT_MODIFY, OBJECT_MOVE, OBJECT_YOU_OWNER};
    for i in super::family(world, super::root_of(world, idx)) {
        if let Some(object) = world.objects.get_mut(i) {
            object.owner_id = crate::demo::DEMO_NOVA;
            object.update_flags &= !(OBJECT_YOU_OWNER | OBJECT_MODIFY);
            object.update_flags |= OBJECT_ANY_OWNER | OBJECT_MOVE | if granted { OBJECT_MODIFY } else { 0 };
        }
    }
}

pub(super) fn start_frame() -> u64 {
    std::env::var("AURORA_DEMO_BUILD_FRAME")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(600)
}

/// What to do at this frame.
pub fn steps(spec: &str, frame: u64, tool: &BuildTool, world: &World, s: &BuildSettings) -> Vec<Step> {
    let parts: Vec<&str> = spec.split(',').map(|x| x.trim()).collect();
    let num = |i: usize| parts.get(i).and_then(|v| v.parse::<f32>().ok());
    let object = target_index(spec, world);
    if parts[0] == "select-traces" {
        // AURORA_DEMO_BUILD=select-traces with AURORA_DEMO_SELECT_TRACES=1
        // (demo.rs): real Edit presses over the front torus of the stack
        // (98500), each followed by a cursor move that starts the drag
        // and a release. Rounds: a saturated cold press (no build slot
        // free, so nothing is submitted and every face stays linear),
        // a cold press with free slots (submits the builds), then warm
        // presses once they have published. app.rs logs each press run
        // and each release with its elapsed time and its linear
        // triangle / hierarchy counters; here the selection and the
        // drag are logged at each release, so a press that missed (or
        // never started a drag) shows in the log instead of passing
        // for a measurement.
        let base: u64 = std::env::var("AURORA_DEMO_BUILD_FRAME")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(600);
        let Some(frame) = (frame + 215).checked_sub(base) else {
            return Vec::new();
        };
        let front = world.objects.iter().find_map(|(idx, o)| (o.key.local_id == 98500).then_some(idx));
        // (on the front torus's tube, sideways from its centre: through
        // the centre the view goes through the hole, past the avatar
        // standing at the start position)
        let cursor = front.and_then(|idx| {
            let (p, _, _) = crate::scene::Scene::object_transform(world, idx, Instant::now(), 0)?;
            let to = p - tool.cam.eye;
            let flat = glam::Vec2::new(to.x, to.y).normalize_or(glam::Vec2::X);
            let side = glam::Vec2::new(-flat.y, flat.x);
            let target = p + glam::Vec3::new(side.x, side.y, 0.0) * 1.7 + glam::Vec3::Z * 0.4;
            tool.cam.project_px(target)
        });
        let at_front = || cursor.map(|(x, y)| vec![Step::Cursor(x, y)]).unwrap_or_default();
        // One round: an Edit press over the tube (in Edit mode a press
        // off a handle starts a selection rectangle; the selection
        // lands on the release), then a press on the selection's X
        // arrow handle, which starts the manip drag, a move, and the
        // release. The state is logged a frame or two after each
        // stage, so a press that missed, a release that selected
        // nothing, or a handle press that started no drag shows in
        // the log instead of passing for a measurement.
        let round = |at: &str, tool: &BuildTool| {
            log::info!(
                "demo select-traces: {at} selection={:?} drag={}",
                tool.selection.iter().map(|k| k.local_id).collect::<Vec<_>>(),
                tool.manip.drag.is_some()
            );
        };
        let handle = || handle_px(tool, world, s, Part::Arrow(0));
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 6)],
            220 => at_front(),
            222 => vec![Step::Focus(false)],
            // saturated cold round: admission paused from the press
            // until the drag release completes, so neither press can
            // submit a build (RestoreSlots only takes effect there)
            230 => vec![Step::HoldSlots, Step::Press],
            237 => vec![Step::Release],
            239 => {
                round("saturated edit press, released", tool);
                Vec::new()
            }
            241 => handle().map(|(x, y)| vec![Step::Cursor(x, y), Step::Press]).unwrap_or_default(),
            247 => handle().map(|(x, y)| vec![Step::Cursor(x + 60.0, y + 20.0)]).unwrap_or_default(),
            249 => {
                round("saturated drag started", tool);
                Vec::new()
            }
            251 => vec![Step::RestoreSlots, Step::Release],
            // cold round with free slots: submits the builds
            320 => at_front(),
            325 => vec![Step::Press],
            332 => vec![Step::Release],
            334 => {
                round("cold edit press, released", tool);
                Vec::new()
            }
            336 => handle().map(|(x, y)| vec![Step::Cursor(x, y), Step::Press]).unwrap_or_default(),
            342 => handle().map(|(x, y)| vec![Step::Cursor(x + 60.0, y + 20.0)]).unwrap_or_default(),
            344 => {
                round("cold drag started", tool);
                Vec::new()
            }
            346 => vec![Step::Release],
            // warm rounds, seconds apart: each press submits the next
            // build slots' worth while the built faces answer through
            // their hierarchies
            460 => at_front(),
            465 => vec![Step::Press],
            472 => vec![Step::Release],
            474 => {
                round("warm edit press 1, released", tool);
                Vec::new()
            }
            476 => handle().map(|(x, y)| vec![Step::Cursor(x, y), Step::Press]).unwrap_or_default(),
            482 => handle().map(|(x, y)| vec![Step::Cursor(x + 60.0, y + 20.0)]).unwrap_or_default(),
            484 => {
                round("warm drag 1 started", tool);
                Vec::new()
            }
            486 => vec![Step::Release],
            620 => at_front(),
            625 => vec![Step::Press],
            632 => vec![Step::Release],
            634 => {
                round("warm edit press 2, released", tool);
                Vec::new()
            }
            636 => handle().map(|(x, y)| vec![Step::Cursor(x, y), Step::Press]).unwrap_or_default(),
            642 => handle().map(|(x, y)| vec![Step::Cursor(x + 60.0, y + 20.0)]).unwrap_or_default(),
            644 => {
                round("warm drag 2 started", tool);
                Vec::new()
            }
            646 => vec![Step::Release],
            800 => at_front(),
            805 => vec![Step::Press],
            812 => vec![Step::Release],
            814 => {
                round("warm edit press 3, released", tool);
                Vec::new()
            }
            816 => handle().map(|(x, y)| vec![Step::Cursor(x, y), Step::Press]).unwrap_or_default(),
            822 => handle().map(|(x, y)| vec![Step::Cursor(x + 60.0, y + 20.0)]).unwrap_or_default(),
            824 => {
                round("warm drag 3 started", tool);
                Vec::new()
            }
            826 => vec![Step::Release],
            1000 => at_front(),
            1005 => vec![Step::Press],
            1012 => vec![Step::Release],
            1014 => {
                round("warm edit press 4, released", tool);
                Vec::new()
            }
            1016 => handle().map(|(x, y)| vec![Step::Cursor(x, y), Step::Press]).unwrap_or_default(),
            1022 => handle().map(|(x, y)| vec![Step::Cursor(x + 60.0, y + 20.0)]).unwrap_or_default(),
            1024 => {
                round("warm drag 4 started", tool);
                Vec::new()
            }
            1026 => vec![Step::Release],
            _ => Vec::new(),
        };
    }
    let (x, y) = match (object, num(1), num(2)) {
        (Some(_), _, _) => (0.0, 0.0),
        (_, Some(x), Some(y)) => (x, y),
        _ => return Vec::new(),
    };
    let cycle = matches!(parts[0], "cycle" | "cycle-linked");
    let (t, m, land) = match parts[0] {
        "rotate" | "invisible-rotate" => (Tool::Edit, EditMode::Rotate, 6),
        "stretch" | "invisible-stretch" => (Tool::Edit, EditMode::Stretch, 6),
        "face" | "faces" | "faces-invisible" | "faces-ready" => (Tool::Edit, EditMode::Face, 6),
        "align" => (Tool::Edit, EditMode::Align, 6),
        "grab" => (Tool::Grab, EditMode::Move, 6),
        "focus" => (Tool::Focus, EditMode::Move, 6),
        "create" | "create-preview" => (Tool::Create, EditMode::Move, 6),
        "land" => (Tool::Land, EditMode::Move, 1),
        "select" | "select-join" => (Tool::Land, EditMode::Move, 6),
        _ => (Tool::Edit, EditMode::Move, 6),
    };
    let h = if object.is_some() { 2 } else { 3 };
    let handle = parts.get(h).and_then(|p| part_of(p));
    // script start (AURORA_DEMO_BUILD_FRAME, after the loading fade by default)
    let Some(frame) = (frame + 215).checked_sub(start_frame()) else {
        return Vec::new();
    };
    if parts[0] == "multi-rename" {
        let objects: Vec<usize> = parts
            .iter()
            .skip(1)
            .filter_map(|part| part.parse::<u32>().ok())
            .filter_map(|local_id| {
                world
                    .objects
                    .iter()
                    .find_map(|(idx, object)| (object.key.local_id == local_id).then_some(idx))
            })
            .collect();
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 6)],
            220 if objects.len() >= 2 => vec![Step::SelectMany(objects)],
            227 => vec![Step::Focus(false)],
            240 => vec![Step::RenameSelection("Shared edit".into())],
            260 if !objects.is_empty() => vec![Step::SelectMany(vec![objects[0]])],
            270 if objects.len() >= 2 => vec![Step::SelectMany(vec![objects[1]])],
            _ => Vec::new(),
        };
    }
    if parts[0] == MULTI_MESH_MATERIALS {
        let objects: Vec<usize> = [99620, 99622]
            .into_iter()
            .filter_map(|local_id| {
                world
                    .objects
                    .iter()
                    .find_map(|(idx, object)| (object.key.local_id == local_id).then_some(idx))
            })
            .collect();
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 6)],
            220 if objects.len() == 2 => vec![Step::SelectMany(objects)],
            227 => vec![Step::Focus(false)],
            235 => vec![Step::CloseView],
            _ => Vec::new(),
        };
    }
    if parts[0].starts_with("rect") {
        let start = match object {
            Some(idx) => crate::scene::Scene::object_transform(world, idx, Instant::now(), 0).and_then(|(p, _, _)| tool.cam.project_px(p)),
            None => Some((x, y)),
        };
        let shift = parts[0] == "rect-shift";
        let ctrl = parts[0] == "rect-ctrl";
        // a deselect box has to surround the prim: from a corner of its
        // footprint to the other one
        let surround = if ctrl {
            object.and_then(|idx| footprint_px(tool, world, idx))
        } else {
            None
        };
        let start = surround.map_or(start, |r| Some((r.min.x - 12.0, r.min.y - 12.0)));
        let (dx, dy) = surround.map_or((num(h + 1).unwrap_or(120.0), num(h + 2).unwrap_or(0.0)), |r| {
            (r.width() + 24.0, r.height() + 24.0)
        });
        let log_state = |at: &str| {
            log::info!(
                "demo rect: {at} selection={:?} hud={} rect={}",
                tool.selection.iter().map(|k| k.local_id).collect::<Vec<_>>(),
                tool.hud_selected(world),
                tool.rect.is_some(),
            );
        };
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 6)],
            225 => {
                let keep: Vec<_> = parts
                    .iter()
                    .filter_map(|p| p.strip_prefix("keep:"))
                    .filter_map(|id| id.parse::<u32>().ok())
                    .filter_map(|id| world.objects.iter().find_map(|(i, o)| (o.key.local_id == id).then_some(i)))
                    .collect();
                if keep.is_empty() {
                    Vec::new()
                } else {
                    vec![Step::SelectMany(keep)]
                }
            }
            235 => {
                log_state("before");
                let mut steps = vec![Step::Shift(shift), Step::Ctrl(ctrl)];
                steps.extend(start.map(|(x, y)| Step::Cursor(x, y)));
                steps
            }
            240 => vec![Step::Press],
            246 if parts[0] == "rect-focus" => vec![Step::FocusLost],
            246 if parts[0] == "rect-tool" => vec![Step::Open(Tool::Grab, EditMode::Move, 6)],
            250 if !matches!(parts[0], "rect-focus" | "rect-tool") => {
                log_state("pressed");
                Vec::new()
            }
            251..=270 if !matches!(parts[0], "rect-focus" | "rect-tool") => start
                .map(|(x, y)| {
                    let k = (frame - 250) as f32 / 20.0;
                    vec![Step::Cursor(x + dx * k, y + dy * k)]
                })
                .unwrap_or_default(),
            275 => {
                log_state("dragged");
                vec![Step::Release]
            }
            285 => {
                log_state("released");
                vec![Step::Shift(false), Step::Ctrl(false)]
            }
            _ => Vec::new(),
        };
    }
    if matches!(parts[0], "link" | "link-ready" | "link-denied") {
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 6)],
            220 => vec![Step::LinkSetup(parts[0] == "link-denied")],
            227 => vec![Step::Focus(true)],
            250 if parts[0] != "link-ready" => vec![Step::Link],
            _ => Vec::new(),
        };
    }
    if matches!(parts[0], "pbr-bom" | "bp-bom") {
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 6)],
            220 => object.into_iter().map(Step::Select).collect(),
            227 => vec![Step::Focus(true)],
            250 => vec![Step::BomPicker((parts[0] == "pbr-bom").then(|| num(h).unwrap_or(0.0) as usize % 4))],
            _ => Vec::new(),
        };
    }
    if parts[0] == "create-preview" {
        return match frame {
            215 => vec![Step::Open(Tool::Create, EditMode::Move, 6)],
            220 => vec![Step::CreationPreview(num(h).unwrap_or(0.0) as usize)],
            225.. => {
                let point = world.agent.position + Vec3::new(5.0, 3.0, 0.0);
                let point = Vec3::new(point.x, point.y, crate::demo::floor_at(point.x, point.y));
                tool.cam
                    .project_px(point)
                    .map(|(x, y)| vec![Step::Cursor(x, y)])
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        };
    }
    // place,object:<id>,<target id>[,click][,rotate:<side>]: Place on
    // surface, the cursor on the top of the target object, clicked with
    // `click`, Auto rotate onto the side with `rotate:`
    if parts[0] == "place" {
        let target = parts
            .get(2)
            .and_then(|v| v.parse::<u32>().ok())
            .and_then(|id| world.objects.iter().find_map(|(i, o)| (o.key.local_id == id).then_some(i)));
        let top = target.and_then(|i| {
            let (at, _, _) = crate::scene::Scene::object_transform(world, i, Instant::now(), 0)?;
            Some(at + Vec3::Z * world.visual_scale(i).z * 0.5)
        });
        let click = parts[3.min(parts.len())..].contains(&"click");
        let rotate = parts[3.min(parts.len())..].iter().find_map(|p| {
            let name = p.strip_prefix("rotate:")?;
            super::place::Side::ALL
                .into_iter()
                .find(|s| format!("{s:?}").eq_ignore_ascii_case(name))
        });
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 6)],
            220 => object.into_iter().map(Step::Select).collect(),
            245 => rotate.map(Step::PlaceRotate).into_iter().collect(),
            250 => vec![Step::Place(true)],
            280 if click => vec![Step::Press],
            282 if click => vec![Step::Release],
            255.. => top
                .and_then(|p| tool.cam.project_px(p))
                .map(|(x, y)| vec![Step::Cursor(x, y)])
                .unwrap_or_default(),
            _ => Vec::new(),
        };
    }
    if matches!(parts[0], "create-delete" | "create-ready") {
        return match frame {
            215 => vec![Step::Open(Tool::Create, EditMode::Move, 6)],
            240 => {
                let x = world.agent.position.x + 5.0;
                let y = world.agent.position.y + 3.0;
                vec![Step::CreateAt(Vec3::new(x, y, crate::demo::floor_at(x, y)))]
            }
            250 => vec![Step::Focus(false)],
            290 if parts[0] == "create-delete" => vec![Step::Delete],
            _ => Vec::new(),
        };
    }
    if parts[0].starts_with("contents-") {
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 6)],
            220 => object.into_iter().map(Step::Select).collect(),
            225 => vec![Step::Contents],
            260 if parts[0] == "contents-properties" => vec![Step::ContentsProperties(1)],
            260 if parts[0] == "contents-properties-multi" => vec![Step::ContentsProperties(3)],
            260 if matches!(parts[0], "contents-multi" | "contents-rename-ready") => {
                vec![Step::ContentsSelection(parts[0] == "contents-rename-ready")]
            }
            260 if parts[0] == "contents-move-many" => vec![Step::TakeAll],
            260 if parts[0] == "contents-new" => vec![Step::ContentsNew],
            260 if parts[0] == "contents-delete" => vec![Step::ContentsSelection(false)],
            270 if parts[0] == "contents-delete" => vec![Step::ContentsDelete],
            260 if !matches!(parts[0], "contents-ready" | "contents-new" | "contents-delete" | "contents-perf") => {
                vec![Step::TakeTask(parts[0] == "contents-copy")]
            }
            _ => Vec::new(),
        };
    }
    if parts[0].starts_with("physics") {
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 2), Step::Linked(true)],
            220 => object.into_iter().map(Step::Select).collect(),
            227 => vec![Step::Focus(false), Step::CloseView],
            245 => vec![Step::Physics(
                parts[0] != "physics-off",
                match parts[0] {
                    "physics-convex" => 2,
                    "physics-none" => 1,
                    _ => 0,
                },
            )],
            290 if parts[0] == "physics-cycle" => vec![Step::Physics(false, 0)],
            320 if parts[0] == "physics-cycle" => vec![Step::Physics(true, 2)],
            350 if parts[0] == "physics-cycle" => vec![Step::Physics(true, 0)],
            _ => Vec::new(),
        };
    }
    if parts[0].starts_with("mesh-inspector") {
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 5), Step::Linked(true)],
            220 => object.into_iter().map(Step::Select).collect(),
            225 if parts[0] == "mesh-inspector-readonly" => object.into_iter().map(|i| Step::SharedRights(i, false)).collect(),
            227 => vec![Step::Focus(false)],
            235 => vec![Step::CloseView],
            245 => vec![Step::MeshLod(match parts[0] {
                "mesh-inspector-high" => Some(3),
                "mesh-inspector-medium" => Some(2),
                "mesh-inspector-low" => Some(1),
                "mesh-inspector-lowest" => Some(0),
                "mesh-inspector-cycle" | "mesh-inspector-cycle-empty" => Some(0),
                _ => None,
            })],
            270 if parts[0].starts_with("mesh-inspector-cycle") => vec![Step::MeshLod(Some(3))],
            295 if parts[0].starts_with("mesh-inspector-cycle") => vec![Step::MeshLod(Some(1))],
            320 if parts[0].starts_with("mesh-inspector-cycle") => vec![Step::MeshLod(Some(2))],
            345 if parts[0].starts_with("mesh-inspector-cycle") => vec![Step::MeshLod(None)],
            _ => Vec::new(),
        };
    }
    if parts[0] == "mixed-face" {
        // `mixed-face,object:<id>,<face>`: select a whole prim, then pick one
        // of its faces, for AURORA_DEMO_PBR_MIXED (#4467).
        let face = parts.get(2).and_then(|part| part.parse::<u8>().ok());
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Face, 6)],
            220 => object.into_iter().map(Step::Select).collect(),
            240 => match (object, face) {
                (Some(idx), Some(face)) => vec![Step::Face(idx, face, false)],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
    }
    if parts[0].starts_with("faces") {
        let pick = |id, face, shift| {
            world
                .objects
                .index_of_uuid(&crate::demo::action_id(id))
                .and_then(|idx| {
                    let face = if face == u8::MAX {
                        let o = world.objects.get(idx)?;
                        let (pos, rot, _) = crate::scene::Scene::object_transform(world, idx, Instant::now(), 0)?;
                        let toward = rot.inverse() * (tool.cam.eye - pos);
                        aurora_prim::volume::generate_volume(&o.volume, 1.0)
                            .faces
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| (1..=4).contains(i))
                            .filter_map(|(i, face)| face.normals.first().map(|n| (i, Vec3::from_array(*n).dot(toward))))
                            .max_by(|a, b| a.1.total_cmp(&b.1))
                            .map(|(i, _)| i as u8)?
                    } else {
                        face
                    };
                    Some(Step::Face(idx, face, shift))
                })
                .into_iter()
                .collect()
        };
        return match frame {
            215 => {
                let mut steps = vec![Step::Open(Tool::Edit, EditMode::Face, 6), Step::Linked(false)];
                // `,no-highlight`: "Show highlight" off, the halo hidden
                if parts.contains(&"no-highlight") {
                    steps.push(Step::Highlight(false));
                }
                steps
            }
            220 => object.into_iter().map(Step::Select).collect(),
            227 => vec![Step::Focus(false)],
            235 if matches!(parts[0], "faces-close" | "faces-complex" | "faces-texgen") || parts[0].starts_with("faces-picker") => {
                vec![Step::CloseView]
            }
            240 if parts[0] == "faces-texgen" => pick(99620, u8::MAX, false),
            270 if parts[0] == "faces-texgen" => vec![Step::TexGenToggle],
            _ if parts[0] == "faces-texgen" => Vec::new(),
            _ if parts[0] == "faces-ready" => Vec::new(),
            240 if parts[0] == "faces-complex" => pick(99620, 0, false),
            240 if parts[0] == "faces-mapping" => pick(99620, u8::MAX, false),
            260 if parts[0] == "faces-mapping" => pick(99621, u8::MAX, true),
            280 if parts[0] == "faces-mapping" => pick(99622, u8::MAX, true),
            _ if parts[0] == "faces-mapping" => Vec::new(),
            240 => pick(99620, u8::MAX, false),
            // a second face with another texture: the picker opens tentative
            245 if parts[0].starts_with("faces-picker-multiple") => pick(99621, u8::MAX, true),
            250 if parts[0].starts_with("faces-picker") => vec![Step::TexturePicker(
                if parts[0].starts_with("faces-picker-material") {
                    super::ui::PickTarget::PbrMaterial
                } else if parts[0].starts_with("faces-picker-normal") {
                    super::ui::PickTarget::Normal
                } else if parts[0].starts_with("faces-picker-specular") {
                    super::ui::PickTarget::Specular
                } else {
                    super::ui::PickTarget::Diffuse
                },
                parts[0].ends_with("-local"),
            )],
            _ if parts[0] == "faces-close" => Vec::new(),
            _ if parts[0].starts_with("faces-picker") => Vec::new(),
            260 if parts[0] == "faces-complex" => pick(99621, 0, true),
            _ if parts[0] == "faces-complex" => Vec::new(),
            260 => pick(99620, 0, true),
            280 => pick(99621, u8::MAX, true),
            300 => pick(99622, u8::MAX, true),
            320 => pick(99620, 0, true),
            340 => pick(99621, u8::MAX, true),
            360 => pick(99622, 0, false),
            380 => pick(99622, 0, true),
            _ => Vec::new(),
        };
    }
    if matches!(parts[0], "linked-click" | "linked-click-ready") {
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 1), Step::Linked(false)],
            220 => object.into_iter().map(Step::Select).collect(),
            227 => vec![Step::Focus(false)],
            240 if parts[0] == "linked-click" => vec![Step::Linked(true)],
            250 if parts[0] == "linked-click" => object.into_iter().map(Step::Select).collect(),
            _ => Vec::new(),
        };
    }
    if matches!(parts[0], "shared" | "shared-denied") {
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 1)],
            219 => object
                .into_iter()
                .map(|idx| Step::SharedRights(idx, parts[0] == "shared"))
                .collect(),
            220 => object.into_iter().map(Step::Select).collect(),
            227 => vec![Step::Focus(false)],
            _ => Vec::new(),
        };
    }
    if parts[0].starts_with("replace") {
        return match frame {
            215 => vec![Step::Open(Tool::Edit, EditMode::Move, 1)],
            220 => {
                let mut steps = vec![Step::Linked(true)];
                steps.extend(object.into_iter().map(Step::Select));
                steps
            }
            227 => vec![Step::Focus(false)],
            230 if parts[0] != "replace-button" => vec![Step::ReplaceBegin(parts[0] == "replace-copy")],
            250 if parts[0] != "replace-button" => world
                .objects
                .index_of_uuid(&super::replace::demo::id(super::replace::demo::SOURCE))
                .map(|i| vec![Step::ReplacePick(i)])
                .unwrap_or_default(),
            270 if matches!(parts[0], "replace-run" | "replace-copy") => vec![Step::ReplaceApply],
            _ => Vec::new(),
        };
    }
    let (dx, dy) = (num(h + 1).unwrap_or(120.0), num(h + 2).unwrap_or(0.0));
    let edge = (t == Tool::Edit && m == EditMode::Move)
        .then(|| std::env::var("AURORA_DEMO_BUILD_EDGE").ok())
        .flatten()
        .and_then(|v| match v.as_str() {
            "left" => Some((1.0, y_start(tool))),
            "right" => Some((tool.cam.width - 1.0, y_start(tool))),
            "top" => Some((x_start(tool), 1.0)),
            "bottom" => Some((x_start(tool), tool.cam.height - 1.0)),
            _ => None,
        });
    // The close view animates for up to one second. A press while it is
    // moving can miss the handle by the time the asynchronous pick returns.
    let frame = if parts[0].starts_with("invisible-") && frame >= 250 {
        if frame < 330 {
            return Vec::new();
        }
        frame - 80
    } else {
        frame
    };
    match frame {
        215 => vec![Step::Open(t, m, land)],
        280 if parts[0] == "material-deselect" => vec![Step::CloseEditor],
        220 if object.is_some() && parts[0] == "copy-no-rights" => {
            object.into_iter().flat_map(|idx| [Step::NoCopy(idx), Step::Select(idx)]).collect()
        }
        220 if object.is_some() => object.into_iter().map(Step::Select).collect(),
        230 if bp_alpha_demo() => vec![Step::TransparentDiffuse],
        220 => vec![Step::Cursor(x, y), Step::Press],
        // land brush / selection: held (land: no release), others released
        226 if t != Tool::Land => vec![Step::Release],
        227 if t == Tool::Edit => match std::env::var("AURORA_DEMO_BUILD_FOCUS").as_deref() {
            Ok("off") => vec![Step::Focus(false)],
            Ok("on") => vec![Step::Focus(true)],
            _ if cycle => vec![Step::Focus(false)],
            _ => Vec::new(),
        },
        240 if cycle => {
            let mut steps = vec![Step::Linked(parts[0] == "cycle-linked")];
            steps.extend(object.into_iter().map(Step::Select));
            steps
        }
        250 if cycle => object
            .and_then(|idx| crate::scene::Scene::object_transform(world, idx, Instant::now(), 0))
            .and_then(|(p, _, _)| tool.cam.project_px(p))
            .map(|(x, y)| vec![Step::Cursor(x, y)])
            .unwrap_or_default(),
        260 | 270 if cycle => vec![Step::Wheel(-1.0)],
        280 if cycle => vec![Step::Wheel(1.0)],
        // a second round seconds later, so the perf summary's per-second
        // laps separate the cold traces (first round) from the warm ones;
        // only the select-traces fixture asks for it, so the other cycle
        // demos keep their three-step sequence
        900 | 920 if cycle && std::env::var_os("AURORA_DEMO_SELECT_TRACES").is_some() => vec![Step::Wheel(-1.0)],
        940 if cycle && std::env::var_os("AURORA_DEMO_SELECT_TRACES").is_some() => vec![Step::Wheel(1.0)],
        235 if matches!(parts[0], "select" | "select-join") => vec![Step::Cursor(x + dx, y + dy)],
        235 if parts[0].starts_with("invisible-") => vec![Step::CloseView],
        240 if matches!(parts[0], "select" | "select-join") => vec![Step::Release],
        250 => match handle.and_then(|h| handle_px(tool, world, s, h)) {
            Some((hx, hy)) => {
                log::info!("demo build: grabbing {:?} at {hx:.0},{hy:.0}", handle);
                // `copy`: Shift held from the press on, a shift-drag copy
                let shift = matches!(parts[0], "copy" | "copy-no-rights").then_some(Step::Shift(true));
                shift.into_iter().chain([Step::Cursor(hx, hy), Step::Press]).collect()
            }
            None => Vec::new(),
        },
        // what the drag left, for a restriction arriving during it
        // a shift-drag copy is let go, and what stays selected logged
        292 if handle.is_some() && matches!(parts[0], "copy" | "copy-no-rights") => vec![Step::Release, Step::Shift(false)],
        251 | 275 | 300 if handle.is_some() => {
            log::info!(
                "demo build: frame {frame} drag={} selection={:?} position={:?}",
                tool.manip.drag.is_some(),
                tool.selection.iter().map(|k| k.local_id).collect::<Vec<_>>(),
                object.and_then(|idx| world.objects.get(idx)).map(|o| o.position),
            );
            if frame == 300 || tool.manip.drag.is_none() {
                return Vec::new();
            }
            let k = (frame - 250) as f32 / 40.0;
            vec![Step::Cursor(x_start(tool) + dx * k, y_start(tool) + dy * k)]
        }
        251..=290 if handle.is_some() && tool.manip.drag.is_some() => {
            let k = (frame - 250) as f32 / 40.0;
            let (ex, ey) = edge.unwrap_or((x_start(tool) + dx, y_start(tool) + dy));
            vec![Step::Cursor(
                x_start(tool) + (ex - x_start(tool)) * k,
                y_start(tool) + (ey - y_start(tool)) * k,
            )]
        }
        291..=350 if edge.is_some() && tool.manip.drag.is_some() => {
            let (x, y) = edge.unwrap_or_default();
            vec![Step::Cursor(x, y)]
        }
        351 if edge.is_some() => vec![Step::Release],
        _ => Vec::new(),
    }
}

/// `AURORA_DEMO_BUILD_TAB=texture:bp-alpha`: the texture tab only, as
/// `apply_tab` reads it.
fn bp_alpha_demo() -> bool {
    std::env::var("AURORA_DEMO_BUILD_TAB").is_ok_and(|value| is_bp_alpha_tab(&value))
}

/// `AURORA_DEMO_BUILD_TAB=texture:<wanted>`.
pub(super) fn texture_tab_demo(wanted: &str) -> bool {
    std::env::var("AURORA_DEMO_BUILD_TAB").is_ok_and(|value| is_texture_tab(&value, wanted))
}

fn is_bp_alpha_tab(value: &str) -> bool {
    is_texture_tab(value, "bp-alpha")
}

fn is_texture_tab(value: &str, wanted: &str) -> bool {
    let head = value.split('+').next().unwrap_or("");
    head.split_once(':')
        .is_some_and(|(tab, sub)| tab.trim() == "texture" && sub.trim() == wanted)
}

fn x_start(tool: &BuildTool) -> f32 {
    tool.manip.drag.as_ref().map(|d| d.start_cursor.0).unwrap_or(0.0)
}

fn y_start(tool: &BuildTool) -> f32 {
    tool.manip.drag.as_ref().map(|d| d.start_cursor.1).unwrap_or(0.0)
}

/// Two synthetic prims with different ObjectUpdate owner availability, as a
/// rezzed mesh and new cubes can have. Selection properties supply both owners.
pub fn link_setup(world: &mut World, tool: &mut BuildTool, settings: &BuildSettings, denied: bool) {
    let Some(handle) = world.main_region else { return };
    let mut objects = Vec::new();
    for (local_id, offset, scale) in [
        (99750, Vec3::new(5.0, 0.0, 1.5), Vec3::ONE),
        (99751, Vec3::new(6.0, 0.0, 1.5), Vec3::new(0.25, 5.0, 3.0)),
    ] {
        let mut update = crate::demo::action_avatar(false);
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        update.local_id = local_id;
        update.full_id = crate::demo::action_id(local_id);
        update.parent_id = 0;
        update.position = world.agent.position + offset;
        update.scale = scale;
        update.owner_id = if local_id == 99750 { uuid::Uuid::nil() } else { world.agent_id };
        update.extra = Default::default();
        update.update_flags = crate::ui::context::flags::OBJECT_MOVE | crate::ui::context::flags::OBJECT_YOU_OWNER;
        if !denied || local_id == 99751 {
            update.update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
        }
        objects.push(update);
    }
    world.apply(aurora_net::NetEvent::ObjectUpdates { handle, objects });
    tool.deselect_all(world);
    for id in [99750, 99751] {
        if let Some(index) = world.objects.index_of_uuid(&crate::demo::action_id(id)) {
            tool.click_select(world, settings, Some(index), id == 99751);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cycle_objects_only_join_demos_that_use_them() {
        use super::uses_cycle_objects;
        assert!(uses_cycle_objects("cycle-linked,1,2"));
        assert!(uses_cycle_objects("rect-ctrl,object:99614"));
        assert!(uses_cycle_objects("rect,1,2, keep:99610"));
        assert!(!uses_cycle_objects("rect-ctrl,object:996140"));
        assert!(!uses_cycle_objects("create,object:99614"));
    }

    #[test]
    fn the_demo_pictures_are_listed_once_when_added_twice() {
        use crate::world::inventory::{FetchState, Folder};
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let root = uuid::Uuid::from_u128(1);
        world.inventory.root = root;
        world.inventory.folders.insert(
            root,
            Folder {
                info: aurora_net::inventory::InvFolder {
                    id: root,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        let listed = |world: &crate::world::World| {
            let folders = world.inventory.folders.iter();
            let mut listed: Vec<_> = folders.map(|(id, f)| (*id, f.children.clone(), f.items.clone())).collect();
            listed.sort();
            listed
        };
        super::texture_inventory(&mut world);
        let once = listed(&world);
        assert_eq!(world.inventory.folders[&root].children.len(), 1);
        super::texture_inventory(&mut world);
        assert_eq!(listed(&world), once);
    }

    /// A region without CreateTaskInventoryItem still gives materials.
    #[test]
    fn each_demo_capability_is_given_on_its_own() {
        for contents in [false, true] {
            for materials in [false, true] {
                let caps = super::super::demo_sim::caps_with(contents, materials);
                let given = |name: &str| caps.iter().any(|(cap, _)| cap == name);
                assert_eq!(
                    given(crate::build::contents::CREATE_TASK_ITEM_CAP),
                    contents,
                    "materials: {materials}"
                );
                assert_eq!(given("RenderMaterials"), materials, "contents: {contents}");
            }
        }
    }

    #[test]
    fn bp_alpha_needs_the_texture_tab() {
        assert!(super::is_bp_alpha_tab("texture:bp-alpha"));
        assert!(super::is_bp_alpha_tab(" texture : bp-alpha +grid"));
        assert!(!super::is_bp_alpha_tab("general:bp-alpha"));
        assert!(!super::is_bp_alpha_tab("texture:bp"));
        assert!(!super::is_bp_alpha_tab("general+texture:bp-alpha"));
    }
}
