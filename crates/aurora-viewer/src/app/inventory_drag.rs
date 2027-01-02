// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llinventory/llpermissions.cpp, llinventory/llpermissions.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/lltooldraganddrop.cpp, newview/lltooldraganddrop.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, @rez and @interact on drops)
//   newview/fscommon.cpp, newview/fscommon.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Behaviour reference: LLToolDragAndDrop::{pick,dad3dRezObjectOnLand,
//! dad3dRezObjectOnObject,dad3dRezFromObjectOnLand,dad3dRezFromObjectOnObject,
//! dropObject,willObjectAcceptInventory} and FSCommon::getGroupForRezzing
//! (Firestorm indra/newview, LGPL 2.1).
//! Aurora owns the input, geometry queries and command preparation; what
//! goes into an object's contents is decided by `build::contents_drop`.

use super::*;
pub(super) use crate::build::contents_drop::target_allowed;
use crate::build::contents_drop::{self, Target, copyable};
use crate::build::task_inventory::TransferRequest;
use crate::ui::inventory::task_drop::TaskDrag;
use crate::ui::inventory::{InvDrag, NotecardDrag};
use crate::world::inventory::{Inventory, actions as rules};
use aurora_net::build::BuildCmd;
use aurora_net::inventory::{
    InvItem,
    rez::{FromNotecard, RezInventory},
};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct InventoryDrag {
    candidates: Vec<usize>,
    ray: Option<(Vec3, Vec3)>,
    checked: Option<Instant>,
    surface: Option<(Vec3, Option<usize>)>,
    /// whether the object under the pointer takes the cargo into its contents
    contents: contents_drop::PlanCheck,
    pub cursor: Option<egui::CursorIcon>,
    /// another resident is this pass's target (`avatar_give_input`)
    pub giving: bool,
}

impl InventoryDrag {
    /// The surface under the pointer (`pointer` in pixels), asked again
    /// when the ray moves, every 100 ms and on release. On a HUD the point
    /// is in HUD space: nothing rezzes there, only the prim counts.
    fn refresh_surface(
        &mut self,
        scene: &crate::scene::Scene,
        world: &World,
        far: f32,
        ray: (Vec3, Vec3),
        pointer: (f32, f32),
        released: bool,
    ) {
        if released || self.ray != Some(ray) || self.checked.is_none_or(|at| at.elapsed() >= Duration::from_millis(100)) {
            // LLViewerWindow::cursorIntersect looks at our HUDs before the
            // world, and LLToolDragAndDrop::pick keeps them as objects.
            self.surface = match scene.hud_drop_pick(world, pointer) {
                Some((idx, point)) => Some((point, Some(idx))),
                None => scene.inventory_surface(world, ray, far, &mut self.candidates),
            };
            self.ray = Some(ray);
            self.checked = Some(Instant::now());
        }
    }
}

pub(super) struct InventoryDrop {
    command: BuildCmd,
    consume: Option<Uuid>,
    selected: bool,
}

/// A drop an RLVa restriction refuses: the cursor says so, nothing else
/// does (ACCEPT_NO_LOCKED, lltooldraganddrop.cpp).
const RLVA_LOCKED: &str = "rlva-locked";

fn reason_text(reason: &str) -> &'static str {
    match reason {
        "portal-invalid" => aurora_i18n::tr!("portal-invalid"),
        "portal-landmark-unavailable" => aurora_i18n::tr!("portal-landmark-unavailable"),
        "rez-task-single" => aurora_i18n::tr!("rez-task-single"),
        "rez-task-denied" => aurora_i18n::tr!("rez-task-denied"),
        "rez-notecard-unsaved" => aurora_i18n::tr!("rez-notecard-unsaved"),
        _ => contents_drop::reason_text(reason),
    }
}

fn portal_support(world: &World, surface: (Vec3, Option<usize>)) -> Result<(), &'static str> {
    if let Some(idx) = surface.1 {
        contents_drop::surface_allowed(world, idx)?;
    }
    let center = surface.0 + Vec3::Z * crate::world::portals::HEIGHT;
    if !center.is_finite()
        || !(0.0..=4096.0).contains(&center.z)
        || world
            .main()
            .is_none_or(|region| !crate::world::portals::fits_region(center, [region.heightmap.size_x, region.heightmap.size_y]))
    {
        return Err("portal-invalid");
    }
    Ok(())
}

#[cfg(test)]
fn original(world: &World, id: Uuid) -> Result<&InvItem, &'static str> {
    cargo(world, id, false)
}
fn cargo(world: &World, id: Uuid, contents: bool) -> Result<&InvItem, &'static str> {
    let inv = &world.inventory;
    if inv.in_folder_type(id, 53) {
        return Err("rez-marketplace");
    }
    let original = inv
        .items
        .get(&id)
        .filter(|it| !matches!(it.asset_type, 24 | 25))
        .map(|it| it.id)
        .or_else(|| rules::original(inv, id))
        .ok_or("rez-incomplete")?;
    let item = inv
        .items
        .get(&original)
        .filter(|it| it.asset_type == 6 || contents)
        .ok_or("rez-object-only")?;
    if inv.in_folder_type(original, 53) {
        return Err("rez-marketplace");
    }
    let avatar = world.objects.index_of_uuid(&world.agent_id).and_then(|idx| world.objects.get(idx));
    let Some(avatar) = avatar.filter(|_| world.movement_complete) else {
        return Err("rez-incomplete");
    };
    if world
        .objects
        .children_of(&avatar.key)
        .iter()
        .filter_map(|&idx| world.objects.get(idx))
        .any(|o| o.attachment_item_id() == Some(original))
    {
        return Err("rez-worn");
    }
    Ok(item)
}

fn remove_on_rez(inv: &Inventory, item: &InvItem, agent: Uuid, on_object: bool) -> bool {
    !copyable(item, agent) || (on_object && inv.in_folder_type(item.id, 14))
}

/// The avatar an object is, or is worn by: an attachment counts as its
/// wearer (LLVOAvatar::findAvatarFromAttachment).
pub(super) fn wearer(world: &World, idx: usize) -> Option<usize> {
    let mut current = idx;
    for _ in 0..64 {
        let o = world.objects.get(current)?;
        if o.is_avatar() {
            return Some(current);
        }
        if o.parent_id == 0 {
            return None;
        }
        current = world.objects.parent_of(o)?;
    }
    None
}

fn prepare(
    world: &World,
    id: Uuid,
    eye: Vec3,
    surface: (Vec3, Option<usize>),
    ctrl: bool,
    selected: bool,
    under_land: bool,
) -> Result<InventoryDrop, &'static str> {
    let (point, target) = surface;
    let item = cargo(world, id, target.is_some())?;
    // Over an object, Ctrl puts an object into its contents; the other
    // items go there without it (dad3dUpdateInventory, dad3dRezScript).
    let contents = target.is_some() && (ctrl || item.asset_type != 6);
    if !contents && item.asset_type != 6 {
        return Err("rez-object-only");
    }
    if !point.is_finite() || !eye.is_finite() {
        return Err("rez-no-surface");
    }
    if let Some(idx) = target {
        support_allowed(world, idx, item, contents)?;
        if contents {
            let drop = contents_drop::plan(world, &[id], idx, ctrl, Target::World)?
                .pop()
                .ok_or("rez-contents-denied")?;
            return Ok(InventoryDrop {
                command: drop.command,
                consume: drop.consume,
                selected: false,
            });
        }
    }
    let (handle, offset) = region_at(world, point)?;
    let remove = remove_on_rez(&world.inventory, item, world.agent_id, target.is_some());
    let source_folder = if rules::library(&world.inventory, item.id) || world.inventory.in_folder_type(item.id, 14) {
        Uuid::nil()
    } else {
        item.parent
    };
    Ok(InventoryDrop {
        command: BuildCmd::RezInventory(Box::new(RezInventory {
            handle,
            group: world.group_for_rez(under_land),
            item: item.clone(),
            ray_start: eye - offset,
            ray_end: point - offset,
            target: target.and_then(|idx| world.objects.get(idx)).map_or(Uuid::nil(), |o| o.full_id),
            selected,
            remove,
            source_folder,
            from_task: Uuid::nil(),
            notecard: None,
        })),
        consume: remove.then_some(item.id),
        selected,
    })
}

/// `target_allowed` for an inventory item held over the prim `idx`: our own
/// HUD takes contents, never an object to rez. Stricter than Firestorm,
/// which sends that RezObject with a ray in HUD space.
fn support_allowed(world: &World, idx: usize, item: &InvItem, contents: bool) -> Result<(), &'static str> {
    if contents_drop::own_hud(world, idx) {
        // `plan` asks the rest
        return if contents { Ok(()) } else { Err("rez-hold-ctrl") };
    }
    target_allowed(world, idx, item, false)
}

/// The prim whose contents take the selection `ids` held over `target` (none
/// over the land). LLToolDragAndDrop::pick asks every entry and one refusal
/// refuses them all: a single object that @rez or @interact keeps
/// (dad3dRezObjectOnObject, dad3dRezObjectOnLand) locks the whole selection.
/// The other entries ask neither, and a folder does not either, whatever it
/// holds (dad3dUpdateInventoryCategory). Asked every time, apart from the
/// plan's cache: a restriction may come or go while the cargo is held.
fn selection_target(
    world: &World,
    plan: &mut contents_drop::PlanCheck,
    ids: &[Uuid],
    target: Option<usize>,
    ctrl: bool,
) -> Result<usize, &'static str> {
    if let Some(idx) = target.filter(|&idx| !contents_drop::own_hud(world, idx)) {
        contents_drop::surface_allowed(world, idx)?;
    }
    let object = ids
        .iter()
        .any(|id| world.inventory.items.get(id).is_some_and(|item| item.asset_type == 6));
    if object && !world.rlva_can_rez(target.filter(|_| ctrl)) {
        return Err(RLVA_LOCKED);
    }
    // the land rezzes a single object
    let idx = target.ok_or(if ctrl { "rez-no-surface" } else { "rez-hold-ctrl" })?;
    plan.check(world, ids, idx, ctrl, Target::World)?;
    Ok(idx)
}

/// The region under the world point `point`, and its offset.
fn region_at(world: &World, point: Vec3) -> Result<(aurora_net::types::RegionHandle, Vec3), &'static str> {
    world
        .regions
        .values()
        .find_map(|r| {
            let offset = world.region_offset(r.handle)?;
            let local = point - offset;
            (local.x >= 0.0 && local.y >= 0.0 && local.x < r.heightmap.size_x as f32 && local.y < r.heightmap.size_y as f32)
                .then_some((r.handle, offset))
        })
        .ok_or("rez-no-surface")
}

/// Whether the rows dragged out of an object's contents rez where they are
/// held: a single object the rule lets out (`rules::task_rez_allowed`),
/// over the land or over an object without Ctrl. dragOrDrop3D rezzes a
/// single entry; with Ctrl over an object the drop would go into its
/// contents, which the Legacy Viewer refuses from another object
/// (dad3dRezFromObjectOnObject, SL-22177).
fn task_cargo<'a>(world: &World, cargo: &'a TaskDrag, target: Option<usize>, ctrl: bool) -> Result<&'a TransferRequest, &'static str> {
    let [request] = &cargo.requests[..] else {
        return Err("rez-task-single");
    };
    let item = &request.item;
    if item.is_folder || item.asset_type != 6 {
        return Err("rez-object-only");
    }
    if item.parent_id != request.object || world.objects.index_of_uuid(&request.object).is_none() {
        return Err("rez-incomplete");
    }
    if !rules::task_rez_allowed(item, world.agent_id, world.groups.active) {
        return Err("rez-task-denied");
    }
    if let Some(idx) = target {
        contents_drop::surface_allowed(world, idx)?;
        if ctrl {
            return Err("rez-contents-denied");
        }
    }
    Ok(request)
}

/// RezObject for an object of an object's contents (dropObject with
/// `from_task_inventory`): FromTaskID names the object, the item keeps its
/// contents folder, and it stays in the contents. dropObject still sets
/// RemoveItem when the agent may copy it only through its group
/// (allowCopyBy without a group); the simulator decides then.
fn prepare_task(
    world: &World,
    cargo: &TaskDrag,
    eye: Vec3,
    surface: (Vec3, Option<usize>),
    ctrl: bool,
    selected: bool,
    under_land: bool,
) -> Result<InventoryDrop, &'static str> {
    let (point, target) = surface;
    let request = task_cargo(world, cargo, target, ctrl)?;
    if !point.is_finite() || !eye.is_finite() {
        return Err("rez-no-surface");
    }
    let (handle, offset) = region_at(world, point)?;
    let item = request.item.to_inv_item().ok_or("rez-incomplete")?;
    Ok(InventoryDrop {
        command: BuildCmd::RezInventory(Box::new(RezInventory {
            handle,
            group: world.group_for_rez(under_land),
            ray_start: eye - offset,
            ray_end: point - offset,
            target: target.and_then(|idx| world.objects.get(idx)).map_or(Uuid::nil(), |o| o.full_id),
            selected,
            remove: rules::task_agent_mask(&request.item, world.agent_id) & rules::COPY == 0,
            source_folder: item.parent,
            from_task: request.object,
            notecard: None,
            item,
        })),
        consume: None,
        selected,
    })
}

/// Whether an object embedded in a notecard rezzes where it is held
/// (dad3dRezObjectOnLand, dad3dRezObjectOnObject with SOURCE_NOTECARD): an
/// object, on the land or on an object without Ctrl; with Ctrl the drop
/// would go into the object's contents, which the Legacy Viewer refuses from
/// a notecard (SL-22177).
fn notecard_cargo(world: &World, item: &InvItem, target: Option<usize>, ctrl: bool) -> Result<(), &'static str> {
    if item.asset_type != 6 {
        return Err("rez-object-only");
    }
    if !world.movement_complete || world.objects.index_of_uuid(&world.agent_id).is_none() {
        return Err("rez-incomplete");
    }
    if let Some(idx) = target {
        contents_drop::surface_allowed(world, idx)?;
        if ctrl {
            return Err("rez-contents-denied");
        }
    }
    Ok(())
}

/// RezObjectFromNotecard for an object embedded in a notecard (dropObject,
/// SOURCE_NOTECARD): the notecard and the object that holds it name the
/// item, which the simulator copies out of the notecard. RemoveItem when the
/// agent may not copy it (allowCopyBy); nothing leaves the agent's inventory.
#[allow(clippy::too_many_arguments)]
fn prepare_notecard(
    world: &World,
    item: &InvItem,
    from: FromNotecard,
    eye: Vec3,
    surface: (Vec3, Option<usize>),
    ctrl: bool,
    selected: bool,
    under_land: bool,
) -> Result<InventoryDrop, &'static str> {
    let (point, target) = surface;
    notecard_cargo(world, item, target, ctrl)?;
    if !point.is_finite() || !eye.is_finite() {
        return Err("rez-no-surface");
    }
    let (handle, offset) = region_at(world, point)?;
    Ok(InventoryDrop {
        command: BuildCmd::RezInventory(Box::new(RezInventory {
            handle,
            group: world.group_for_rez(under_land),
            item: item.clone(),
            ray_start: eye - offset,
            ray_end: point - offset,
            target: target.and_then(|idx| world.objects.get(idx)).map_or(Uuid::nil(), |o| o.full_id),
            selected,
            remove: !copyable(item, world.agent_id),
            source_folder: Uuid::nil(),
            from_task: Uuid::nil(),
            notecard: Some(from),
        })),
        consume: None,
        selected,
    })
}

impl App {
    /// Run inside the UI pass, after all windows: egui clears released cargo
    /// at end-pass. Wants-pointer stays true during a drag from a widget;
    /// only the actual destination area decides whether the world gets it.
    pub(super) fn inventory_drag_input(&mut self, ctx: &egui::Context, renderer: &Renderer) -> Vec<InventoryDrop> {
        self.inventory_drag.cursor = ui::inventory::task_drop::cursor(ctx).or_else(|| ui::inventory::drag::cursor(ctx));
        ui::inventory::drag::badge(ctx, &self.palette);
        ui::places::drag::ghost(ctx, &self.palette);
        let place_drag = egui::DragAndDrop::has_payload_of_type::<ui::places::drag::PlaceDrag>(ctx);
        let task_drag = egui::DragAndDrop::has_payload_of_type::<TaskDrag>(ctx);
        let notecard_drag = egui::DragAndDrop::has_payload_of_type::<NotecardDrag>(ctx);
        if ui::inventory::drag::carried_count(ctx).is_none() && !place_drag && !task_drag && !notecard_drag {
            self.inventory_drag.checked = None;
        }
        // an item held over a place of the bars that makes it a button
        // (`ui::toolbar::items`): the drop is theirs, the avatar behind gets
        // nothing
        let give = if ui::toolbar::items::claims(ctx) {
            None
        } else {
            self.avatar_give_input(ctx, renderer)
        };
        self.inventory_drag.giving = give.is_some();
        self.scene.mark_give_target(&self.world, give);
        if give.is_some() || !matches!(self.screen, Screen::World) || self.world.teleporting || self.exit_prompt.open {
            return Vec::new();
        }
        if egui::DragAndDrop::payload::<ui::places::drag::PlaceDrag>(ctx).is_some_and(|cargo| cargo.target.item().is_none()) {
            self.location_portal_input(ctx, renderer);
            return Vec::new();
        }
        if task_drag {
            self.task_drag_input(ctx, renderer).into_iter().collect()
        } else if notecard_drag {
            self.notecard_drag_input(ctx, renderer).into_iter().collect()
        } else if egui::DragAndDrop::has_payload_of_type::<InvDrag>(ctx) || place_drag {
            self.item_drag_input(ctx, renderer).into_iter().collect()
        } else if ui::toolbar::items::claims(ctx) {
            Vec::new()
        } else {
            self.selection_drag_input(ctx, renderer)
        }
    }

    /// A selection of several entries, or a folder, dragged over the world:
    /// only an object's contents take it, with Ctrl when it holds objects,
    /// textures, materials or folders (LLToolDragAndDrop::dragOrDrop3D: rez
    /// and folders accept a single entry, contents accept many).
    fn selection_drag_input(&mut self, ctx: &egui::Context, renderer: &Renderer) -> Vec<InventoryDrop> {
        let Some(ids) = ui::inventory::drag::carried_ids(ctx) else {
            return Vec::new();
        };
        if !ui::inventory::drag::over_world(ctx) {
            return Vec::new();
        }
        let Some((pos, released, ctrl)) = ctx.input(|i| {
            Some((
                i.pointer.interact_pos()?,
                i.pointer.button_released(egui::PointerButton::Primary),
                i.modifiers.ctrl,
            ))
        }) else {
            return Vec::new();
        };
        let ppp = ctx.pixels_per_point();
        let Some(ray) = renderer.cursor_ray(pos.x * ppp, pos.y * ppp) else {
            return Vec::new();
        };
        self.inventory_drag.refresh_surface(
            &self.scene,
            &self.world,
            self.settings.draw_distance,
            ray,
            (pos.x * ppp, pos.y * ppp),
            released,
        );
        let target = self.inventory_drag.surface.and_then(|(_, idx)| idx);
        let result = selection_target(&self.world, &mut self.inventory_drag.contents, &ids, target, ctrl);
        self.inventory_drag.cursor = Some(if result.is_ok() {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::NotAllowed
        });
        let outline = result.ok().and_then(|idx| self.contents_outline(idx));
        self.scene.mark_give_target(&self.world, outline);
        if !released {
            return Vec::new();
        }
        egui::DragAndDrop::clear_payload(ctx);
        self.scene.mark_give_target(&self.world, None);
        // Checked again on release: the cached answer may be a few frames old.
        let result = result.and_then(|idx| contents_drop::plan(&self.world, &ids, idx, ctrl, Target::World));
        log::debug!(
            "inventory selection drop: {} entries, ctrl={ctrl}, {:?}",
            ids.len(),
            result.as_ref().map(Vec::len)
        );
        match result {
            Ok(drops) => {
                self.inventory_ui.release_world_drag_focus(ctx);
                drops
                    .into_iter()
                    .map(|drop| InventoryDrop {
                        command: drop.command,
                        consume: drop.consume,
                        selected: false,
                    })
                    .collect()
            }
            Err(RLVA_LOCKED) => Vec::new(),
            Err(reason) => {
                self.inventory_ui.message = reason_text(reason).into();
                self.world
                    .system_notice(reason_text(reason), crate::world::notice_topics::Topic::Items);
                Vec::new()
            }
        }
    }

    /// Rows of an object's contents dragged over the world: a single object
    /// rezzes on the land or on an object (`prepare_task`). Over the windows,
    /// the inventory folders keep the cargo (`task_drop::target`).
    fn task_drag_input(&mut self, ctx: &egui::Context, renderer: &Renderer) -> Option<InventoryDrop> {
        let cargo = egui::DragAndDrop::payload::<TaskDrag>(ctx)?;
        if !ui::inventory::drag::over_world(ctx) {
            return None;
        }
        let (pos, released, ctrl) = ctx.input(|i| {
            Some((
                i.pointer.interact_pos()?,
                i.pointer.button_released(egui::PointerButton::Primary),
                i.modifiers.ctrl,
            ))
        })?;
        let ppp = ctx.pixels_per_point();
        let ray = renderer.cursor_ray(pos.x * ppp, pos.y * ppp)?;
        self.inventory_drag.refresh_surface(
            &self.scene,
            &self.world,
            self.settings.draw_distance,
            ray,
            (pos.x * ppp, pos.y * ppp),
            released,
        );
        let surface = self.inventory_drag.surface;
        let check = surface
            .ok_or("rez-no-surface")
            .and_then(|(_, target)| task_cargo(&self.world, &cargo, target, ctrl).map(|_| ()));
        self.inventory_drag.cursor = Some(if check.is_ok() {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::NotAllowed
        });
        if !released {
            return None;
        }
        egui::DragAndDrop::clear_payload(ctx);
        let result = check.and_then(|()| {
            prepare_task(
                &self.world,
                &cargo,
                self.camera.position,
                surface.ok_or("rez-no-surface")?,
                ctrl,
                self.build.open,
                self.settings.build.rez_under_land_group,
            )
        });
        log::debug!("contents drop on the world: ctrl={ctrl}, {:?}", result.as_ref().err());
        match result {
            Ok(drop) => Some(drop),
            Err(reason) => {
                self.world
                    .system_notice(reason_text(reason), crate::world::notice_topics::Topic::Items);
                None
            }
        }
    }

    /// The object a notecard's drag carries, and where it comes from: the
    /// notecard, and the object whose contents hold it (nil for the
    /// agent's inventory). The notecard must be saved with it: the
    /// simulator only knows the saved items (stricter than the Legacy
    /// Viewer, which sends the drag and lets the simulator fail).
    fn notecard_cargo(&mut self, cargo: NotecardDrag) -> Result<(InvItem, FromNotecard), &'static str> {
        let object = self
            .task_notecards
            .iter()
            .find(|(_, d)| d.state.ui_id == cargo.editor)
            .map_or(Uuid::nil(), |((object, _), _)| *object);
        let st = self
            .document_state(cargo.editor)
            .filter(|st| st.preview == Some(cargo.notecard))
            .ok_or("rez-incomplete")?;
        let attachment = st
            .preview_source
            .as_ref()
            .and_then(|source| source.attachment(cargo.marker))
            .ok_or("rez-incomplete")?;
        if st.save_pending || !attachment.saved {
            return Err("rez-notecard-unsaved");
        }
        Ok((
            attachment.item.clone(),
            FromNotecard {
                notecard: cargo.notecard,
                object,
            },
        ))
    }

    /// An object dragged out of an open notecard: it rezzes on the land or
    /// on an object (`prepare_notecard`).
    fn notecard_drag_input(&mut self, ctx: &egui::Context, renderer: &Renderer) -> Option<InventoryDrop> {
        let cargo = *egui::DragAndDrop::payload::<NotecardDrag>(ctx)?;
        if !ui::inventory::drag::over_world(ctx) {
            return None;
        }
        let (pos, released, ctrl) = ctx.input(|i| {
            Some((
                i.pointer.interact_pos()?,
                i.pointer.button_released(egui::PointerButton::Primary),
                i.modifiers.ctrl,
            ))
        })?;
        let ppp = ctx.pixels_per_point();
        let ray = renderer.cursor_ray(pos.x * ppp, pos.y * ppp)?;
        self.inventory_drag.refresh_surface(
            &self.scene,
            &self.world,
            self.settings.draw_distance,
            ray,
            (pos.x * ppp, pos.y * ppp),
            released,
        );
        let surface = self.inventory_drag.surface;
        let cargo = self.notecard_cargo(cargo);
        let check = cargo
            .as_ref()
            .map_err(|reason| *reason)
            .and_then(|(item, _)| notecard_cargo(&self.world, item, surface.ok_or("rez-no-surface")?.1, ctrl));
        self.inventory_drag.cursor = Some(if check.is_ok() {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::NotAllowed
        });
        if !released {
            return None;
        }
        egui::DragAndDrop::clear_payload(ctx);
        let result = check.and(cargo).and_then(|(item, from)| {
            prepare_notecard(
                &self.world,
                &item,
                from,
                self.camera.position,
                surface.ok_or("rez-no-surface")?,
                ctrl,
                self.build.open,
                self.settings.build.rez_under_land_group,
            )
        });
        log::debug!("notecard object drop on the world: ctrl={ctrl}, {:?}", result.as_ref().err());
        match result {
            Ok(drop) => Some(drop),
            Err(reason) => {
                self.world
                    .system_notice(reason_text(reason), crate::world::notice_topics::Topic::Items);
                None
            }
        }
    }

    /// The linkset outlined while a drop would go into the prim `idx`'s
    /// contents (LLSelectMgr::highlightObjectAndFamily in dragOrDrop3D).
    fn contents_outline(&self, idx: usize) -> Option<usize> {
        contents_drop::linkset(&self.world, idx).map(|(root, _)| root)
    }

    /// History and directory places carry locations, never items to rez or give.
    fn location_portal_input(&mut self, ctx: &egui::Context, renderer: &Renderer) {
        let Some(drag) = ui::places::drag::location_world_drag(ctx) else {
            return;
        };
        let ppp = ctx.pixels_per_point();
        let Some(ray) = renderer.cursor_ray(drag.position.x * ppp, drag.position.y * ppp) else {
            return;
        };
        self.inventory_drag.refresh_surface(
            &self.scene,
            &self.world,
            self.settings.draw_distance,
            ray,
            (drag.position.x * ppp, drag.position.y * ppp),
            drag.released,
        );
        super::portals::landmark::preview(ctx, &self.palette, drag.position);
        let result = self
            .inventory_drag
            .surface
            .ok_or("rez-no-surface")
            .and_then(|surface| portal_support(&self.world, surface).map(|()| surface.0));
        self.inventory_drag.cursor = Some(if result.is_ok() {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::NotAllowed
        });
        if drag.released {
            egui::DragAndDrop::clear_payload(ctx);
            match result {
                Ok(point) => {
                    self.queue_location_portal(drag.target, point);
                    self.inventory_ui.release_world_drag_focus(ctx);
                }
                Err(reason) => self.portal_drop_notice(reason),
            }
        }
    }

    /// One inventory item dragged over the world: rezzed, put into an
    /// object's contents, or a landmark turned into a portal.
    fn item_drag_input(&mut self, ctx: &egui::Context, renderer: &Renderer) -> Option<InventoryDrop> {
        if egui::DragAndDrop::payload::<InvDrag>(ctx)
            .is_some_and(|drag| crate::ui::texture_library::catalogue::resource(&self.world.inventory, drag.0).is_some())
        {
            return None;
        }
        let drag = ui::inventory::world_drag(ctx)?;
        let (pos, released, ctrl) = (drag.position, drag.released, drag.ctrl);
        let ppp = ctx.pixels_per_point();
        let ray = renderer.cursor_ray(pos.x * ppp, pos.y * ppp)?;
        let started = Instant::now();
        let landmark = !ctrl && super::portals::landmark::cargo(&self.world.inventory, drag.item).is_some();
        if landmark {
            super::portals::landmark::preview(ctx, &self.palette, pos);
        }
        let item = if landmark {
            super::portals::landmark::cargo(&self.world.inventory, drag.item).ok_or("portal-landmark-unavailable")
        } else {
            cargo(&self.world, drag.item, true)
        };
        if item.is_ok() {
            self.inventory_drag.refresh_surface(
                &self.scene,
                &self.world,
                self.settings.draw_distance,
                ray,
                (pos.x * ppp, pos.y * ppp),
                released,
            );
        }
        let mut outline = None;
        let result = item.and_then(|item| {
            let surface = self.inventory_drag.surface.ok_or("rez-no-surface")?;
            let contents = !landmark && surface.1.is_some() && (ctrl || item.asset_type != 6);
            // Avoid cloning inventory metadata in the frame loop.
            if let Some(idx) = surface.1 {
                // a landmark's portal has its own rule (`portal_support`)
                support_allowed(&self.world, idx, item, contents || landmark)?;
            }
            // LLToolDragAndDrop::dad3dRezObjectOnLand and
            // dad3dRezObjectOnObject: ACCEPT_NO_LOCKED, the drop is refused
            // without a sound or a message.
            // A landmark dropped on the world rezzes its portal: the same test.
            if (landmark || item.asset_type == 6) && !self.world.rlva_can_rez(surface.1.filter(|_| contents)) {
                return Err(RLVA_LOCKED);
            }
            if landmark {
                if item.asset_id.is_nil() {
                    return Err("portal-landmark-unavailable");
                }
                portal_support(&self.world, surface)?;
                Ok(egui::CursorIcon::Copy)
            } else if let Some(idx) = surface.1.filter(|_| contents) {
                self.inventory_drag
                    .contents
                    .check(&self.world, &[drag.item], idx, ctrl, Target::World)?;
                outline = Some(idx);
                Ok(egui::CursorIcon::Copy)
            } else if item.asset_type != 6 {
                Err("rez-object-only")
            } else if !copyable(item, self.world.agent_id) || self.world.inventory.in_folder_type(item.id, 14) {
                Ok(egui::CursorIcon::Grabbing)
            } else {
                Ok(egui::CursorIcon::Copy)
            }
        });
        self.inventory_drag.cursor = Some(result.unwrap_or(egui::CursorIcon::NotAllowed));
        self.scene
            .mark_give_target(&self.world, outline.and_then(|idx| self.contents_outline(idx)));
        if !released {
            return None;
        }
        egui::DragAndDrop::clear_payload(ctx);
        self.scene.mark_give_target(&self.world, None);
        if landmark {
            match result {
                Ok(_) => {
                    if let Some((point, _)) = self.inventory_drag.surface {
                        self.queue_landmark_portal(drag.item, point);
                        self.inventory_ui.release_world_drag_focus(ctx);
                    }
                }
                Err(reason) => self.portal_drop_notice(reason),
            }
            return None;
        }
        log::debug!(
            "inventory drop target: {:?}, ctrl={ctrl}",
            self.inventory_drag.surface.map(|(point, idx)| (
                point,
                idx.and_then(|idx| self.world.objects.get(idx))
                    .map(|o| (o.key.local_id, o.update_flags))
            ))
        );
        let result = result.and_then(|_| {
            prepare(
                &self.world,
                drag.item,
                self.camera.position,
                self.inventory_drag.surface.ok_or("rez-no-surface")?,
                ctrl,
                self.build.open,
                self.settings.build.rez_under_land_group,
            )
        });
        log::debug!(
            "inventory drop: {:.3} ms, {} candidates",
            started.elapsed().as_secs_f64() * 1000.0,
            self.inventory_drag.candidates.len()
        );
        match result {
            Ok(drop) => {
                self.inventory_ui.release_world_drag_focus(ctx);
                Some(drop)
            }
            Err(RLVA_LOCKED) => None,
            Err(reason) => {
                self.inventory_ui.message = reason_text(reason).into();
                self.world
                    .system_notice(reason_text(reason), crate::world::notice_topics::Topic::Items);
                None
            }
        }
    }

    /// LLToolDragAndDrop::pick: inventory over another resident, or over
    /// what they wear (HUDs excepted), is given to them
    /// (dad3dGiveInventory, dad3dGiveInventoryObject,
    /// dad3dGiveInventoryCategory), the nearest surface deciding, so a wall
    /// in front hides them. The drop opens the Share confirmation of the
    /// conversations and profiles, for every entry carried; the Legacy
    /// Viewer gives a single entry, at once (#991). While they are the
    /// target, their avatar's object index, outlined by the scene. Our own
    /// avatar is left to the rez rules. Textures and materials too, a
    /// texture library card included (DAD_TEXTURE / DAD_MATERIAL on
    /// DT_AVATAR → dad3dGiveInventory): `texture_library_drag_input` yields
    /// while they are the target.
    fn avatar_give_input(&mut self, ctx: &egui::Context, renderer: &Renderer) -> Option<usize> {
        let ids = ui::inventory::drag::give_ids(ctx)?;
        if !matches!(self.screen, Screen::World) || self.world.teleporting || self.exit_prompt.open || !ui::inventory::drag::over_world(ctx)
        {
            return None;
        }
        let (pos, released) = ctx.input(|i| Some((i.pointer.interact_pos()?, i.pointer.button_released(egui::PointerButton::Primary))))?;
        let ppp = ctx.pixels_per_point();
        let ray = renderer.cursor_ray(pos.x * ppp, pos.y * ppp)?;
        self.inventory_drag.refresh_surface(
            &self.scene,
            &self.world,
            self.settings.draw_distance,
            ray,
            (pos.x * ppp, pos.y * ppp),
            released,
        );
        let avatar = wearer(&self.world, self.inventory_drag.surface?.1?)?;
        let to = self.world.objects.get(avatar)?.full_id;
        if to == self.world.agent_id {
            return None;
        }
        // RLVa @share, as the give itself (`apply_inventory_action`)
        let allowed = self.world.rlva.allows("share", &to.to_string());
        self.inventory_drag.cursor = Some(if allowed {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::NotAllowed
        });
        if released {
            egui::DragAndDrop::clear_payload(ctx);
            if allowed {
                self.inventory_ui.dialog = Some(ui::inventory::EditDialog::Share(ids, vec![to]));
                self.inventory_ui.share_in_session = None;
                self.inventory_ui.release_world_drag_focus(ctx);
            } else {
                self.world
                    .system_notice(aurora_i18n::tr!("rlva-blocked"), crate::world::notice_topics::Topic::Warning);
            }
        }
        Some(avatar)
    }

    pub(super) fn apply_inventory_drop(&mut self, drop: InventoryDrop) {
        // LLToolDragAndDrop::dropObject: its own test, before the rez sound,
        // for the drops whose cursor did not refuse them.
        if matches!(drop.command, BuildCmd::RezInventory(_)) && !self.world.rlva_can_rez(None) {
            return;
        }
        if drop.selected {
            self.build.edit_inventory_rez(&self.world);
        }
        let rez = matches!(drop.command, BuildCmd::RezInventory(_));
        if rez {
            self.build.forget_new_defaults();
            // a rez dropped selected comes created-selected: the import
            // window's anchor waits for it
            if drop.selected {
                self.build.expect_copies(&self.world, 1);
            }
        }
        if let BuildCmd::RezInventory(item) = &drop.command {
            self.record_library_use(item.item.id);
        }
        if let BuildCmd::UpdateTaskInventory { item, .. } | BuildCmd::RezScript { item, .. } = &drop.command {
            self.record_library_use(item.item_id);
            self.build.contents_changed(item.parent_id);
            if self.build.open {
                self.build.tab = 4;
            }
        }
        log::debug!(
            "inventory drop queued: {}, consumed={}",
            if rez { "rez" } else { "contents" },
            drop.consume.is_some()
        );
        // LLToolDragAndDrop::dropObject (at the point hit) and dropInventory /
        // dropScript (at the object): a beam from our hand
        let beam = match &drop.command {
            BuildCmd::RezInventory(r) => {
                let (x, y) = aurora_net::handle_to_origin(r.handle);
                let at = r.ray_end;
                Some((
                    Uuid::nil(),
                    glam::DVec3::new(f64::from(x) + f64::from(at.x), f64::from(y) + f64::from(at.y), f64::from(at.z)),
                ))
            }
            BuildCmd::UpdateTaskInventory { item, .. } | BuildCmd::RezScript { item, .. } => Some((item.parent_id, glam::DVec3::ZERO)),
            _ => None,
        };
        self.send(NetCommand::Build(drop.command));
        if let Some((target, position)) = beam {
            self.fire_beam(target, position);
        }
        if let Some(id) = drop.consume {
            self.world.inventory.consume_item(id);
        }
        if rez {
            self.world.ui_sounds.push(UiSound::ObjectRezIn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            w.apply(ev);
        }
        crate::world::inventory::demo::seed(&mut w.inventory, w.agent_id);
        w
    }

    fn item(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn object(w: &World) -> usize {
        w.objects.index_of_uuid(&crate::demo::action_id(970)).expect("demo target")
    }

    fn rez(drop: InventoryDrop) -> RezInventory {
        let BuildCmd::RezInventory(rez) = drop.command else {
            panic!("expected RezObject")
        };
        *rez
    }

    #[test]
    fn copy_and_nocopy_land_and_trash_object_rules() {
        let mut w = world();
        let point = Vec3::new(140.0, 130.0, 32.0);
        let eye = point + Vec3::new(3.0, 0.0, 4.0);
        let copy = prepare(&w, item(8100), eye, (point, None), false, false, true).unwrap();
        assert!(copy.consume.is_none());
        let copy = rez(copy);
        assert!(!copy.remove && !copy.selected);
        assert_eq!(copy.source_folder, item(8000));
        // Ctrl on terrain still rezzes; Shift has no effect on rez permissions.
        let protected = prepare(&w, item(8109), eye, (point, None), true, true, true).unwrap();
        assert_eq!(protected.consume, Some(item(8109)));
        assert!(rez(protected).remove);
        let trash = rules::system(&w.inventory, 14).expect("trash");
        w.inventory.items.get_mut(&item(8100)).unwrap().parent = trash;
        let land = rez(prepare(&w, item(8100), eye, (point, None), false, false, true).unwrap());
        assert!(!land.remove);
        assert!(land.source_folder.is_nil());
        let object = rez(prepare(&w, item(8100), eye, (point, Some(object(&w))), false, false, true).unwrap());
        assert!(object.remove);
        assert!(object.source_folder.is_nil());
    }

    #[test]
    fn a_marketplace_purchase_rezzes_on_land_with_its_purchase_folder() {
        let mut w = world();
        crate::world::inventory::demo::seed_received(&mut w.inventory, w.agent_id);
        let point = Vec3::new(140.0, 130.0, 32.0);
        let drop = prepare(&w, item(8_300_002), point + Vec3::Z * 4.0, (point, None), false, false, true).unwrap();
        assert!(drop.consume.is_none());
        let request = rez(drop);
        assert!(!request.remove);
        assert_eq!(request.source_folder, item(8_300_001));
    }

    #[test]
    fn library_object_cards_rez_the_actual_inventory_item_with_hidden_assets_and_group_flags() {
        let mut w = world();
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), w.avatar_lib.clone());
        crate::demo::texture_library::seed(&mut w.inventory, &mut scene, w.agent_id, false);
        let mut catalogue = crate::ui::texture_library::catalogue::Catalogue::default();
        catalogue.prepare(&mut w.inventory);
        let point = Vec3::new(140.0, 130.0, 32.0);
        let eye = point + Vec3::Z * 4.0;
        let objects: Vec<_> = catalogue.entries.iter().filter(|entry| entry.kind.object()).collect();
        assert_eq!(objects.len(), 4);
        for entry in objects {
            assert!(crate::ui::texture_library::catalogue::resource(&w.inventory, entry.id).is_none());
            for target in [None, Some(object(&w))] {
                let drop = prepare(&w, entry.id, eye, (point, target), false, false, true).expect("library rez");
                let item = &w.inventory.items[&entry.id];
                assert_eq!(drop.consume, (item.owner_mask & rules::COPY == 0).then_some(item.id));
                let request = rez(drop);
                assert_eq!(request.item.id, entry.id);
                assert_eq!(request.item.flags, item.flags);
                assert_eq!(request.item.parent, item.parent);
                assert_eq!(request.item.owner_mask, item.owner_mask);
                assert_eq!(request.source_folder, item.parent);
                assert!(request.item.asset_id.is_nil());
                assert_eq!(request.ray_end, point);
                assert_eq!(
                    request.target,
                    target.map_or(Uuid::nil(), |idx| w.objects.get(idx).unwrap().full_id)
                );
            }
        }
    }

    #[test]
    fn a_single_object_of_a_contents_rezzes_from_its_object_on_land_or_object() {
        use crate::build::task_inventory::TransferKind;
        use aurora_net::build::TaskItem;
        let mut w = world();
        let source = w.objects.get(object(&w)).unwrap().full_id;
        let point = Vec3::new(140.0, 130.0, 32.0);
        let eye = point + Vec3::Z * 4.0;
        let chair = TaskItem {
            item_id: item(9500),
            parent_id: source,
            owner_id: w.agent_id,
            owner_mask: rules::FULL,
            asset_type: 6,
            inv_type: 6,
            name: "Chair".into(),
            ..Default::default()
        };
        let cargo = |items: &[TaskItem]| TaskDrag {
            requests: items
                .iter()
                .map(|item| TransferRequest {
                    object: source,
                    item: item.clone(),
                    folder: Uuid::nil(),
                    rule: crate::build::task_inventory::Rule::Item,
                    approved: None,
                    ignore_warning: false,
                })
                .collect(),
            kind: TransferKind::Copy,
        };
        let one = cargo(std::slice::from_ref(&chair));
        // land, with the Build window open: the new object is selected
        let drop = prepare_task(&w, &one, eye, (point, None), false, true, false).unwrap();
        assert!(drop.consume.is_none() && drop.selected);
        let land = rez(drop);
        assert_eq!(land.from_task, source);
        assert_eq!(land.item.id, chair.item_id);
        assert_eq!(land.source_folder, source);
        assert!(!land.remove && land.target.is_nil());
        // Ctrl changes nothing on the land (dad3dRezFromObjectOnLand)
        assert!(prepare_task(&w, &one, eye, (point, None), true, false, false).is_ok());
        // an object without Ctrl, never into its contents with it
        let on_object = rez(prepare_task(&w, &one, eye, (point, Some(object(&w))), false, false, false).unwrap());
        assert_eq!(on_object.target, source);
        let into = prepare_task(&w, &one, eye, (point, Some(object(&w))), true, false, false);
        assert_eq!(into.err(), Some("rez-contents-denied"));
        // a single entry, an object, copy and transfer, from an object still here
        let two = cargo(&[
            chair.clone(),
            TaskItem {
                item_id: item(9501),
                ..chair.clone()
            },
        ]);
        assert_eq!(task_cargo(&w, &two, None, false).err(), Some("rez-task-single"));
        let script = cargo(&[TaskItem {
            asset_type: 10,
            inv_type: 10,
            ..chair.clone()
        }]);
        assert_eq!(task_cargo(&w, &script, None, false).err(), Some("rez-object-only"));
        let no_transfer = cargo(&[TaskItem {
            owner_mask: rules::COPY | rules::MODIFY,
            ..chair.clone()
        }]);
        assert_eq!(task_cargo(&w, &no_transfer, None, false).err(), Some("rez-task-denied"));
        let gone = cargo(&[TaskItem {
            parent_id: item(9599),
            ..chair.clone()
        }]);
        assert_eq!(task_cargo(&w, &gone, None, false).err(), Some("rez-incomplete"));
        // copy through the active group only: dropObject asks to remove it
        let group = item(9502);
        w.groups.active = group;
        let shared = TaskItem {
            owner_id: group,
            group_owned: true,
            group_id: group,
            owner_mask: rules::FULL,
            group_mask: rules::COPY,
            ..chair.clone()
        };
        let shared = rez(prepare_task(&w, &cargo(&[shared]), eye, (point, None), false, false, false).unwrap());
        assert!(shared.remove);
    }

    #[test]
    fn an_object_of_a_notecard_rezzes_from_the_notecard_on_land_or_object() {
        let mut w = world();
        let point = Vec3::new(140.0, 130.0, 32.0);
        let eye = point + Vec3::Z * 4.0;
        let from = FromNotecard {
            notecard: item(9600),
            object: item(9601),
        };
        let mine = InvItem {
            id: item(9602),
            owner: w.agent_id,
            owner_mask: rules::FULL,
            everyone_mask: 0,
            asset_type: 6,
            inv_type: 6,
            name: "Chair".into(),
            ..Default::default()
        };
        // land, with the Build window open: selected, nothing consumed
        let drop = prepare_notecard(&w, &mine, from, eye, (point, None), false, true, false).unwrap();
        assert!(drop.consume.is_none() && drop.selected);
        let land = rez(drop);
        assert_eq!(land.notecard, Some(from));
        assert_eq!(land.item.id, mine.id);
        assert!(land.from_task.is_nil() && land.source_folder.is_nil());
        assert!(!land.remove && land.target.is_nil());
        assert_eq!(land.ray_end, point);
        // Ctrl changes nothing on the land; an object without Ctrl, never
        // into its contents with it (SL-22177)
        assert!(prepare_notecard(&w, &mine, from, eye, (point, None), true, false, false).is_ok());
        let target = Some(object(&w));
        let on_object = rez(prepare_notecard(&w, &mine, from, eye, (point, target), false, false, false).unwrap());
        assert_eq!(on_object.target, w.objects.get(object(&w)).unwrap().full_id);
        assert_eq!(
            prepare_notecard(&w, &mine, from, eye, (point, target), true, false, false).err(),
            Some("rez-contents-denied")
        );
        // the copy right the agent holds (allowCopyBy): owner, group-owned,
        // someone else's, a Library item, no copy, no transfer, no modify
        let other = item(9603);
        let cases = [
            (mine.clone(), false),
            (
                InvItem {
                    owner: item(9604),
                    group_owned: true,
                    group_id: item(9604),
                    group_mask: rules::FULL,
                    everyone_mask: 0,
                    ..mine.clone()
                },
                true,
            ),
            (
                InvItem {
                    owner: other,
                    everyone_mask: rules::COPY,
                    ..mine.clone()
                },
                false,
            ),
            (
                InvItem {
                    owner: other,
                    everyone_mask: 0,
                    ..mine.clone()
                },
                true,
            ),
            (
                InvItem {
                    // the Library's account: anyone holds its everyone mask
                    owner: item(9605),
                    everyone_mask: rules::COPY | rules::TRANSFER,
                    ..mine.clone()
                },
                false,
            ),
            (
                InvItem {
                    owner_mask: rules::MODIFY | rules::TRANSFER,
                    ..mine.clone()
                },
                true,
            ),
            (
                InvItem {
                    owner_mask: rules::COPY | rules::MODIFY,
                    ..mine.clone()
                },
                false,
            ),
            (
                InvItem {
                    owner_mask: rules::COPY | rules::TRANSFER,
                    ..mine.clone()
                },
                false,
            ),
        ];
        for (it, remove) in cases {
            let r = rez(prepare_notecard(&w, &it, from, eye, (point, None), false, false, false).unwrap());
            assert_eq!(r.remove, remove, "{it:?}");
        }
        // only an object, and only once the agent stands in the world
        let script = InvItem {
            asset_type: 10,
            inv_type: 10,
            ..mine.clone()
        };
        assert_eq!(notecard_cargo(&w, &script, None, false).err(), Some("rez-object-only"));
        w.movement_complete = false;
        assert_eq!(notecard_cargo(&w, &mine, None, false).err(), Some("rez-incomplete"));
    }

    #[test]
    fn consume_blocks_second_rez_and_server_update_restores_original() {
        let mut w = world();
        let original = w.inventory.items[&item(8109)].clone();
        let generation = w.inventory.generation;
        w.inventory.consume_item(original.id);
        assert!(prepare(&w, original.id, Vec3::ZERO, (Vec3::ONE, None), false, false, true).is_err());
        assert!(!w.inventory.folders[&original.parent].items.contains(&original.id));
        assert!(w.inventory.items.contains_key(&item(8100)));
        assert_eq!(w.inventory.generation, generation + 1);
        w.inventory.add_items(vec![original.clone()]);
        assert_eq!(w.inventory.items[&original.id].owner_mask, original.owner_mask);
        assert!(w.inventory.folders[&original.parent].items.contains(&original.id));
    }

    #[test]
    fn worn_marketplace_broken_links_and_nonobjects_are_refused() {
        let mut w = world();
        assert_eq!(original(&w, item(8102)).unwrap_err(), "rez-object-only");
        w.inventory.items.get_mut(&item(8100)).unwrap().parent = item(8002);
        assert_eq!(original(&w, item(8100)).unwrap_err(), "rez-marketplace");
        w.inventory.items.get_mut(&item(8100)).unwrap().parent = item(8000);
        let attach = crate::demo::outfit_attachment(&aurora_net::AttachRequest {
            item_id: item(8100),
            owner_id: w.agent_id,
            point: 1,
            add: true,
            flags: 0,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: rules::TRANSFER,
            name: "Synthetic attachment".into(),
            desc: String::new(),
        });
        w.apply(NetEvent::ObjectUpdates {
            handle: w.main_region.unwrap(),
            objects: vec![attach],
        });
        assert_eq!(original(&w, item(8100)).unwrap_err(), "rez-worn");
        w.inventory.add_items(vec![InvItem {
            id: item(8999),
            parent: item(8000),
            asset_type: 24,
            asset_id: item(8998),
            ..Default::default()
        }]);
        assert_eq!(original(&w, item(8999)).unwrap_err(), "rez-incomplete");
    }

    /// A drop on what a resident wears is a drop on them; a free object is
    /// nobody's (#991).
    #[test]
    fn an_attachment_stands_for_its_wearer_and_a_free_object_for_nobody() {
        let mut w = world();
        let attach = crate::demo::outfit_attachment(&aurora_net::AttachRequest {
            item_id: item(8100),
            owner_id: w.agent_id,
            point: 1,
            add: true,
            flags: 0,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: rules::TRANSFER,
            name: "Synthetic attachment".into(),
            desc: String::new(),
        });
        let attach_id = attach.full_id;
        w.apply(NetEvent::ObjectUpdates {
            handle: w.main_region.unwrap(),
            objects: vec![attach],
        });
        let avatar = w.objects.index_of_uuid(&w.agent_id).expect("our avatar");
        let worn = w.objects.index_of_uuid(&attach_id).expect("the attachment");
        assert_eq!(wearer(&w, worn), Some(avatar));
        assert_eq!(wearer(&w, avatar), Some(avatar));
        assert_eq!(wearer(&w, object(&w)), None);
    }

    #[test]
    fn ctrl_inserts_into_clicked_prim_with_real_permissions_and_transfer_rules() {
        let mut w = world();
        let target = object(&w);
        let point = w.objects.get(target).unwrap().position;
        let o = w.objects.get_mut(target).unwrap();
        o.update_flags |= crate::ui::context::flags::OBJECT_MODIFY | crate::ui::context::flags::OBJECT_YOU_OWNER;
        o.owner_id = w.agent_id;
        w.inventory.items.get_mut(&item(8110)).unwrap().created_at = 1;
        let drop = prepare(&w, item(8110), Vec3::ZERO, (point, Some(target)), true, true, true).unwrap();
        assert!(!drop.selected && drop.consume.is_none());
        let BuildCmd::UpdateTaskInventory { item: task, local_id, .. } = drop.command else {
            panic!("expected content insertion")
        };
        assert_eq!(local_id, w.objects.get(target).unwrap().key.local_id);
        let original = &w.inventory.items[&item(8110)];
        assert_eq!(task.owner_mask, original.owner_mask);
        assert_eq!(task.base_mask, original.base_mask);
        assert_eq!(task.next_owner_mask, original.next_owner_mask);
        assert!(task.creation_date > 1);
        assert_eq!(original.created_at, 1);
        w.objects.get_mut(target).unwrap().owner_id = item(8990);
        w.objects.get_mut(target).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_YOU_OWNER;
        assert_eq!(
            prepare(&w, item(8110), Vec3::ZERO, (point, Some(target)), true, false, true).err(),
            Some("rez-transfer-denied")
        );
        w.objects.get_mut(target).unwrap().update_flags = 0;
        assert_eq!(
            prepare(&w, item(8100), Vec3::ZERO, (point, Some(target)), true, false, true).err(),
            Some("rez-contents-denied")
        );
        // No permission to edit the support is needed for ordinary rez.
        assert!(prepare(&w, item(8100), Vec3::ZERO, (point, Some(target)), false, false, true).is_ok());
    }

    /// Over our HUD an item goes into the contents; an object needs Ctrl and
    /// never rezzes, and a portal has no place there.
    #[test]
    fn our_hud_takes_contents_and_is_no_support_to_rez() {
        use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_YOU_OWNER};
        let mut w = world();
        let hud = object(&w);
        let avatar = w.objects.index_of_uuid(&w.agent_id).unwrap();
        let parent = w.objects.get(avatar).unwrap().key.local_id;
        let o = w.objects.get_mut(hud).unwrap();
        o.parent_id = parent;
        o.state = 35u8.rotate_left(4);
        o.owner_id = w.agent_id;
        o.update_flags = OBJECT_MODIFY | OBJECT_YOU_OWNER;
        let local = o.key.local_id;
        // a point of the HUD space, in no region
        let surface = (Vec3::new(0.0, -0.2, 0.1), Some(hud));
        let eye = Vec3::new(140.0, 130.0, 32.0);
        let drop = prepare(&w, item(8100), eye, surface, true, true, true).unwrap();
        assert!(!drop.selected && drop.consume.is_none());
        assert!(matches!(drop.command, BuildCmd::UpdateTaskInventory { local_id, ref item, .. }
            if local_id == local && item.item_id == Uuid::from_u128(8100)));
        assert_eq!(
            prepare(&w, item(8100), eye, surface, false, true, true).err(),
            Some("rez-hold-ctrl")
        );
        for ctrl in [false, true] {
            let drop = prepare(&w, item(8103), eye, surface, ctrl, false, true).unwrap();
            assert!(matches!(drop.command, BuildCmd::UpdateTaskInventory { local_id, .. } if local_id == local));
            let drop = prepare(&w, item(8102), eye, surface, ctrl, false, true).unwrap();
            assert!(matches!(drop.command, BuildCmd::RezScript { local_id, enabled, .. } if local_id == local && enabled != ctrl));
        }
        assert_eq!(portal_support(&w, surface), Err("rez-no-surface"));
        // What is worn on the body still stands for its wearer.
        w.objects.get_mut(hud).unwrap().state = 1u8.rotate_left(4);
        for (ctrl, n) in [(true, 8100), (false, 8100), (true, 8103)] {
            assert_eq!(prepare(&w, item(n), eye, surface, ctrl, false, true).err(), Some("rez-no-surface"));
        }
    }

    /// @rez and @interact on a selection over the world: what refuses one of
    /// its objects refuses it whole, and no other entry is asked.
    #[test]
    fn rlva_locks_a_selection_as_soon_as_it_holds_an_object() {
        use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_YOU_OWNER};
        let (notecard, script, boxed, folder) = (item(8103), item(8102), item(8100), item(77100));
        let mut w = world();
        let agent = w.agent_id;
        let avatar = w.objects.index_of_uuid(&agent).unwrap();
        let avatar_id = w.objects.get(avatar).unwrap().key.local_id;
        let [prim, hud, child] = [970, 971, 972].map(|n| w.objects.index_of_uuid(&crate::demo::action_id(n)).unwrap());
        let hud_id = w.objects.get(hud).unwrap().key.local_id;
        // a rezzed prim, a HUD and a child prim of that HUD
        for (idx, parent, state) in [(prim, 0, 0), (hud, avatar_id, 35u8.rotate_left(4)), (child, hud_id, 0)] {
            let o = w.objects.get_mut(idx).unwrap();
            (o.parent_id, o.state, o.owner_id) = (parent, state, agent);
            o.update_flags = OBJECT_MODIFY | OBJECT_YOU_OWNER;
        }
        // a folder that holds an object
        let mut copy = w.inventory.items[&boxed].clone();
        (copy.id, copy.parent) = (item(77001), folder);
        w.inventory.items.insert(copy.id, copy);
        w.inventory.folders.insert(
            folder,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: folder,
                    parent: w.inventory.root,
                    name: "Folder".into(),
                    type_default: -1,
                    version: 1,
                    ..Default::default()
                },
                children: Vec::new(),
                items: vec![item(77001)],
                state: crate::world::inventory::FetchState::Fetched,
                library: false,
            },
        );
        let objects = [notecard, boxed];
        let rule = |w: &mut World, message: &str| {
            assert!(w.rlva.receive(&aurora_net::ChatMessage {
                from_name: "Restraint".to_owned(),
                source_id: item(42),
                owner_id: w.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: Vec3::ZERO,
                message: message.to_owned(),
            }));
        };

        type Plan = contents_drop::PlanCheck;
        // one cache for the whole test, as during a drag
        let mut plan = Plan::default();
        let free = |w: &World, plan: &mut Plan| {
            let mut on = |target, ctrl| selection_target(w, plan, &objects, target, ctrl);
            for idx in [prim, hud, child] {
                assert_eq!(on(Some(idx), true), Ok(idx));
                assert_eq!(on(Some(idx), false), Err("rez-hold-ctrl"));
            }
            assert_eq!(on(None, true), Err("rez-no-surface"));
            assert_eq!(on(None, false), Err("rez-hold-ctrl"));
        };
        // what asks neither @rez nor @interact
        let unasked = |w: &World, plan: &mut Plan| {
            let mut on = |ids: &[Uuid], target, ctrl| selection_target(w, plan, ids, Some(target), ctrl);
            for ctrl in [false, true] {
                for idx in [prim, hud, child] {
                    assert_eq!(on(&[notecard, script], idx, ctrl), Ok(idx));
                }
                assert_eq!(on(&objects, avatar, ctrl), Err("rez-no-surface"));
            }
            for ids in [&[folder][..], &[notecard, folder]] {
                assert_eq!(on(ids, prim, true), Ok(prim), "the objects of a folder");
                assert_eq!(on(ids, prim, false), Err("rez-hold-ctrl"));
                assert_eq!(on(ids, hud, true), Err("rez-contents-denied"));
            }
        };
        free(&w, &mut plan);
        unasked(&w, &mut plan);
        w.rlva.configure(true);
        free(&w, &mut plan);
        unasked(&w, &mut plan);

        rule(&mut w, "@interact=n");
        for ids in [&objects[..], &[boxed, notecard, folder], &[boxed, item(8110)]] {
            for (target, ctrl) in [
                (Some(prim), true),
                (Some(prim), false),
                (Some(hud), false),
                (Some(child), false),
                (None, true),
                (None, false),
            ] {
                let answer = selection_target(&w, &mut plan, ids, target, ctrl);
                assert_eq!(answer, Err(RLVA_LOCKED), "{target:?} ctrl={ctrl}");
            }
        }
        for idx in [hud, child] {
            assert_eq!(selection_target(&w, &mut plan, &objects, Some(idx), true), Ok(idx), "our HUD");
        }
        unasked(&w, &mut plan);

        rule(&mut w, "@interact=y,rez=n");
        for target in [Some(prim), Some(hud), Some(child), None] {
            assert_eq!(selection_target(&w, &mut plan, &objects, target, false), Err(RLVA_LOCKED));
        }
        for idx in [prim, hud, child] {
            let answer = selection_target(&w, &mut plan, &objects, Some(idx), true);
            assert_eq!(answer, Ok(idx), "@rez lets a Ctrl drop through");
        }
        unasked(&w, &mut plan);

        rule(&mut w, "@rez=y");
        free(&w, &mut plan);
    }

    #[test]
    fn a_single_item_other_than_an_object_goes_into_the_contents_without_ctrl() {
        let mut w = world();
        let target = object(&w);
        let point = w.objects.get(target).unwrap().position;
        let o = w.objects.get_mut(target).unwrap();
        o.update_flags |= crate::ui::context::flags::OBJECT_MODIFY | crate::ui::context::flags::OBJECT_YOU_OWNER;
        o.owner_id = w.agent_id;
        // dad3dUpdateInventory / dad3dRezScript: no Ctrl needed, scripts run.
        let drop = prepare(&w, item(8103), Vec3::ZERO, (point, Some(target)), false, false, true).unwrap();
        assert!(matches!(drop.command, BuildCmd::UpdateTaskInventory { ref item, .. } if item.item_id == Uuid::from_u128(8103)));
        let drop = prepare(&w, item(8102), Vec3::ZERO, (point, Some(target)), false, false, true).unwrap();
        assert!(matches!(drop.command, BuildCmd::RezScript { enabled: true, .. }));
        // An object still rezzes, and nothing but an object goes on the land.
        assert!(matches!(
            prepare(&w, item(8100), Vec3::ZERO, (point, Some(target)), false, false, true)
                .unwrap()
                .command,
            BuildCmd::RezInventory(_)
        ));
        assert_eq!(
            prepare(&w, item(8103), Vec3::ZERO, (point, None), false, false, true).err(),
            Some("rez-object-only")
        );
    }

    #[test]
    fn shared_contents_drop_inherits_root_rights_and_retains_transfer_restrictions() {
        use crate::ui::context::flags::{OBJECT_MODIFY, OBJECT_YOU_OWNER};
        let mut w = world();
        let root = object(&w);
        let child = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let root_id = w.objects.get(root).unwrap().key.local_id;
        let o = w.objects.get_mut(root).unwrap();
        o.owner_id = item(8990);
        o.update_flags = OBJECT_MODIFY;
        let o = w.objects.get_mut(child).unwrap();
        o.parent_id = root_id;
        o.owner_id = item(8990);
        o.update_flags = 0;
        assert!(target_allowed(&w, child, &w.inventory.items[&item(8100)], true).is_ok());
        assert_eq!(
            target_allowed(&w, child, &w.inventory.items[&item(8110)], true),
            Err("rez-transfer-denied")
        );
        w.objects.get_mut(root).unwrap().update_flags = 0;
        w.objects.get_mut(child).unwrap().update_flags = OBJECT_MODIFY | OBJECT_YOU_OWNER;
        assert_eq!(
            target_allowed(&w, child, &w.inventory.items[&item(8100)], true),
            Err("rez-contents-denied")
        );
    }

    #[test]
    fn library_source_and_neighbor_region_coordinates() {
        let mut w = world();
        let source = w.inventory.lib_root;
        let it = w.inventory.items.get_mut(&item(8100)).unwrap();
        it.parent = source;
        it.owner = w.inventory.lib_owner;
        it.everyone_mask = rules::COPY;
        let main = w.main_region.unwrap();
        let (x, y) = aurora_net::handle_to_origin(main);
        let handle = ((x as u64 + 256) << 32) | y as u64;
        w.regions.insert(
            handle,
            crate::world::Region {
                handle,
                name: "Synthetic neighbor".into(),
                info: None,
                heightmap: crate::world::terrain::Heightmap::new(256, 256),
                wind: Default::default(),
                dirty_chunks: HashSet::new(),
                terrain_revision: 0,
                terrain_surface: Default::default(),
                caps: Arc::new(Default::default()),
                voice_server: String::new(),
                avatar_hover_height: false,
                lsl_syntax_id: None,
                lua_scripts: false,
                materials_limits: Default::default(),
                max_tasks: 0,
                grid_status: Default::default(),
                currency_base_uri: String::new(),
                opensim: Default::default(),
                features_known: false,
                currency_symbol: String::new(),
                export_supported: false,
                group_chat_post_links: false,
                game_control: false,
                max_agent_attachments: None,
                max_link_children: None,
                open_settings: None,
                animated_object_max_tris: 0,
            },
        );
        let r = rez(prepare(
            &w,
            item(8100),
            Vec3::new(245.0, 20.0, 40.0),
            (Vec3::new(270.0, 30.0, 32.0), None),
            false,
            false,
            true,
        )
        .unwrap());
        assert_eq!(r.handle, handle);
        assert_eq!(r.ray_start, Vec3::new(-11.0, 20.0, 40.0));
        assert_eq!(r.ray_end, Vec3::new(14.0, 30.0, 32.0));
        assert!(r.source_folder.is_nil() && !r.remove);
        assert_eq!(w.inventory.items[&item(8100)].parent, source);
    }

    #[test]
    fn inventory_rez_group_reaches_land_object_and_demo_properties() {
        let mut w = world();
        for ev in crate::demo::demo_reply(&NetCommand::RequestGroups) {
            w.apply(ev);
        }
        let land = w.groups.groups[0].id;
        let active = item(8800);
        let nil = Uuid::nil();
        assert!(crate::build::BuildSettings::default().rez_under_land_group);
        for (active, parcel, under_land, expected) in [
            (active, Some(land), true, land),
            (active, Some(land), false, active),
            (active, Some(item(8899)), true, active),
            (active, Some(nil), true, active),
            (active, None, true, active),
            (nil, Some(land), true, land),
            (nil, Some(land), false, nil),
            (nil, None, true, nil),
        ] {
            w.apply(NetEvent::ActiveGroup {
                id: active,
                name: "Active group".into(),
                title: "Builder".into(),
            });
            w.parcel = parcel.map(|group_id| {
                Arc::new(aurora_net::ParcelInfo {
                    group_id,
                    ..Default::default()
                })
            });
            for target in [None, Some(object(&w))] {
                let point = Vec3::new(140.0, 130.0, 32.0);
                let drop = prepare(&w, item(8100), point + Vec3::Z * 4.0, (point, target), false, false, under_land).unwrap();
                let request = rez(drop);
                assert_eq!(request.group, expected);
                let handle = request.handle;
                let mut sim = crate::build::demo_sim::DemoSim::default();
                let events = sim.reply(&w, &BuildCmd::RezInventory(Box::new(request)));
                let NetEvent::ObjectUpdates { objects, .. } = &events[0] else {
                    panic!("expected rezzed object");
                };
                let id = objects[0].full_id;
                let local_id = objects[0].local_id;
                for event in events {
                    w.apply(event);
                }
                let replies = sim.reply(
                    &w,
                    &BuildCmd::Select {
                        handle,
                        local_ids: vec![local_id],
                    },
                );
                let props = replies
                    .iter()
                    .find_map(|event| match event {
                        NetEvent::ObjectProperties(props) => props.iter().find(|props| props.object_id == id),
                        _ => None,
                    })
                    .expect("rezzed object properties");
                assert_eq!(props.group_id, expected);
            }
        }
    }
}

#[cfg(test)]
mod library_contents_tests {
    use super::*;
    #[test]
    fn non_object_library_assets_can_only_drop_into_permitted_contents() {
        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            w.apply(event);
        }
        crate::world::inventory::demo::seed(&mut w.inventory, w.agent_id);
        let target = w.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        let o = w.objects.get_mut(target).unwrap();
        o.owner_id = w.agent_id;
        o.update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
        let point = o.position;
        for kind in [1, 3, 7, 10, 20] {
            let id = Uuid::from_u128(50000 + kind as u128);
            w.inventory.add_items(vec![InvItem {
                id,
                parent: w.inventory.root,
                asset_type: kind,
                owner: w.agent_id,
                owner_mask: rules::COPY | rules::TRANSFER,
                ..Default::default()
            }]);
            assert!(prepare(&w, id, Vec3::ZERO, (point, None), true, false, true).is_err());
            let drop = prepare(&w, id, Vec3::ZERO, (point, Some(target)), true, false, true).unwrap();
            let task = match drop.command {
                BuildCmd::RezScript { enabled, item, .. } if kind == 10 => {
                    assert!(!enabled);
                    item
                }
                BuildCmd::UpdateTaskInventory { item, .. } if kind != 10 => item,
                _ => panic!("wrong inventory drop command"),
            };
            assert_eq!(task.item_id, id);
            assert_eq!(i32::from(task.asset_type), kind);
            assert!(drop.consume.is_none());
            w.inventory.items.get_mut(&id).unwrap().owner_mask &= !rules::COPY;
            let drop = prepare(&w, id, Vec3::ZERO, (point, Some(target)), true, false, true).unwrap();
            assert_eq!(drop.consume, Some(id));
            // AllowInventoryDrop accepts ordinary cargo without Modify, but
            // RezScript still requires the linkset root's effective Modify.
            w.objects.get_mut(target).unwrap().update_flags = 1 << 16;
            let drop = prepare(&w, id, Vec3::ZERO, (point, Some(target)), true, false, true);
            if kind == 10 {
                assert_eq!(drop.err(), Some("rez-contents-denied"));
            } else {
                assert!(drop.is_ok());
            }
            w.objects.get_mut(target).unwrap().update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
        }
    }
}
