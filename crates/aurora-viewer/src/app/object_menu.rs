// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/lltoolselect.cpp, newview/lltoolselect.h,
//   newview/llviewermenu.cpp, newview/llviewerparcelmgr.cpp,
//   newview/llviewerparcelmgr.h, newview/llviewerwindow.cpp,
//   newview/llviewerwindow.h, newview/llvoavatarself.cpp,
//   newview/llvoavatarself.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, delete, edit and fartouch checks)
//   newview/character/avatar_lad.xml,
//   newview/skins/default/xui/en/menu_attachment_self.xml,
//   newview/skins/default/xui/en/menu_object.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The object menu entries that take more than one message: "Return",
//! "Drop", "Put on", the script actions of a selection, particle filters,
//! the favorites of our attachments, "Take multiple" and "Link",
//! and the right click's own surface for "Touch" (menu_object.xml,
//! menu_attachment_self.xml; handlers of indra/newview/llviewermenu.cpp,
//! originally LGPL 2.1).
use super::context_menu::linkset_root;
use super::*;
use crate::autopilot::{Arrival, AutoPilot};
use crate::build::script_queue::{self, QueueKind, ScriptQueue};
use crate::ui::context::{AttachChoice, ObjectFacts, Question, flags};
use crate::world::notifications::{Data, Kind};
use crate::world::objects::ObjKey;
use aurora_net::build::{BuildCmd, derez};
use uuid::Uuid;

/// ATTACHMENT_ADD: added to the point, the attachment goes on beside what
/// the point holds.
const ATTACHMENT_ADD: u8 = 0x80;
/// LL_PCODE_VOLUME: only prims are worn (object_selected_and_point_valid).
const PCODE_VOLUME: u8 = 9;

/// What the object menus wait for between frames.
#[derive(Default)]
pub(super) struct ObjectMenu {
    /// The question asked before an action, and its "ignore" box.
    confirm: Option<(Confirm, bool)>,
    /// The script actions under way, each in its own window (Firestorm
    /// opens a queue floater per action, with an id of its own); but one
    /// window for recompiles, which takes every object recompiled while it
    /// is open as a node of its tree.
    pub(super) queues: Vec<QueueWindow>,
    /// Recompiles whose window closed while a script's save was sent: kept
    /// until its answer comes, which is logged and keeps the new asset.
    pub(super) held: Vec<crate::build::recompile::Recompile>,
    /// Scripts of a recompile to open once their object is listed again.
    pub(super) opening: Vec<super::recompile::Opening>,
    /// Nearest captured owner, retained for the offline pick diagnostic.
    pub particle_owner: Option<Uuid>,
    pub particle_only: bool,
    /// Distinct emitting linksets under the original right click.
    pub particle_hits: Vec<crate::scene::particles::ParticleHit>,
    /// SurfaceInfo of send_ObjectGrab_message, using the original click ray.
    touch: Option<(ObjKey, aurora_net::TouchSurface)>,
    /// The original cursor ray, including across asynchronous GPU readback.
    pub ray: Option<(Vec3, Vec3)>,
    /// The linkset whose surface the right click hit within 1.5 m of us:
    /// under @fartouch the menu keeps its selection whatever the object's
    /// own distance (the temporary selection of
    /// LLToolSelect::handleObjectSelection, indra/newview/lltoolselect.cpp).
    pub near: Option<ObjKey>,
    pub near_take_surface: Option<crate::build::TakeNearSurface>,
    /// Demo (`recompile`): the saves' answers, each with the frame it comes
    /// at, so that the window is seen at work.
    pub(super) demo_saves: Vec<(u64, NetEvent)>,
}

impl ObjectMenu {
    /// The question asked before an action on one of these objects goes,
    /// unanswered; so does one about an object another has replaced.
    pub(super) fn drop_question(&mut self, ids: &[Uuid], world: &World) {
        let gone = |key: ObjKey, id: Uuid| ids.contains(&id) || is_replaced(world, &key, id);
        let asked = self.confirm.as_ref().is_some_and(|(confirm, _)| match confirm {
            Confirm::Return { handle, objects } => {
                let region = *handle;
                objects.iter().any(|&(local_id, id)| gone(ObjKey { region, local_id }, id))
            }
            Confirm::Take(pending) => pending.property_ids().any(|id| ids.contains(&id)),
            Confirm::Drop(key, id) => gone(*key, *id),
            Confirm::Scripts(_, objects) => objects.iter().any(|(id, _)| ids.contains(id)),
        });
        if asked {
            self.confirm = None;
        }
    }

    pub(super) fn take_property_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.confirm
            .iter()
            .filter_map(|(confirm, _)| match confirm {
                Confirm::Take(pending) => Some(pending),
                _ => None,
            })
            .flat_map(|pending| pending.property_ids())
    }
}

/// Whether another object than `id` is at this local id now.
fn is_replaced(world: &World, key: &ObjKey, id: Uuid) -> bool {
    let object = world.objects.index_of(key).and_then(|idx| world.objects.get(idx));
    object.is_some_and(|o| o.full_id != id)
}

/// The local ids of the objects of a question that are still theirs.
fn not_replaced(world: &World, region: aurora_net::RegionHandle, objects: &[(u32, Uuid)]) -> Vec<u32> {
    let still = |&&(local_id, id): &&(u32, Uuid)| !is_replaced(world, &ObjKey { region, local_id }, id);
    objects.iter().filter(still).map(|&(local_id, _)| local_id).collect()
}

/// One script queue and its window.
pub(super) struct QueueWindow {
    /// The window's number: its id and where it opens. The lowest free one,
    /// so that the windows' saved places do not pile up.
    pub(super) slot: usize,
    pub(super) queue: ScriptQueue,
    /// A recompile's scripts, one at a time (with `queue`, whose listing
    /// feeds it).
    pub(super) recompile: Option<crate::build::recompile::Recompile>,
}

pub(super) enum Confirm {
    /// The objects to return, saved when asked (LLObjectReturn keeps
    /// mReturnableObjects: the dialog drops the selection), by local id
    /// and with their own.
    Return {
        handle: aurora_net::RegionHandle,
        objects: Vec<(u32, Uuid)>,
    },
    Take(crate::build::PendingTake),
    Drop(ObjKey, Uuid),
    Scripts(QueueKind, Vec<(Uuid, String)>),
}

impl App {
    pub(super) fn particle_menu_sources(&self) -> Vec<ui::context::ParticleMenuSource> {
        use std::collections::BTreeMap;
        let w = &self.world;
        let picked = self
            .context_menu
            .as_ref()
            .and_then(|m| match m.target {
                ui::context::Target::Object { full_id, .. } => w.objects.index_of_uuid(&full_id),
                ui::context::Target::Attachment { key } => w.objects.index_of(&key),
                ui::context::Target::Avatar { attachment: Some(id), .. } => w.objects.index_of_uuid(&id),
                _ => None,
            })
            .and_then(|idx| w.objects.get(crate::build::root_of(w, idx)))
            .map(|o| (o.full_id, o.owner_id));
        let mut sources = BTreeMap::new();
        if let Some((object, owner)) = picked
            && (self.scene.particles.emitter(object).is_some() || self.settings.particle_filters.blocked(object, false))
        {
            let owner = if owner.is_nil() {
                self.scene.particles.emitter(object).unwrap_or(owner)
            } else {
                owner
            };
            sources.insert(object, (owner, true));
        }
        // Bound dynamic menu/name work independently of the particle budget.
        // Hits are captured nearest first and remain stable while filtering.
        for hit in self.object_menu.particle_hits.iter().take(128) {
            sources.entry(hit.object).or_insert((hit.owner, false));
        }
        let mut result: Vec<_> = sources
            .into_iter()
            .filter(|(id, _)| !id.is_nil())
            .map(|(object, (owner, clicked))| {
                let props = self.build.props.get(&object).or_else(|| self.interactions.props.get(&object));
                let owner = if owner.is_nil() {
                    props.map(|p| p.owner_id).unwrap_or(owner)
                } else {
                    owner
                };
                let name = props
                    .map(|p| p.name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| aurora_i18n::tr!("scene-particles-unknown-object", id = object.to_string()[..8].to_string()));
                ui::context::ParticleMenuSource {
                    object,
                    owner,
                    name,
                    clicked,
                    object_blocked: self.settings.particle_filters.blocked(object, false),
                    owner_blocked: self.settings.particle_filters.blocked(owner, true),
                }
            })
            .collect();
        result.sort_by_key(|s| (!s.clicked, s.object));
        result
    }

    pub(super) fn request_particle_source_names(&mut self) {
        let mut requested = std::collections::HashSet::new();
        let objects: Vec<_> = self
            .object_menu
            .particle_hits
            .iter()
            .take(128)
            .filter_map(|hit| {
                let id = hit.object;
                if !requested.insert(id)
                    || self
                        .build
                        .props
                        .get(&id)
                        .or_else(|| self.interactions.props.get(&id))
                        .is_some_and(|p| !p.name.is_empty())
                {
                    return None;
                }
                self.world
                    .objects
                    .index_of_uuid(&id)
                    .and_then(|i| self.world.objects.get(i))
                    .map(|o| (o.key.region, id))
            })
            .collect();
        for (handle, object) in objects {
            self.send(NetCommand::RequestObjectProperties { handle, object });
        }
    }

    /// The right click opened the menu on `target`: what the entries of
    /// the object menus read from the pick itself. Its touch is read on
    /// `touch_ray` when given (`Scene::surface_ray`), else on `ray`.
    pub(super) fn object_menu_pick(
        &mut self,
        picked: Option<usize>,
        ray: Option<(Vec3, Vec3)>,
        touch_ray: Option<(Vec3, Vec3)>,
        particles: Vec<crate::scene::particles::ParticleHit>,
        particle_only: bool,
    ) {
        let m = &mut self.object_menu;
        m.particle_owner = None;
        m.particle_only = particle_only;
        m.particle_hits.clear();
        m.touch = None;
        m.near = None;
        m.near_take_surface = None;
        m.ray = ray;
        let Some((origin, dir)) = ray else {
            return;
        };
        // a particle nearer than what was hit (LLPickInfo::fetchResults);
        // none in front of a HUD
        let hud = picked.is_some_and(|i| self.scene.gpu.get(i).is_some_and(|g| g.hud));
        if !hud {
            m.particle_owner = particles.first().map(|hit| hit.owner).filter(|owner| !owner.is_nil());
            m.particle_hits = particles;
        }
        if let Some(idx) = picked
            && let Some(o) = self.world.objects.get(idx)
            && !o.is_avatar()
        {
            m.touch = self
                .scene
                .touch_surface(&self.world, idx, touch_ray.unwrap_or((origin, dir)))
                .map(|s| (o.key, s));
        }
    }

    /// The facts of the object menus beyond the clicked linkset's flags:
    /// the selection kept by the right click, wearing, scripts, favorites,
    /// dropping, an animesh skeleton.
    pub(super) fn object_menu_facts(&self, idx: usize, f: &mut ObjectFacts) {
        let w = &self.world;
        if w.objects.get(idx).is_none() {
            return;
        }
        let root = linkset_root(w, idx);
        let flags_of = |i: usize| w.objects.get(i).map_or(0, |o| o.update_flags);
        let root_id = w.objects.get(root).map(|r| r.full_id).unwrap_or_default();
        // @fartouch: the object's own distance, or the clicked surface's
        let within = |i: usize| {
            w.rlva_within_fartouch(i)
                || w.objects
                    .get(linkset_root(w, i))
                    .is_some_and(|o| self.object_menu.near == Some(o.key))
        };
        if let Some(props) = self.build.props.get(&root_id).or_else(|| self.interactions.props.get(&root_id)) {
            f.touch_name = props.touch_name.clone();
            f.sit_name = props.sit_name.clone();
        }
        // the selection a right click on a selected object keeps
        let edit_linked = self.settings.build.edit_linked;
        let kept = crate::build::BuildTool::unit_of(w, idx, edit_linked).is_some_and(|u| self.build.is_selected(&u));
        let roots = if kept { self.build.roots(w) } else { vec![root] };
        f.roots = roots.len().max(1);
        if roots.len() > 1 {
            // Take: one root we may take (enable_take); Take copy: all
            // copyable (enable_object_take_copy); Delete: one deletable
            let each: Vec<ObjectFacts> = roots
                .iter()
                .map(|&r| {
                    let family: Vec<u32> = crate::build::family(w, r).into_iter().map(flags_of).collect();
                    ObjectFacts::from_flags(flags_of(r), 0, flags_of(r), &family, f.stand, false)
                })
                .collect();
            f.take = !f.stand && each.iter().any(|e| e.take);
            f.take_copy = each.iter().all(|e| e.take_copy);
            f.delete = each.iter().any(|e| e.delete);
        }
        // rlvCanDeleteOrReturn greys Take and Delete for the whole selection
        // (enable_take, LLSelectMgr::canDoDelete); a copy is only refused of
        // the seat the agent cannot leave (handle_take_copy).
        if w.rlva.enabled() {
            let removable = roots.iter().all(|&r| w.rlva_can_delete_or_return(r));
            f.take &= removable;
            f.delete &= removable;
            f.take_copy &= roots.iter().all(|&r| w.rlva_can_take_copy(r));
            f.unlink &= roots.iter().all(|&r| w.rlva_can_unlink(r));
            // LLToolSelect::handleObjectSelection: beyond @fartouch nothing
            // is selected, and these entries act on a selection
            if !roots.iter().all(|&r| within(r)) {
                (f.take, f.delete, f.take_copy, f.unlink) = (false, false, false, false);
            }
        }
        f.link = !edit_linked && self.build.link_allowed(w, &roots);
        // EditableSelected: a prim we may modify among those selected
        let prims: Vec<usize> = if kept {
            self.build.highlighted(w).into_iter().map(|(i, _)| i).collect()
        } else if edit_linked {
            vec![idx]
        } else {
            crate::build::family(w, root)
        };
        f.scripts = prims
            .iter()
            .filter(|&&i| w.objects.get(i).is_some_and(|o| !o.is_avatar()))
            .any(|&i| flags_of(i) & flags::OBJECT_MODIFY != 0)
            // is_editable_selected (llviewermenu.cpp): not on an attachment
            // that cannot be taken off, nor on what RLVa keeps from edits
            && roots
                .iter()
                .all(|&r| w.rlva_can_edit(r) && !w.rlva_locked_attachment(r) && within(r));
        // LLEditableSelectedMono / LLEditableSelectedLua (llviewermenu.cpp):
        // the agent's region, as there
        let region = w.main();
        f.mono = f.scripts && region.is_some_and(|r| r.caps.contains_key("UpdateScriptTask"));
        f.lua = f.scripts && region.is_some_and(|r| r.lua_scripts);
        let wearer = crate::ui::context::wearer(w, idx);
        // object_is_wearable / object_selected_and_point_valid
        let r = flags_of(root);
        // Occupants are children of a prim, outside the editable linkset.
        let seated_on = crate::build::family(w, root).iter().filter_map(|&i| w.objects.get(i)).any(|prim| {
            w.objects
                .children_of(&prim.key)
                .iter()
                .any(|&child| w.objects.get(child).is_some_and(|o| o.is_avatar()))
        });
        f.wear = wearer.is_none()
            && roots.len() == 1
            && w.objects.get(root).is_some_and(|o| o.pcode == PCODE_VOLUME)
            && r & flags::OBJECT_YOU_OWNER != 0
            && r & flags::OBJECT_MOVE != 0
            && r & flags::AFFECTS_NAVMESH == 0
            && !seated_on
            && !f.stand
            && w.worn_attachment_points().len() < w.attachment_limit()
            // attaching takes the object from the world (@rez); the locks on
            // the points grey their entries (`rlva_can_attach_object`)
            && !w.rlva.has("rez")
            && within(root);
        if wearer == Some(w.agent_id) {
            let item = f.attachment_item.map(|id| linked_item(w, id));
            f.favorite = item.and_then(|id| w.inventory.items.get(&id)).map(|it| it.favorite);
            // enable_detach and LLAttachmentDrop: an RLVa remove lock on the
            // root greys both, and @rez Drop too (the click is refused the same way)
            let root = w.objects.get(linkset_root(w, idx)).map(|o| o.key);
            f.detach = f.attachment_item.is_some_and(|id| w.rlva_can_remove(id, uuid::Uuid::nil()));
            // Attachment.EnableDrop: the item is in our inventory and we may build here
            f.drop = item.is_some_and(|id| w.inventory.items.contains_key(&id))
                && self.agent_can_build()
                && root.is_some_and(|k| w.rlva_can_drop(k.region, &[k.local_id]));
        }
        f.animesh = wearer
            .is_none()
            .then(|| crate::scene::animesh::owner(&w.objects, idx))
            .flatten()
            .map(|(id, _)| id);
    }

    /// allowAgentBuild on the parcel we stand on.
    fn agent_can_build(&self) -> bool {
        match (self.world.main().and_then(|r| r.info.as_ref()), self.world.parcel.as_deref()) {
            (Some(region), Some(parcel)) => ui::parcel_icons::agent_can_build(&ui::parcel_icons::ParcelState {
                region_flags: region.region_flags,
                parcel,
                agent_id: self.world.agent_id,
                group: self.world.groups.group(&parcel.group_id),
                health: self.world.health,
                frozen: self.world.frozen,
                god_level: self.world.god_level,
            }),
            // nothing known yet: the simulator decides
            _ => true,
        }
    }

    /// "Put on ▸ Attach" and "Attach HUD": every point of avatar_lad.xml
    /// under its localized name (LLVOAvatarSelf::buildMenus).
    pub(super) fn attach_choices(&self) -> Vec<AttachChoice> {
        let lib = &self.world.avatar_lib;
        let mut out: Vec<AttachChoice> = lib
            .attach_points
            .iter()
            .map(|(&id, ap)| AttachChoice {
                id,
                label: lib
                    .attach_names
                    .get(&id)
                    .map(|n| crate::ui::appearance::items::point_name(n).to_string())
                    .unwrap_or_default(),
                group: ap.group,
                pie_slice: ap.pie_slice,
            })
            .collect();
        out.sort_by_key(|c| (c.group, c.pie_slice, c.id));
        out
    }

    /// Object.Touch: ObjectGrab then ObjectDeGrab with the surface the
    /// right click picked (handle_object_touch).
    pub(super) fn menu_touch(&mut self, key: ObjKey) {
        let ObjKey { region: handle, local_id } = key;
        let Some((_, surface)) = self.object_menu.touch.filter(|(k, _)| *k == key) else {
            self.send(NetCommand::Touch { handle, local_id });
            return;
        };
        self.send(NetCommand::ObjectGrab {
            handle,
            local_id,
            offset: Vec3::ZERO,
            surface,
        });
        self.send(NetCommand::ObjectRelease { handle, local_id, surface });
    }

    /// The first message `menu_touch` would send for the prim `key`, for the
    /// menu to ask RLVa about the very touch its entry makes.
    pub(super) fn menu_touch_command(&self, key: ObjKey) -> NetCommand {
        match self.object_menu.touch.filter(|(k, _)| *k == key) {
            Some((key, surface)) => NetCommand::ObjectGrab {
                handle: key.region,
                local_id: key.local_id,
                offset: Vec3::ZERO,
                surface,
            },
            None => NetCommand::Touch {
                handle: key.region,
                local_id: key.local_id,
            },
        }
    }

    /// Object.Return: the roots of the selection, asked first.
    pub(super) fn ask_return(&mut self, id: Uuid) {
        let Some(idx) = self.world.objects.index_of_uuid(&id) else { return };
        if self.build.select_for_action(&mut self.world, &self.settings.build, idx) {
            self.ask_return_selection();
        }
    }

    /// "Return" of the Area Search menu: every selected row together.
    pub(super) fn ask_return_objects(&mut self, ids: &[Uuid]) {
        // (none of them taken: what was selected before is not returned)
        if self.select_objects(ids) {
            self.ask_return_selection();
        }
    }

    fn ask_return_selection(&mut self) {
        self.flush_build();
        // get_derezzable_objects(DRD_RETURN_TO_OWNER): roots that are not
        // attachments, all in one region (AcquireErrorObjectSpan)
        let roots: Vec<(ObjKey, Uuid)> = self
            .build
            .roots(&self.world)
            .into_iter()
            .filter(|&r| crate::ui::context::wearer(&self.world, r).is_none())
            .filter_map(|r| self.world.objects.get(r).map(|o| (o.key, o.full_id)))
            .collect();
        self.release_action_selection();
        let Some(handle) = roots.first().map(|(key, _)| key.region) else {
            return;
        };
        if roots.iter().any(|(key, _)| key.region != handle) {
            self.world.notifications.push(
                Kind::Alert,
                aurora_i18n::tr!("ui-context-return"),
                aurora_i18n::tr!("ui-context-return-span-regions"),
                Data::None,
            );
            return;
        }
        let objects = roots.into_iter().map(|(key, id)| (key.local_id, id)).collect();
        let ask = Confirm::Return { handle, objects };
        if self.settings.confirm_return_to_owner {
            self.object_menu.confirm = Some((ask, false));
        } else {
            self.object_menu_confirmed(ask);
        }
    }

    /// The selection an action of the closed menu made: it goes, unless the
    /// build tools hold it (as after Take, Unlink).
    pub(super) fn release_action_selection(&mut self) {
        if !self.build.open {
            self.build.deselect_all(&self.world);
        }
        // (the selection of `BuildTool::select_for_action` was the menu's)
        self.build.menu_selection = false;
        self.flush_build();
    }

    /// Attachment.Drop: asked first.
    pub(super) fn ask_drop(&mut self, key: ObjKey) {
        let object = self.world.objects.index_of(&key).and_then(|idx| self.world.objects.get(idx));
        let Some(id) = object.map(|o| o.full_id) else { return };
        let ask = Confirm::Drop(key, id);
        if self.settings.confirm_attachment_drop {
            self.object_menu.confirm = Some((ask, false));
        } else {
            self.object_menu_confirmed(ask);
        }
    }

    /// Tools.SelectedScriptAction: the scripted prims of the selection we
    /// may modify (queue_actions), asked first, then the queue.
    pub(super) fn ask_scripts(&mut self, id: Uuid, kind: QueueKind) {
        let Some(idx) = self.world.objects.index_of_uuid(&id) else { return };
        if !self.build.select_for_action(&mut self.world, &self.settings.build, idx) {
            return;
        }
        self.flush_build();
        let prims: Vec<(Uuid, u32, String)> = self
            .build
            .highlighted(&self.world)
            .into_iter()
            .filter_map(|(i, _)| self.world.objects.get(i))
            .filter(|o| !o.is_avatar())
            .map(|o| {
                let name = self
                    .build
                    .props
                    .get(&o.full_id)
                    .map(|p| p.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| aurora_i18n::tr!("common-object").to_string());
                (o.full_id, o.update_flags, name)
            })
            .collect();
        // handle_selected_script_action (llviewermenu.cpp): nothing runs when
        // the selection holds an attachment that cannot be taken off.
        let locked = self
            .build
            .highlighted(&self.world)
            .into_iter()
            .any(|(i, _)| self.world.rlva_locked_attachment(i));
        self.release_action_selection();
        if locked {
            return;
        }
        match script_queue::queue_objects(&prims) {
            Err(scripted) => {
                self.world
                    .notifications
                    .push(Kind::Alert, kind.title(), kind.refusal(scripted), Data::None);
            }
            Ok(objects) if self.settings.confirm_script_modify => {
                self.object_menu.confirm = Some((Confirm::Scripts(kind, objects), false));
            }
            Ok(objects) => self.object_menu_confirmed(Confirm::Scripts(kind, objects)),
        }
    }

    pub(super) fn object_menu_confirmed(&mut self, c: Confirm) {
        match c {
            Confirm::Return { handle, objects } => {
                let local_ids = not_replaced(&self.world, handle, &objects);
                if local_ids.is_empty() {
                    return;
                }
                // derez_objects(DRD_RETURN_TO_OWNER, null): one transaction,
                // the agent's active group
                self.build.send(BuildCmd::DeRez {
                    handle,
                    local_ids,
                    destination: derez::RETURN_TO_OWNER,
                    destination_id: Uuid::nil(),
                    group_id: self.world.groups.active,
                });
                self.world.ui_sounds.push(UiSound::ObjectRezOut);
                self.flush_build();
            }
            Confirm::Take(pending) => {
                self.rlva_sync_settings();
                self.build.confirm_take(&mut self.world, pending);
                self.flush_build();
            }
            Confirm::Drop(key, id) if is_replaced(&self.world, &key, id) => {}
            Confirm::Drop(key, _) => self.drop_attachment(key),
            Confirm::Scripts(kind, objects) => {
                if let QueueKind::Compile(target) = kind
                    && let Some(slot) = self.object_menu.queues.iter().find(|w| w.recompile.is_some()).map(|w| w.slot)
                {
                    for (id, name) in objects {
                        self.recompile_queue(slot, id, name, target, crate::build::recompile::Redo::All);
                    }
                    return;
                }
                let slot = (0..)
                    .find(|n| !self.object_menu.queues.iter().any(|w| w.slot == *n))
                    .unwrap_or_default();
                let window = self.queue_window(slot, kind, objects);
                self.object_menu.queues.push(window);
            }
        }
    }

    fn queue_window(&self, slot: usize, kind: QueueKind, objects: Vec<(Uuid, String)>) -> QueueWindow {
        let recompile = match kind {
            QueueKind::Compile(target) => {
                let mut r = crate::build::recompile::Recompile::new(
                    target,
                    self.settings.script_editor.clone(),
                    self.world.agent_id,
                    self.world.social.name_of(&self.world.agent_id),
                );
                for (id, name) in &objects {
                    r.queue_object(*id, name.clone(), target, crate::build::recompile::Redo::All);
                    if let Some((root, root_name)) = self.recompile_linkset(*id) {
                        r.set_linkset(*id, root, root_name);
                    }
                }
                Some(r)
            }
            _ => None,
        };
        QueueWindow {
            slot,
            queue: ScriptQueue::new(kind, objects),
            recompile,
        }
    }

    /// callback_attachment_drop: ObjectDrop of the attachment's root.
    fn drop_attachment(&mut self, key: ObjKey) {
        let Some(idx) = self.world.objects.index_of(&key) else { return };
        if ui::context::wearer(&self.world, idx) != Some(self.world.agent_id) {
            return;
        }
        let Some(root) = self.world.objects.get(linkset_root(&self.world, idx)).map(|o| o.key) else {
            return;
        };
        self.release_object_hold();
        self.build.send(BuildCmd::DropAttachment {
            handle: root.region,
            local_ids: vec![root.local_id],
        });
        self.build.deselect_all(&self.world);
        self.flush_build();
    }

    /// Object.AttachToAvatar / AttachAddToAvatar: walk to the object
    /// (confirmReplaceAttachment), then onNearAttachObject attaches it.
    /// "Wear" replaces on the object's own point; "Add" and the points of
    /// the submenus add (LLSelectMgr::sendAttach).
    pub(super) fn wear_object(&mut self, id: Uuid, point: u8, add: bool) {
        if let Some(source) = self.blender_live.source_for_object(id) {
            self.blender_live.object_action = Some((
                source,
                crate::blender_live::objects::Action::Attach(if point == 0 { 1 } else { point & 0x7f }),
            ));
            return;
        }
        let Some(idx) = self.world.objects.index_of_uuid(&id) else { return };
        let root = linkset_root(&self.world, idx);
        let Some(o) = self.world.objects.get(root) else { return };
        let wire = if point == 0 && !add { 0 } else { point | ATTACHMENT_ADD };
        let object = o.full_id;
        let Some((pos, _, _)) = Scene::object_transform(&self.world, root, Instant::now(), 0) else {
            return;
        };
        // MIN_STOP_DISTANCE 1 m, ARM_LENGTH 0.5 m, SCALE_FUDGE 1.5
        let stop = (1.5 * o.scale.max_element() + 0.5).max(1.0);
        let agent = &self.world.agent;
        // in front of the object, at the avatar's height (Aurora's walk
        // does not fly: flying or seated, it attaches from here)
        let mut spot = pos - (pos - agent.position).normalize_or_zero() * 0.5;
        spot.z = agent.position.z;
        let walk = AutoPilot::start_to(agent.position, spot, stop, Arrival::Attach { object, point: wire }, Instant::now());
        if agent.flying || agent.is_sitting() || walk.reached(agent.position) {
            self.attach_object(object, wire);
        } else {
            self.stop_autopilot(true);
            self.autopilot = Some(walk);
            self.autopilot_stop_pending = false;
            self.autopilot_flags = 0;
        }
    }

    /// The finish callback of a walk (LLAgent::stopAutoPilot).
    pub(super) fn autopilot_arrived(&mut self, arrival: Arrival, success: bool, user_cancel: bool) {
        match arrival {
            Arrival::SitGround => {
                if success {
                    if self.world.agent.flying {
                        self.toggle_fly();
                    }
                    self.send(NetCommand::OneShotControl(control::SIT_ON_GROUND));
                }
            }
            Arrival::Attach { object, point } => {
                if success {
                    self.attach_object(object, point);
                } else if user_cancel {
                    // CancelledAttach (a notifytip)
                    self.world
                        .notifications
                        .push(Kind::Info, aurora_i18n::tr!("ui-context-attach-cancelled"), "", Data::None);
                }
            }
        }
    }

    /// LLSelectMgr::sendAttach: ObjectAttach of the root with its rotation;
    /// out of build mode the selection goes (the simulator stops sending
    /// its properties).
    fn attach_object(&mut self, object: Uuid, point: u8) {
        let Some(idx) = self.world.objects.index_of_uuid(&object) else {
            return;
        };
        let Some(o) = self.world.objects.get(linkset_root(&self.world, idx)) else {
            return;
        };
        self.build.send(BuildCmd::Attach {
            handle: o.key.region,
            point,
            objects: vec![(o.key.local_id, o.rotation)],
        });
        if !self.build.open {
            self.build.deselect_all(&self.world);
        }
        self.flush_build();
    }

    /// Object.SetFavorite on the item our attachment comes from.
    pub(super) fn attachment_favorite(&mut self, item: Uuid) {
        let item = linked_item(&self.world, item);
        self.apply_appearance_action(crate::world::appearance::Action::Favorite(item));
    }

    /// Tools.Link on the selection the right click kept.
    pub(super) fn menu_link(&mut self, id: Uuid) {
        if let Some(idx) = self.world.objects.index_of_uuid(&id)
            && self.build.select_for_action(&mut self.world, &self.settings.build, idx)
        {
            self.build.link(&mut self.world);
            self.flush_build();
        }
    }

    /// Object.Take / TakeCopy / TakeSeparate / TakeSeparateCopy.
    pub(super) fn take_object(&mut self, id: Uuid, copy: bool, separate: bool) {
        if let Some(idx) = self.world.objects.index_of_uuid(&id)
            && self.build.select_for_action(&mut self.world, &self.settings.build, idx)
        {
            if let Some(pending) = self
                .build
                .request_take(&mut self.world, copy, separate, self.object_menu.near_take_surface)
            {
                self.object_menu.confirm = Some((Confirm::Take(pending), false));
            }
            self.release_action_selection();
        }
    }

    /// Demo: the open question answered yes, its "ignore" box left alone.
    pub(super) fn object_menu_answer_yes(&mut self) {
        if let Some((confirm, _)) = self.object_menu.confirm.take() {
            self.object_menu_confirmed(confirm);
        }
    }

    /// Demo: the lines of the newest script queue window.
    pub(super) fn object_menu_queue_lines(&self) -> Vec<String> {
        self.object_menu.queues.last().map(|w| w.queue.lines.clone()).unwrap_or_default()
    }

    /// Each frame: the question, the script queue and its window.
    pub(super) fn object_menu_ui(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let mut take_loading = false;
        if let Some((Confirm::Take(pending), _)) = self.object_menu.confirm.as_mut()
            && pending.waiting_for_properties()
        {
            // Do not let input on the loading modal answer a confirmation
            // that becomes ready during the same frame.
            take_loading = true;
            if !self.build.advance_take(&self.world, pending, Instant::now()) {
                self.object_menu.confirm = None;
                self.world.notifications.push(
                    crate::world::notifications::Kind::Alert,
                    aurora_i18n::tr!("ui-context-take"),
                    self.build.status.clone(),
                    crate::world::notifications::Data::None,
                );
            } else if pending.waiting_for_properties() {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                if ui::context::choose(
                    ctx,
                    p,
                    "object_take_properties",
                    aurora_i18n::tr!("ui-context-take"),
                    &[aurora_i18n::tr!("build-ui-general-waiting-for-simulator-properties")],
                    &[],
                )
                .is_some()
                {
                    self.object_menu.confirm = None;
                    self.build.status.clear();
                }
            } else {
                ctx.request_repaint();
            }
        }
        if let Some((confirm, dont_ask)) = self.object_menu.confirm.as_mut()
            && !take_loading
        {
            let (id, title, text, yes, no) = match confirm {
                Confirm::Return { .. } => (
                    "object_return_confirm",
                    aurora_i18n::tr!("ui-context-return"),
                    format!(
                        "{}\n\n{}",
                        aurora_i18n::tr!("ui-context-return-to-owner-question"),
                        aurora_i18n::tr!("ui-context-return-to-owner-warning")
                    ),
                    aurora_i18n::tr!("common-ok"),
                    aurora_i18n::tr!("common-cancel"),
                ),
                Confirm::Take(pending) => (
                    "object_take_confirm",
                    aurora_i18n::tr!("ui-context-take"),
                    pending.warning.text(),
                    aurora_i18n::tr!("common-ok"),
                    aurora_i18n::tr!("common-cancel"),
                ),
                Confirm::Drop(..) => (
                    "attachment_drop_confirm",
                    aurora_i18n::tr!("ui-context-drop"),
                    aurora_i18n::tr!("ui-context-drop-question").to_string(),
                    aurora_i18n::tr!("common-yes"),
                    aurora_i18n::tr!("common-no"),
                ),
                Confirm::Scripts(kind, _) => (
                    "script_modify_confirm",
                    kind.title(),
                    aurora_i18n::tr!("ui-context-script-modify-question").to_string(),
                    aurora_i18n::tr!("common-ok"),
                    aurora_i18n::tr!("common-cancel"),
                ),
            };
            let q = Question {
                id,
                title,
                text: &text,
                yes,
                no,
                allow_ignore: !matches!(confirm, Confirm::Take(_)),
            };
            if let Some(yes) = ui::context::ask(ctx, p, &q, dont_ask)
                && let Some((confirm, dont_ask)) = self.object_menu.confirm.take()
                && yes
            {
                if dont_ask && !matches!(&confirm, Confirm::Take(_)) {
                    let s = &mut self.settings;
                    match confirm {
                        Confirm::Return { .. } => s.confirm_return_to_owner = false,
                        Confirm::Take(_) => {}
                        Confirm::Drop(..) => s.confirm_attachment_drop = false,
                        Confirm::Scripts(..) => s.confirm_script_modify = false,
                    }
                    s.save();
                }
                self.object_menu_confirmed(confirm);
            }
        }
        // the objects a recompile still works on stay listed: it waits for
        // their listing, and its saves read their scripts' rights from it
        self.build.contents.pinned = self
            .object_menu
            .queues
            .iter()
            .filter_map(|w| w.recompile.as_ref())
            .flat_map(|r| r.objects.iter().map(|o| o.id).filter(|&id| r.needs_contents(id)))
            .collect();
        // with no window open too: the last one may have closed on a save
        self.recompile_expire_held();
        if self.object_menu.queues.is_empty() {
            return;
        }
        let lua = self.world.main().is_some_and(|r| r.lua_scripts);
        let slots: Vec<usize> = self.object_menu.queues.iter().map(|w| w.slot).collect();
        for slot in slots {
            let Some(w) = self.object_menu.queues.iter_mut().find(|w| w.slot == slot) else {
                continue;
            };
            w.queue.step(&mut self.build, &self.world, Instant::now());
            let found = std::mem::take(&mut w.queue.found);
            let missed = std::mem::take(&mut w.queue.missed);
            self.recompile_step(slot, found, missed);
            let Some(w) = self.object_menu.queues.iter().find(|w| w.slot == slot) else {
                continue;
            };
            let (open, events) = ui::script_queue::show(ctx, p, slot, &w.queue, w.recompile.as_ref(), lua);
            if !open {
                // closing stops the queue, as the coroutine of a closed floater
                self.close_queue(ctx, slot);
                continue;
            }
            self.recompile_events(slot, events);
            // the last object taken out closes the window
            if self
                .object_menu
                .queues
                .iter()
                .any(|w| w.slot == slot && w.recompile.as_ref().is_some_and(|r| r.objects.is_empty()))
            {
                ui::script_queue::closed_by_user(ctx, slot);
                self.close_queue(ctx, slot);
            }
        }
        self.recompile_opening();
        self.flush_build();
    }
}

impl App {
    /// A queue window goes. A recompile that sent a save keeps waiting for
    /// its answer out of sight (`held`).
    fn close_queue(&mut self, ctx: &egui::Context, slot: usize) {
        ui::script_queue::forget_target(ctx, slot);
        self.object_menu.opening.retain(|o| o.slot != slot);
        let Some(at) = self.object_menu.queues.iter().position(|w| w.slot == slot) else {
            return;
        };
        let window = self.object_menu.queues.remove(at);
        if let Some(mut r) = window.recompile {
            // the item ids given by the saves answered so far: nothing else
            // lists those objects once the queue is gone
            for object in r.take_unlisted() {
                if let Some(idx) = self.world.objects.index_of_uuid(&object) {
                    self.build.refresh_contents(&self.world, idx);
                }
            }
            if r.closing() {
                self.object_menu.held.push(r);
            }
        }
    }
}

/// gInventory.getLinkedItemID: the item a link points to.
fn linked_item(world: &World, id: Uuid) -> Uuid {
    /// AT_LINK.
    const AT_LINK: i32 = 24;
    match world.inventory.items.get(&id) {
        Some(it) if it.asset_type == AT_LINK && !it.asset_id.is_nil() => it.asset_id,
        _ => id,
    }
}

#[cfg(test)]
mod question_tests {
    use super::*;

    /// A question goes with the object it is about, or once another one has
    /// its local id, and stays when it is about something else.
    #[test]
    fn a_question_about_another_object_stays() {
        let library = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library);
        for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(event);
        }
        let id = crate::demo::action_id(972);
        let idx = world.objects.index_of_uuid(&id).expect("the Pay cube");
        let key = world.objects.get(idx).expect("the Pay cube").key;
        let gone = ObjKey { local_id: 987_020, ..key };
        let returned = |key: ObjKey, id: Uuid| Confirm::Return {
            handle: key.region,
            objects: vec![(key.local_id, id)],
        };
        let scripts = || Confirm::Scripts(QueueKind::Reset, vec![(id, String::new())]);
        let other = crate::demo::action_id(971);
        // what was at the local id of the cube before it
        let before = Uuid::from_u128(987_021);
        for (confirm, changed, stays) in [
            (returned(key, id), other, true),
            (returned(key, id), id, false),
            (returned(key, before), other, false),
            (returned(gone, before), other, true),
            (returned(gone, before), before, false),
            (Confirm::Drop(key, id), other, true),
            (Confirm::Drop(key, id), id, false),
            (Confirm::Drop(key, before), other, false),
            (scripts(), other, true),
            (scripts(), id, false),
        ] {
            let mut menu = ObjectMenu {
                confirm: Some((confirm, false)),
                ..Default::default()
            };
            menu.drop_question(&[changed], &world);
            assert_eq!(menu.confirm.is_some(), stays);
        }
        // and a yes is for the objects asked about alone
        let asked = [(key.local_id, id), (gone.local_id, before)];
        assert_eq!(not_replaced(&world, key.region, &asked), [key.local_id, gone.local_id]);
        assert!(not_replaced(&world, key.region, &[(key.local_id, before)]).is_empty());
    }
}
