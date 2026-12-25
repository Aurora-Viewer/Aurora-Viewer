// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llaccountingcostmanager.cpp, newview/llaccountingcostmanager.h,
//   newview/llfloaterobjectweights.cpp, newview/llfloaterobjectweights.h,
//   newview/llfloatertools.cpp, newview/llfloatertools.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/llviewerobjectlist.cpp, newview/llviewerobjectlist.h,
//   newview/llviewerparcelmgr.cpp, newview/llviewerparcelmgr.h,
//   newview/llviewerregion.cpp, newview/llviewerregion.h
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Land impact and weights of the selection, and the parcel capacity, as
//! the build floater shows them (LLFloaterTools::refresh / updateLandImpacts,
//! LLFloaterObjectWeights, LLViewerObjectList::fetchObjectCosts /
//! fetchPhysicsFlags, LLAccountingCostManager; originally LGPL 2.1).
//!
//! - GetObjectCost {object_ids} → per object {linked_set_resource_cost...}
//! - ResourceCostSelected {selected_roots} → {selected: {physics, streaming, simulation}}
//! - GetObjectPhysicsData {object_ids} → per object physics shape and material
//! - ParcelPropertiesRequest at the first object → SimWideMaxPrims / TotalPrims

use super::BuildTool;
use super::edits::CapPurpose;
use crate::world::World;
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::build::{BUILD_PARCEL_SEQ, BuildCmd};
use aurora_net::{ParcelInfo, RegionHandle};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Costs are asked for again this long after the last answer while the
/// selection stays (edits change them; LL marks objects stale on updates).
const REFRESH: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, Default)]
pub struct ObjectCost {
    /// linked_set_resource_cost: the land impact of the object's linkset.
    pub linked_set: f32,
}

/// ResourceCostSelected answer.
#[derive(Debug, Clone, Copy, Default)]
pub struct Weights {
    pub download: f32,
    pub physics: f32,
    pub server: f32,
}

#[derive(Debug, Default)]
pub struct Costs {
    pub objects: HashMap<Uuid, ObjectCost>,
    /// Selection weights; `None` while unknown, Err when the request failed.
    pub weights: Option<Result<Weights, String>>,
    /// Parcel under the first selected object (None: selection on several
    /// parcels, or not known yet).
    pub parcel: Option<(RegionHandle, Arc<ParcelInfo>)>,
    /// Roots the last requests were made for, and when.
    asked: Vec<Uuid>,
    asked_at: Option<Instant>,
    parcel_seq: i32,
    /// Roots the hover tips asked the cost of (once each).
    hover_asked: std::collections::HashSet<Uuid>,
}

/// LLViewerObjectList::fetchPhisicsFlagsCoro's MAX_CONCURRENT_PHYSICS_REQUESTS:
/// the most objects one GetObjectPhysicsData request names.
const SHAPE_BATCH: usize = 256;
/// One request per region at most this often, while objects wait.
const SHAPE_SEND_EVERY: Duration = Duration::from_millis(500);
/// An object asked for and not answered (a failed request, a region without
/// the capability) is asked again after this long.
const SHAPE_RETRY: Duration = Duration::from_secs(30);
/// Ids kept before those of objects gone are dropped.
const SHAPE_KEEP: usize = 16384;

/// Physics shape types by object id: LLViewerObject::mPhysicsShapeType and
/// its mPhysicsShapeUnknown, which getPhysicsShapeType turns into a
/// GetObjectPhysicsData request (LLViewerObjectList::updatePhysicsFlags /
/// fetchPhysicsFlags). By id, not by local id: the objects of neighbouring
/// regions can share one.
#[derive(Debug, Default)]
pub struct ShapeTypes {
    pub known: HashMap<Uuid, u8>,
    asked: HashMap<Uuid, Instant>,
    sent_at: HashMap<RegionHandle, Instant>,
}

impl ShapeTypes {
    /// A GetObjectPhysicsData answer: 0 Prim, 1 None, 2 Convex hull; an id
    /// left out or out of range stays unknown.
    fn received(&mut self, ids: &[Uuid], v: &Llsd) {
        for id in ids {
            let d = &v[id.to_string().as_str()];
            let kind = d["PhysicsShapeType"].as_i32();
            if d.has("PhysicsShapeType") && (0..=2).contains(&kind) {
                self.known.insert(*id, kind as u8);
            }
        }
    }

    /// The ids of `wanted` to ask for now, by region: those neither known
    /// nor asked for in the last SHAPE_RETRY, SHAPE_BATCH at most per
    /// region, each region once per SHAPE_SEND_EVERY.
    fn due(&mut self, wanted: &[(Uuid, RegionHandle)], now: Instant) -> Vec<(RegionHandle, Vec<Uuid>)> {
        let mut by_region: Vec<(RegionHandle, Vec<Uuid>)> = Vec::new();
        for &(id, region) in wanted {
            if self.known.contains_key(&id) || self.asked.get(&id).is_some_and(|t| now.duration_since(*t) < SHAPE_RETRY) {
                continue;
            }
            if self.sent_at.get(&region).is_some_and(|t| now.duration_since(*t) < SHAPE_SEND_EVERY) {
                continue;
            }
            let list = match by_region.iter_mut().find(|(h, _)| *h == region) {
                Some((_, list)) => list,
                None => {
                    by_region.push((region, Vec::new()));
                    &mut by_region.last_mut().expect("just pushed").1
                }
            };
            if list.len() < SHAPE_BATCH {
                list.push(id);
            }
        }
        for (region, list) in &by_region {
            self.sent_at.insert(*region, now);
            for id in list {
                self.asked.insert(*id, now);
            }
        }
        by_region
    }

    /// Forget the objects gone, once the maps have grown.
    fn trim(&mut self, world: &World) {
        if self.known.len() + self.asked.len() > SHAPE_KEEP {
            self.known.retain(|id, _| world.objects.index_of_uuid(id).is_some());
            self.asked.retain(|id, _| world.objects.index_of_uuid(id).is_some());
        }
    }
}

impl BuildTool {
    /// An object's physics shape type, once known: the last
    /// GetObjectPhysicsData answer, or ObjectPhysicsProperties after an edit
    /// of the selection.
    pub fn shape_type(&self, object: &crate::world::objects::Object) -> Option<u8> {
        self.shape_types.known.get(&object.full_id).copied()
    }

    /// Ask the regions for the shape types O11 is missing.
    pub fn request_shape_types(&mut self, world: &World, wanted: &[(Uuid, RegionHandle)]) {
        self.shape_types.trim(world);
        for (region, list) in self.shape_types.due(wanted, Instant::now()) {
            if list.is_empty() {
                continue;
            }
            let body = llsd_map! { "object_ids" => Llsd::Array(list.iter().map(|u| Llsd::from(*u)).collect()) };
            self.cap(region, "GetObjectPhysicsData", false, body, CapPurpose::ShapeTypes(list));
        }
    }

    /// ObjectPhysicsProperties (the answer to an edit of the selection): by
    /// local id, so the shape type is kept by id for the selected prims only.
    pub fn on_physics_properties(&mut self, world: &World, list: Vec<(u32, aurora_net::build::PhysicsParams)>) {
        let selected: Vec<(u32, Uuid)> = self
            .sel_prims(world)
            .into_iter()
            .filter_map(|i| world.objects.get(i).map(|o| (o.key.local_id, o.full_id)))
            .collect();
        for (local_id, params) in list {
            for (_, id) in selected.iter().filter(|(l, _)| *l == local_id) {
                self.shape_types.known.insert(*id, params.shape_type);
            }
            self.physics.insert(local_id, params);
            self.physics_materials_known.insert(local_id);
        }
    }
}

impl Costs {
    /// Total and remaining capacity (updateLandImpacts): min(parcel's
    /// sim-wide max, region capacity) and that minus the sim-wide count.
    pub fn capacity(&self, world: &World) -> Option<(i32, i32)> {
        let (handle, p) = self.parcel.as_ref()?;
        // SimStats ObjectCapacity (LLViewerRegion::getMaxTasks), 0 until known
        let max_tasks = world.regions.get(handle).map(|r| r.max_tasks).unwrap_or(0);
        Some(capacity_of(p, max_tasks))
    }
}

impl Costs {
    /// Whether an object's cost is still to be asked for: true once each.
    pub fn ask_once(&mut self, root: Uuid) -> bool {
        !self.objects.contains_key(&root) && self.hover_asked.insert(root)
    }
}

impl BuildTool {
    /// GetObjectCost for several objects of a region.
    pub fn ask_costs(&mut self, handle: RegionHandle, ids: Vec<Uuid>) {
        let body = llsd_map! { "object_ids" => Llsd::Array(ids.iter().map(|u| Llsd::from(*u)).collect()) };
        self.cap(handle, "GetObjectCost", false, body, CapPurpose::ObjectCost(ids));
    }

    /// Land impact of the selection: the linkset cost of each distinct root
    /// (LLSelectMgr::getSelectedLinksetCost, attachments excluded), or
    /// None while one is unknown.
    pub fn land_impact(&self, world: &World) -> Option<f32> {
        let mut total = 0.0;
        for r in self.roots(world) {
            let o = world.objects.get(r)?;
            if o.parent_id != 0 {
                continue;
            }
            total += self.costs.objects.get(&o.full_id)?.linked_set;
        }
        Some(total)
    }

    /// Land impact of a hovered object for the hover tips' card: known, or
    /// asked once with GetObjectCost (the Legacy Viewer's hover selection
    /// fetches it the same way, LLSelectMgr::getHoverObjects).
    pub fn hover_land_impact(&mut self, handle: RegionHandle, root: Uuid) -> Option<f32> {
        if let Some(c) = self.costs.objects.get(&root) {
            return Some(c.linked_set);
        }
        if self.costs.hover_asked.insert(root) {
            let body = llsd_map! { "object_ids" => Llsd::Array(vec![Llsd::from(root)]) };
            self.cap(handle, "GetObjectCost", false, body, CapPurpose::ObjectCost(vec![root]));
        }
        None
    }

    /// Ask for the costs, weights, physics data and parcel when the
    /// selection changed or the last answers are old.
    pub fn refresh_costs(&mut self, world: &World) {
        let roots: Vec<(Uuid, RegionHandle, glam::Vec3)> = self
            .roots(world)
            .into_iter()
            .filter_map(|r| {
                let o = world.objects.get(r)?;
                let pos = crate::scene::Scene::object_transform(world, r, Instant::now(), 0)?.0;
                Some((o.full_id, o.key.region, pos))
            })
            .collect();
        let ids: Vec<Uuid> = roots.iter().map(|r| r.0).collect();
        let changed = ids != self.costs.asked;
        let old = self.costs.asked_at.is_none_or(|t| t.elapsed() > REFRESH);
        if ids.is_empty() {
            if changed {
                self.costs.asked.clear();
                self.costs.weights = None;
                self.costs.parcel = None;
            }
            return;
        }
        if !changed && !old {
            return;
        }
        if changed {
            self.costs.weights = None;
            self.costs.parcel = None;
        }
        self.costs.asked = ids.clone();
        self.costs.asked_at = Some(Instant::now());
        // GetObjectCost per region
        let mut by_region: HashMap<RegionHandle, Vec<Uuid>> = HashMap::new();
        for (id, h, _) in &roots {
            by_region.entry(*h).or_default().push(*id);
        }
        for (h, list) in &by_region {
            let body = llsd_map! { "object_ids" => Llsd::Array(list.iter().map(|u| Llsd::from(*u)).collect()) };
            self.cap(*h, "GetObjectCost", false, body, CapPurpose::ObjectCost(list.clone()));
        }
        // the weights come from the region of the first root
        let (_, first_region, first_pos) = roots[0];
        let body = llsd_map! { "selected_roots" => Llsd::Array(ids.iter().map(|u| Llsd::from(*u)).collect()) };
        self.cap(first_region, "ResourceCostSelected", false, body, CapPurpose::SelectionCost);
        // physics values of every selected prim (Features tab)
        let prims: Vec<(Uuid, RegionHandle)> = self
            .sel_prims(world)
            .into_iter()
            .filter_map(|i| world.objects.get(i).map(|o| (o.full_id, o.key.region)))
            .collect();
        let mut by_region: HashMap<RegionHandle, Vec<Uuid>> = HashMap::new();
        for (id, h) in prims {
            by_region.entry(h).or_default().push(id);
        }
        for (h, list) in by_region {
            let body = llsd_map! { "object_ids" => Llsd::Array(list.iter().map(|u| Llsd::from(*u)).collect()) };
            self.cap(h, "GetObjectPhysicsData", false, body, CapPurpose::PhysicsData(list));
        }
        // the parcel under the first object, unless the selection spans
        // several regions (LLCrossParcelFunctor, coarse version)
        if by_region_count(&roots) == 1
            && !self.attachment_selected(world)
            && let Some(off) = world.region_offset(first_region)
        {
            let l = first_pos - off;
            self.costs.parcel_seq = BUILD_PARCEL_SEQ + (self.costs.parcel_seq + 1 - BUILD_PARCEL_SEQ).rem_euclid(1000);
            // LLViewerParcelMgr::selectParcelAt: one 4 m cell, snapped to the parcel
            let (x, y) = ((l.x / 4.0).floor() * 4.0, (l.y / 4.0).floor() * 4.0);
            self.send(BuildCmd::ParcelRequest {
                handle: first_region,
                sequence: self.costs.parcel_seq,
                snap: true,
                west: x + 1.0,
                south: y + 1.0,
                east: x + 3.0,
                north: y + 3.0,
            });
        }
    }

    /// A capability answer (NetEvent::CapReply).
    pub fn on_cap_reply(&mut self, world: &mut World, tag: u64, result: Result<Llsd, String>) {
        let Some(purpose) = self.caps.remove(&tag) else { return };
        match purpose {
            CapPurpose::ObjectCost(ids) => {
                let Ok(v) = result else { return };
                for id in ids {
                    let c = &v[id.to_string().as_str()];
                    if c.is_undef() {
                        continue;
                    }
                    self.costs.objects.insert(
                        id,
                        ObjectCost {
                            linked_set: c["linked_set_resource_cost"].as_f32(),
                        },
                    );
                }
                if self.costs.objects.len() > 4096 {
                    self.costs.objects.clear();
                }
            }
            CapPurpose::AreaSearchCost => {}
            CapPurpose::SelectionCost => {
                self.costs.weights = Some(result.map(|v| {
                    let s = &v["selected"];
                    Weights {
                        download: s["streaming"].as_f32(),
                        physics: s["physics"].as_f32(),
                        server: s["simulation"].as_f32(),
                    }
                }));
            }
            CapPurpose::PhysicsData(ids) => {
                let Ok(v) = result else { return };
                let mut received = 0;
                for id in &ids {
                    let d = &v[id.to_string().as_str()];
                    if !d.has("PhysicsShapeType") || !(0..=2).contains(&d["PhysicsShapeType"].as_i32()) {
                        continue;
                    }
                    if let Some(o) = world.objects.index_of_uuid(id).and_then(|i| world.objects.get(i)) {
                        // LLViewerObjectList::fetchPhisicsFlagsCoro: material
                        // values are optional. A shape-only reply must retain
                        // the existing material, not turn missing fields into zero.
                        let params = self.physics.entry(o.key.local_id).or_default();
                        params.shape_type = d["PhysicsShapeType"].as_i32() as u8;
                        self.shape_types.known.insert(*id, params.shape_type);
                        if d.has("Density") {
                            params.density = d["Density"].as_f32();
                            params.friction = d["Friction"].as_f32();
                            params.restitution = d["Restitution"].as_f32();
                            params.gravity_multiplier = d["GravityMultiplier"].as_f32();
                            self.physics_materials_known.insert(o.key.local_id);
                        }
                        received += 1;
                    }
                }
                if received == ids.len()
                    && let Some(job) = self.replacement.job.as_mut()
                    && job.physics_request == Some(tag)
                {
                    job.physics_request = None;
                }
            }
            CapPurpose::ShapeTypes(ids) => {
                // a failed request is asked again once SHAPE_RETRY has passed
                let Ok(v) = result else { return };
                self.shape_types.received(&ids, &v);
            }
            CapPurpose::CreateTaskItem(object) => self.on_task_item_created(object, result),
            other => self.on_media_reply(world, other, result),
        }
    }

    /// ParcelProperties answering our request (NetEvent::SelectedParcel).
    pub fn on_selected_parcel(&mut self, handle: RegionHandle, sequence: i32, parcel: Arc<ParcelInfo>) {
        if sequence == self.costs.parcel_seq {
            self.costs.parcel = Some((handle, parcel));
        } else {
            self.land.on_selected_parcel(handle, sequence, parcel);
        }
    }

    /// Forget the costs of objects that changed (link, unlink, shape).
    pub fn costs_stale(&mut self) {
        self.costs.asked_at = None;
    }
}

/// min(sim-wide max, region capacity) and that minus the sim-wide count.
fn capacity_of(p: &ParcelInfo, max_tasks: u32) -> (i32, i32) {
    let mut total = p.sim_max_prims;
    if max_tasks > 0 {
        total = total.min(max_tasks as i32);
    }
    (total, total - p.sim_total_prims)
}

fn by_region_count(roots: &[(Uuid, RegionHandle, glam::Vec3)]) -> usize {
    let mut v: Vec<RegionHandle> = roots.iter().map(|r| r.1).collect();
    v.sort_unstable();
    v.dedup();
    v.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_is_min_of_parcel_and_region() {
        let p = ParcelInfo {
            sim_max_prims: 15000,
            sim_total_prims: 49,
            ..Default::default()
        };
        assert_eq!(capacity_of(&p, 0), (15000, 14951));
        assert_eq!(capacity_of(&p, 7031), (7031, 6982));
    }
    /// O11's requests: at most SHAPE_BATCH ids per region, one request per
    /// region each SHAPE_SEND_EVERY, an id asked once until SHAPE_RETRY,
    /// and never one already known.
    #[test]
    fn shape_types_are_asked_in_batches_per_region() {
        let mut types = ShapeTypes::default();
        let ids: Vec<(Uuid, RegionHandle)> = (0..300u128)
            .map(|n| (Uuid::from_u128(n + 1), if n < 290 { 1 } else { 2 }))
            .collect();
        let now = Instant::now();
        let due = types.due(&ids, now);
        assert_eq!(due.len(), 2);
        assert_eq!(due[0], (1, ids[..SHAPE_BATCH].iter().map(|i| i.0).collect::<Vec<_>>()));
        assert_eq!(due[1].1.len(), 10);
        // the same region waits, then gets the rest of its objects
        assert!(types.due(&ids, now + Duration::from_millis(100)).is_empty());
        let later = types.due(&ids, now + SHAPE_SEND_EVERY);
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].1.len(), 290 - SHAPE_BATCH);
        // the answer: an id with a type in range is known, the others stay unknown
        let first = ids[0].0;
        let second = ids[1].0;
        let mut answer = Llsd::new_map();
        answer.insert(first.to_string(), llsd_map! { "PhysicsShapeType" => 1 });
        answer.insert(second.to_string(), llsd_map! { "PhysicsShapeType" => 7 });
        types.received(&[first, second], &answer);
        assert_eq!(types.known.get(&first), Some(&1));
        assert!(!types.known.contains_key(&second));
        // after SHAPE_RETRY, only the unanswered ids are asked again
        let retry = types.due(&ids[..2], now + SHAPE_RETRY);
        assert_eq!(retry, vec![(1, vec![second])]);
    }
}
