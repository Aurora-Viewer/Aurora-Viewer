// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsareasearch.cpp, newview/fsareasearch.h
//     Copyright (c) 2012 Techwolf Lupindo
//     originally LGPL 2.1 only
//     with changes by Cron Stardust (patches: prim count, price, zoom to)
//     and Ansariel Hiller (FIRE-15755, agent parcel filter)
//   newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvactions.h, newview/rlvcommon.cpp,
//   newview/rlvcommon.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp, newview/rlvhandler.h
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Area Search's live data and bounded ObjectSelect/ObjectDeselect requests.
//! FSAreaSearch::findObjects / processRequestQueue / requestObjectProperties
//! (indra/newview/fsareasearch.cpp). Avatars are excluded; attachments are opt-in.
mod prices;

use super::*;
use crate::object_stage::Place;
use crate::ui::area_search::{Action, Env, Facts, MenuLocks, Row};
use crate::world::objects::{ObjKey, Object, ObjectStore};
use aurora_net::build::{BuildCmd, ObjectProps};
use rayon::prelude::*;
use std::collections::{HashMap, VecDeque};
use std::time::Duration;
use uuid::Uuid;

/// Most objects whose details one region is asked for at a time, three full
/// packets, all of them at once. The next ones go once no more than `REFILL`
/// are left without an answer (FSAreaSearch::processRequestQueue).
const IN_FLIGHT: usize = 254 * 3;
const REFILL: usize = 255 + 128;
/// Between two readings of the object list (Firestorm's REFRESH_INTERVAL is
/// 1 s), and while the region answers, to show what came and ask for the next
/// ones (its MIN_REFRESH_INTERVAL).
const READING: Duration = Duration::from_millis(500);
const READING_ANSWERS: Duration = Duration::from_millis(250);
const TIMEOUT: Duration = Duration::from_secs(30);
/// Within this height of the agent, an object is on the same level: the whole
/// place with its floors, not the other platforms of the sky, usually hundreds
/// of metres away.
const SAME_LEVEL: f64 = 50.0;
/// Between two touches of the menu's selection (FSAreaSearchTouchTimer).
const TOUCH_SPACING: Duration = Duration::from_millis(200);

/// What RLVa hides of the right-click menu opened on the rows `ids`:
/// FSPanelAreaSearchList::onContextMenuItemVisibleRLV (indra/newview/
/// fsareasearch.cpp). Nothing with RLVa off, everything under @interact or
/// for a row whose object is gone; otherwise each word is refused as soon
/// as one row's object refuses it, with the checks the actions themselves
/// meet when sent: a touch and a sit without a picked point. The teleport
/// is asked as a local one whatever the distance
/// (`rlva_can_teleport_local`).
fn menu_locks(world: &World, ids: &[Uuid], now: Instant) -> MenuLocks {
    if !world.rlva.enabled() {
        return MenuLocks::default();
    }
    if world.rlva.has("interact") {
        return MenuLocks::ALL;
    }
    // RlvActions::canBuyObject: @buy, whatever the object
    let mut locks = MenuLocks {
        buy: world.rlva.has("buy"),
        ..MenuLocks::default()
    };
    for id in ids {
        let Some((idx, o)) = world.objects.index_of_uuid(id).and_then(|i| Some((i, world.objects.get(i)?))) else {
            return MenuLocks::ALL;
        };
        locks.touch |= !world.rlva_can_touch(o.key.region, o.key.local_id);
        locks.edit |= !world.rlva_can_edit(idx);
        locks.delete |= !world.rlva_can_delete_or_return_object(idx);
        locks.sit |= !world.rlva_allows_command(
            &NetCommand::RequestSit {
                handle: o.key.region,
                target: *id,
                offset: Vec3::ZERO,
            },
            Uuid::nil(),
        );
        locks.teleport |= !Scene::object_transform(world, idx, now, 0).is_some_and(|xf| {
            let (x, y) = crate::ui::minimap::to_global(world, xf.0);
            world.rlva_can_teleport_local(glam::DVec3::new(x, y, f64::from(xf.0.z)))
        });
        if locks == MenuLocks::ALL {
            break;
        }
    }
    locks
}

#[derive(Default)]
pub(super) struct Feed {
    /// Touches waiting for their turn: when, which object.
    touches: VecDeque<(Instant, Uuid)>,
    props: HashMap<Uuid, ObjectProps>,
    /// What the vendors ask, those paid through a script.
    prices: prices::Prices,
    costs: HashMap<Uuid, f32>,
    /// Shown as they are while the region is asked for them again, after
    /// Refresh or on opening the window again.
    old_props: HashSet<Uuid>,
    old_costs: HashSet<Uuid>,
    cost_pending: HashMap<u64, (Instant, Vec<Uuid>)>,
    cost_asked: HashMap<Uuid, Instant>,
    requests: HashMap<Uuid, (ObjKey, Instant)>,
    recent: HashMap<Uuid, Instant>,
    last_request: Option<Instant>,
    next: Option<Instant>,
    /// The region answered since the last reading.
    answered: bool,
    /// When the window opened, until everything around has its name.
    opened: Option<Instant>,
    /// When the first vendor was asked, until none has its price to come.
    pricing: Option<Instant>,
    region: Option<aurora_net::RegionHandle>,
    seeded: bool,
    scope: (bool, bool, bool, bool, bool, bool, bool),
}

impl Feed {
    pub(super) fn expects(&self, id: &Uuid) -> bool {
        self.recent.get(id).is_some_and(|until| Instant::now() < *until)
    }

    /// The touches of these objects still waiting are not sent.
    pub(super) fn drop_touches(&mut self, ids: &[Uuid]) {
        self.touches.retain(|(_, id)| !ids.contains(id));
    }

    /// The window closed: what is known of this region stays for the next
    /// opening, as FSAreaSearch keeps mObjectDetails until the region changes.
    fn close(&mut self) {
        self.seeded = false;
        self.next = None;
        self.opened = None;
        self.pricing = None;
    }

    /// Whether to read the object list again now.
    fn reading_due(&self, now: Instant) -> bool {
        let sooner = if self.answered { READING - READING_ANSWERS } else { Duration::ZERO };
        self.next.is_none_or(|t| now + sooner >= t)
    }

    /// Ask again for everything known. Firestorm's Refresh empties the list
    /// first (refreshList(true)); here the old values show until the new ones
    /// come, and what is missing is asked for before them.
    fn renew(&mut self, now: Instant) {
        self.old_props = self.props.keys().copied().collect();
        self.old_costs = self.costs.keys().copied().collect();
        self.prices.renew(now);
    }

    fn is_old(&self, id: &Uuid) -> bool {
        self.old_props.contains(id) || self.old_costs.contains(id)
    }

    /// Forget the objects that are gone.
    fn retain(&mut self, exists: impl Fn(&Uuid) -> bool) {
        self.props.retain(|id, _| exists(id));
        self.costs.retain(|id, _| exists(id));
        self.old_props.retain(&exists);
        self.old_costs.retain(&exists);
        self.prices.retain(&exists);
    }

    fn reset(&mut self) {
        // Replies and reliable duplicates can arrive after closing or crossing.
        // Preserve their provenance and outstanding counts through the timeout.
        // Touches already asked for are sent too, as the Legacy Viewer's timers.
        let requests = std::mem::take(&mut self.requests);
        let recent = std::mem::take(&mut self.recent);
        let touches = std::mem::take(&mut self.touches);
        let last_request = self.last_request;
        let cost_pending = std::mem::take(&mut self.cost_pending);
        let cost_asked = std::mem::take(&mut self.cost_asked);
        let mut prices = std::mem::take(&mut self.prices);
        prices.clear(Instant::now());
        *self = Self {
            touches,
            requests,
            recent,
            last_request,
            cost_pending,
            cost_asked,
            prices,
            ..Default::default()
        };
    }

    /// PayPriceReply: the rows take it at the next reading of the list.
    pub(super) fn on_pay_price(&mut self, object: Uuid, default: i32, buttons: &[i32]) {
        self.prices.on_reply(object, default, buttons);
    }

    pub(super) fn on_closed_properties(&mut self, props: &[ObjectProps]) {
        for p in props.iter().filter(|p| p.full) {
            self.requests.remove(&p.object_id);
        }
    }

    pub(super) fn on_properties(&mut self, props: &[ObjectProps]) {
        for p in props.iter().filter(|p| p.full) {
            self.answered |= self.requests.remove(&p.object_id).is_some();
            self.old_props.remove(&p.object_id);
            self.props.insert(p.object_id, p.clone());
        }
    }

    /// At most three 64-object capability requests in flight. Failed or partial
    /// replies wait the regular timeout before retrying; Refresh cannot bypass it.
    fn cost_batches(&mut self, candidates: &[(Uuid, ObjKey)], now: Instant) -> HashMap<aurora_net::RegionHandle, Vec<Uuid>> {
        self.cost_pending.retain(|_, (at, _)| now.saturating_duration_since(*at) < TIMEOUT);
        self.cost_asked.retain(|_, at| now.saturating_duration_since(*at) < TIMEOUT);
        let count: usize = self.cost_pending.values().map(|(_, ids)| ids.len()).sum();
        let mut remaining = 192usize.saturating_sub(count);
        let mut batches = HashMap::<_, Vec<_>>::new();
        // One batch per snapshot limits both HTTP traffic and frame-thread work.
        for &(id, key) in candidates {
            if remaining == 0 {
                break;
            }
            if (self.costs.contains_key(&id) && !self.old_costs.contains(&id)) || self.cost_asked.contains_key(&id) {
                continue;
            }
            if !batches.is_empty() && !batches.contains_key(&key.region) {
                continue;
            }
            let batch = batches.entry(key.region).or_default();
            if batch.len() == 64 {
                break;
            }
            batch.push(id);
            self.cost_asked.insert(id, now);
            remaining -= 1;
        }
        batches
    }

    pub(super) fn on_cost_reply(&mut self, tag: u64, result: &Result<aurora_llsd::Llsd, String>) {
        let Some((_, ids)) = self.cost_pending.remove(&tag) else {
            return;
        };
        if !self.seeded {
            return;
        }
        let Ok(reply) = result else {
            return;
        };
        for id in ids {
            let object = &reply[id.to_string().as_str()];
            let cost = match &object["linked_set_resource_cost"] {
                aurora_llsd::Llsd::Integer(n) => *n as f32,
                aurora_llsd::Llsd::Real(n) => *n as f32,
                _ => continue,
            };
            if cost.is_finite() && cost >= 0.0 {
                self.costs.insert(id, cost);
                self.old_costs.remove(&id);
                self.cost_asked.remove(&id);
            }
        }
        self.next = None;
    }
    fn requests(&mut self, candidates: &[(Uuid, ObjKey)], now: Instant) -> HashMap<aurora_net::RegionHandle, Vec<u32>> {
        self.recent.retain(|_, until| now < *until);
        // A scope change cannot cancel a packet already sent. Keep counting it
        // until its reply or timeout, even if its row is now outside the list.
        let known = |id: &Uuid| self.props.contains_key(id) && !self.old_props.contains(id);
        self.requests
            .retain(|id, (_, sent)| now.saturating_duration_since(*sent) < TIMEOUT && !known(id));
        let mut counts = HashMap::<_, usize>::new();
        for (key, _) in self.requests.values() {
            *counts.entry(key.region).or_default() += 1;
        }
        // still busy with the last ones: nothing more at this reading
        let busy: HashSet<_> = counts.iter().filter(|(_, n)| **n > REFILL).map(|(region, _)| *region).collect();
        let mut packets = HashMap::<_, Vec<u32>>::new();
        for &(id, key) in candidates {
            if busy.contains(&key.region) || known(&id) || self.requests.contains_key(&id) {
                continue;
            }
            let count = counts.entry(key.region).or_default();
            let packet = packets.entry(key.region).or_default();
            if *count >= IN_FLIGHT {
                continue;
            }
            packet.push(key.local_id);
            *count += 1;
            self.requests.insert(id, (key, now));
            self.recent.insert(id, now + TIMEOUT);
            self.last_request = Some(now);
        }
        packets.retain(|_, ids| !ids.is_empty());
        packets
    }
}

/// Validated ancestry, before any metadata request. Attachment roots remain
/// roots even though their parent is an avatar (isSearchableObject/root-edit).
struct Placement {
    position: Vec3,
    attachment: bool,
    child: bool,
    wearer: Option<usize>,
}
fn placement(store: &ObjectStore, original: &Object) -> Option<Placement> {
    if original.is_avatar() || original.is_client_preview() || original.full_id.is_nil() {
        return None;
    }
    let mut object = original;
    let mut pos = object.position;
    for depth in 0..64 {
        if object.parent_id == 0 {
            return pos.is_finite().then_some(Placement {
                position: pos,
                attachment: original.is_attachment(),
                child: original.parent_id != 0,
                wearer: None,
            });
        }
        let parent = store.parent_of(object)?;
        object = store.get(parent)?;
        if object.is_client_preview() {
            return None;
        }
        if object.is_avatar() {
            // The live snapshot resolves the bone-anchored world transform.
            return Some(Placement {
                position: object.position,
                attachment: true,
                child: depth != 0,
                wearer: Some(parent),
            });
        }
        pos = object.position + object.rotation * pos;
    }
    None
}
impl App {
    pub(super) fn area_search_build_properties(&self, props: Vec<ObjectProps>, area_reads: &HashSet<Uuid>) -> Vec<ObjectProps> {
        if area_reads.is_empty() {
            return props;
        }
        let used: HashSet<_> = self
            .build
            .highlighted(&self.world)
            .into_iter()
            .chain(self.inspect_prims())
            .filter_map(|(i, _)| self.world.objects.get(i).map(|o| o.full_id))
            .collect();
        for_build(props, area_reads, &self.build.props, used, self.object_menu.take_property_ids())
    }

    pub(super) fn demo_area_search(&mut self, mode: &str) {
        self.panels.area_search = true;
        self.panels.people = false;
        self.panels.chat = false;
        self.panels.minimap = false;
        self.area_search_ui.table.filters = Default::default();
        self.area_search_ui.demo_controls(mode);
        let has = |option: &str| mode.split(',').any(|o| o == option);
        self.area_search_ui.demo_menu = has("menu");
        self.area_search_ui.demo_select = has("select") || has("card");
        self.area_search_ui.table.filters.parcel_only = has("parcel");
        self.area_search_ui.table.filters.sale = has("sale");
        if has("search") {
            self.area_search_ui.table.filters.query = aurora_i18n::tr!("demo-fountain").into();
        }
        let keys: Vec<_> = self
            .world
            .objects
            .iter()
            .filter(|(_, o)| o.parent_id == 0 && !o.is_avatar())
            .map(|(_, o)| o.key)
            .take(8)
            .collect();
        for (n, key) in keys.into_iter().enumerate() {
            let name = match n % 4 {
                0 => aurora_i18n::tr!("demo-fountain"),
                1 => aurora_i18n::tr!("demo-game-table"),
                2 => aurora_i18n::tr!("demo-cube-for-sale"),
                _ => aurora_i18n::tr!("demo-spare-cube"),
            };
            self.send(NetCommand::Build(BuildCmd::SetName {
                handle: key.region,
                local_ids: vec![key.local_id],
                name: name.into(),
            }));
            self.send(NetCommand::Build(BuildCmd::SetDescription {
                handle: key.region,
                local_ids: vec![key.local_id],
                description: aurora_i18n::tr!("area-search-demo-description").into(),
            }));
            if n % 2 == 0 {
                self.send(NetCommand::Build(BuildCmd::SetSaleInfo {
                    handle: key.region,
                    local_ids: vec![key.local_id],
                    sale_type: 1,
                    // (a few at 0, like demos)
                    price: if n % 12 == 6 { 0 } else { (n as i32 + 1) * 25 },
                }));
            }
        }
    }

    pub(super) fn area_search_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        // touches already asked for go on once the window is closed
        self.area_search_touches(Instant::now());
        if !self.panels.area_search {
            self.area_search_ui.closed();
            // (before `reset`, which clears it)
            let open = self.area_search_feed.seeded;
            // what is kept is this region's
            if self.area_search_feed.region.is_some() && self.area_search_feed.region != self.world.main_region {
                self.area_search_feed.reset();
            }
            if open {
                self.area_search_feed.close();
                self.area_search_ui.table.replace(Vec::new());
                self.area_search_ui.selection.reset();
                self.area_search_ui.stage.stage.clear(&self.scene);
            }
            if self
                .area_search_feed
                .last_request
                .is_some_and(|t| Instant::now().saturating_duration_since(t) >= TIMEOUT)
            {
                self.area_search_feed.requests.clear();
                self.area_search_feed.recent.clear();
                self.area_search_feed.last_request = None;
            }
            return;
        }
        let now = Instant::now();
        let refresh = std::mem::take(&mut self.area_search_ui.refresh);
        if self.area_search_feed.region != self.world.main_region {
            self.area_search_feed.reset();
            self.area_search_feed.region = self.world.main_region;
            self.area_search_ui.selection.reset();
        }
        if !self.area_search_feed.seeded {
            // what an earlier opening read can have changed since
            self.area_search_feed.renew(now);
            let feed = &self.area_search_feed;
            let read: Vec<_> = self
                .build
                .props
                .values()
                .filter(|p| !feed.props.contains_key(&p.object_id))
                .cloned()
                .collect();
            self.area_search_feed.on_properties(&read);
            self.area_search_feed.seeded = true;
            self.area_search_feed.opened = Some(now);
        }
        if refresh {
            self.area_search_feed.renew(now);
            // Keep outstanding requests: repeated Refresh must not bypass the cap.
            self.area_search_feed.next = None;
        }
        let filters = &self.area_search_ui.table.filters;
        let scope = (
            filters.children,
            filters.parcel_only,
            filters.neighbors,
            filters.include_attachments,
            filters.exclude_physical,
            filters.exclude_temporary,
            filters.exclude_probes,
        );
        if self.area_search_feed.scope != scope {
            self.area_search_feed.scope = scope;
            self.area_search_feed.next = None;
        }
        if self.area_search_feed.reading_due(now) {
            self.area_search_feed.next = Some(now + READING);
            self.area_search_feed.answered = false;
            self.area_search_snapshot(now);
        }
        let parcel_part = self
            .world
            .parcel
            .as_ref()
            .is_none_or(|p| p.bitmap.iter().any(|cells| *cells != 0xff) || p.bitmap.is_empty());
        let neighbours = self.world.regions.len() > 1;
        let parcel_known = self.world.parcel.as_ref().is_some_and(|p| !p.bitmap.is_empty());
        let draw_distance = self.settings.draw_distance;
        self.area_search_stage(ctx, now);
        let facts = self.area_search_facts();
        let world = &self.world;
        let env = Env {
            parcel_known,
            parcel_part,
            neighbours,
            draw_distance,
            locks: &|ids: &[Uuid]| menu_locks(world, ids, now),
            pics: &self.avatar_pics,
            facts,
        };
        let action = self.area_search_ui.show(ctx, p, &mut self.panels.area_search, &env);
        if let Some(action) = action {
            self.area_search_action(action, now);
        }
        let light = self.area_search_ui.stage.light;
        if light != self.settings.stage_light {
            self.settings.stage_light = light;
            self.settings.save();
        }
        let columns = self.area_search_ui.saved_columns();
        let defaults = std::mem::take(&mut self.area_search_ui.save_defaults);
        if defaults {
            self.settings.area_search = self.area_search_ui.defaults();
            self.settings.save();
        } else if self.settings.area_search.columns != columns {
            self.settings.area_search.columns = columns;
            self.settings.save();
        }
    }

    /// Keep the 3D view of the wide window up to date with the selection.
    fn area_search_stage(&mut self, ctx: &egui::Context, now: Instant) {
        let w = &self.world;
        let group = |root: &Uuid| super::inspect::stage_group(w, root);
        let ui = &mut self.area_search_ui;
        let roots = ui.staged().to_vec();
        ui.stage.stage.update(w, &self.scene, &roots, group, Place::World, ctx, now);
        ui.stage.light = self.settings.stage_light;
    }

    /// Figures of the one selected object, for its card.
    fn area_search_facts(&self) -> Option<Facts> {
        let id = self.area_search_ui.selection.single()?;
        let idx = self.world.objects.index_of_uuid(&id)?;
        let mut facts = Facts::default();
        let mut textures = HashSet::new();
        for prim in crate::build::family(&self.world, idx) {
            if self.world.objects.get(prim).is_none_or(Object::is_avatar) {
                continue;
            }
            let stats = self.scene.prim_stats(&self.world, prim);
            facts.triangles += stats.triangles;
            textures.extend(stats.textures);
        }
        facts.texture_memory = textures.iter().map(|id| self.scene.texture_memory(id).0).sum();
        Some(facts)
    }

    /// FSPanelAreaSearchList::onContextMenuItemClick, through the actions
    /// of the object menus (their confirmations and RLVa checks included).
    fn area_search_action(&mut self, action: Action, now: Instant) {
        use ui::context::CtxAction;
        let position = |app: &Self, id: &Uuid| {
            app.world
                .objects
                .index_of_uuid(id)
                .and_then(|idx| Scene::object_transform(&app.world, idx, now, 0))
                .map(|xf| xf.0)
        };
        match action {
            Action::Inspect(ids) => self.inspect_objects(&ids),
            Action::Zoom(id) => {
                if let Some(pos) = position(self, &id) {
                    self.on_ctx_action(CtxAction::Zoom(pos, None));
                }
            }
            Action::ScriptInfo(ids) => {
                for id in ids {
                    self.on_ctx_action(CtxAction::ScriptInfo(id));
                }
            }
            // FSAreaSearchTouchTimer: one every 0.2 s, in the selection's order
            Action::Touch(ids) => {
                let start = self
                    .area_search_feed
                    .touches
                    .back()
                    .map_or(now, |(t, _)| (*t + TOUCH_SPACING).max(now));
                for (n, id) in ids.into_iter().enumerate() {
                    self.area_search_feed.touches.push_back((start + TOUCH_SPACING * n as u32, id));
                }
            }
            // sitOnObject: AgentRequestSit with no offset, and no @standtp
            // origin (it does not call RlvHandler::setSitSource)
            Action::Sit(id) => {
                self.world.rlva.sitting.no_sit_source = true;
                self.on_ctx_action(CtxAction::Sit {
                    target: id,
                    offset: Vec3::ZERO,
                });
                self.world.rlva.sitting.no_sit_source = false;
            }
            // gAgent.teleportViaLocation(getPositionGlobal())
            Action::Teleport(id) => {
                if let Some(pos) = position(self, &id) {
                    self.teleport_render_pos(pos);
                }
            }
            Action::Edit(ids) => {
                if self.select_objects(&ids) && !self.build.selection.is_empty() {
                    self.build.open_build(crate::build::Tool::Edit);
                    self.build.edit_mode = crate::build::EditMode::Move;
                }
                self.flush_build();
            }
            Action::Return(ids) => self.ask_return_objects(&ids),
            Action::Delete(ids) => {
                // (checked again once confirmed)
                let Some(ids) = self.selectable(&ids) else { return };
                match crate::build::delete_asks(&self.world, &ids) {
                    Some(warning) => self.delete_confirm = Some((DeleteAsked::Rows(ids), warning)),
                    None => self.delete_objects(&ids),
                }
            }
            Action::Blacklist(ids) => {
                // the rows chosen, never the rest of a selection of the build
                // tools one of them is in; a linked part's row is that part
                // alone (FSPanelAreaSearchList kills the row's own object)
                let rows: Vec<(Uuid, Uuid)> = ids
                    .iter()
                    .filter_map(|id| {
                        let idx = self.world.objects.index_of_uuid(id)?;
                        let root = self.world.objects.get(context_menu::linkset_root(&self.world, idx))?;
                        Some((*id, root.full_id))
                    })
                    .collect();
                for (id, part) in blacklisted(&rows) {
                    self.derender_one(id, true, part);
                }
            }
            Action::Buy(id) => self.on_ctx_action(CtxAction::Buy(id)),
            Action::Profile(id) => self.profile_ui.open(&mut self.world, id),
            Action::Group(id) => self.group_profile_ui.open(&mut self.world, id),
            // setFindOwnerText(gAgentUsername), then the search
            // (under RLVa's `@shownames` the owner column shows the stand-in
            // of our own name too, which is then what finds our objects)
            Action::FilterMine => {
                let name = self
                    .world
                    .social
                    .name_in(crate::world::names::NameScope::Roster, &self.world.agent_id);
                let name = if self.world.rlva.has("shownames") {
                    crate::world::rlva::privacy::anonymous_named(&name).display_name.clone()
                } else {
                    name
                };
                self.area_search_ui.table.filters.owner = name;
                self.area_search_ui.reveal_search();
            }
        }
    }

    /// Selects these objects for an action on them; false, with a notice,
    /// when none can be (`selectable`).
    pub(super) fn select_objects(&mut self, ids: &[Uuid]) -> bool {
        let Some(ids) = self.selectable(ids) else { return false };
        let idxs: Vec<usize> = ids.iter().filter_map(|id| self.world.objects.index_of_uuid(id)).collect();
        let selected = self.build.select_many(&mut self.world, &self.settings.build, &idxs);
        if selected {
            // (none left of them: the tools stay as they were)
            self.settings.build.edit_linked &= self.build.selection.is_empty();
        }
        selected
    }

    /// Those of these objects the build tools take now; None, with a notice,
    /// while their Replace holds the selection (the action would go to the
    /// object being replaced instead), or when "Select only my objects" and
    /// the options beside it, or RLVa, leave every one out (LLSelectMgr::
    /// canSelectObject, where the action then does nothing without a word).
    /// None too once they are all gone: what is selected then stays.
    pub(super) fn selectable(&mut self, ids: &[Uuid]) -> Option<Vec<Uuid>> {
        if self.replace_holds() {
            return None;
        }
        let present: Vec<(Uuid, usize)> = ids
            .iter()
            .filter_map(|id| Some((*id, self.world.objects.index_of_uuid(id)?)))
            .collect();
        if present.is_empty() {
            return None;
        }
        let idxs: Vec<usize> = present.iter().map(|(_, idx)| *idx).collect();
        let together: HashSet<usize> = crate::build::selected_together(&self.world, &self.settings.build, &idxs)
            .into_iter()
            .collect();
        let taken: Vec<Uuid> = present
            .iter()
            .filter(|(_, idx)| together.contains(idx))
            .map(|(id, _)| *id)
            .collect();
        if taken.is_empty() {
            // (what may not be selected at all is RLVa's: @edit, @fartouch…)
            let text = if idxs.iter().any(|&idx| crate::build::selectable(&self.world, idx)) {
                aurora_i18n::tr!("area-search-select-only-left-out")
            } else {
                aurora_i18n::tr!("rlva-blocked")
            };
            self.world.notifications.push(
                crate::world::notifications::Kind::Alert,
                aurora_i18n::tr!("toolbar-command-area-search"),
                text,
                crate::world::notifications::Data::None,
            );
            return None;
        }
        Some(taken)
    }

    /// Whether the build tools' Replace holds the selection, with a notice
    /// that says so.
    fn replace_holds(&mut self) -> bool {
        let holds = self.build.replacement_active();
        if holds {
            self.world.notifications.push(
                crate::world::notifications::Kind::Alert,
                aurora_i18n::tr!("replace-button"),
                aurora_i18n::tr!("replace-holds-selection"),
                crate::world::notifications::Data::None,
            );
        }
        holds
    }

    /// Delete to the trash, confirmed: the objects of the rows chosen, one
    /// or several, and no other object selected before.
    pub(super) fn delete_objects(&mut self, ids: &[Uuid]) {
        if !self.select_objects(ids) {
            return;
        }
        self.build.delete(&mut self.world);
        self.flush_build();
    }

    /// FSPanelAreaSearchList::touchObject when its turn comes: ObjectGrab
    /// then ObjectDeGrab with an empty pick (LLPickInfo's defaults).
    fn area_search_touches(&mut self, now: Instant) {
        while let Some(&(at, id)) = self.area_search_feed.touches.front() {
            if at > now {
                break;
            }
            self.area_search_feed.touches.pop_front();
            let Some(key) = self
                .world
                .objects
                .index_of_uuid(&id)
                .and_then(|idx| self.world.objects.get(idx))
                .map(|o| o.key)
            else {
                continue;
            };
            let surface = aurora_net::TouchSurface::default();
            self.send(NetCommand::ObjectGrab {
                handle: key.region,
                local_id: key.local_id,
                offset: Vec3::ZERO,
                surface,
            });
            self.send(NetCommand::ObjectRelease {
                handle: key.region,
                local_id: key.local_id,
                surface,
            });
        }
    }

    fn area_search_snapshot(&mut self, now: Instant) {
        self.area_search_feed.retain(|id| self.world.objects.index_of_uuid(id).is_some());
        let world = &self.world;
        let props = &self.area_search_feed.props;
        let area_costs = &self.area_search_feed.costs;
        let prices = &self.area_search_feed.prices;
        let store = &world.objects;
        let agent = world.agent_global().unwrap_or_default();
        let origin = world.main_origin().unwrap_or_default();
        let bitmap = world.parcel.as_ref().map(|p| p.bitmap.as_slice()).unwrap_or_default();
        let regions: HashSet<_> = world.regions.keys().copied().collect();
        let filters = &self.area_search_ui.table.filters;
        let children = filters.children;
        let parcel_only = self.area_search_ui.table.filters.parcel_only;
        let neighbors = self.area_search_ui.table.filters.neighbors;
        let region = world.main_region;
        let rows: Vec<_> = store
            .slots
            .par_iter()
            .enumerate()
            .filter_map(|(index, o)| {
                let o = o.as_ref()?;
                if !regions.contains(&o.key.region) || (!neighbors && Some(o.key.region) != region) {
                    return None;
                }
                let place = placement(store, o)?;
                if (!children && place.child)
                    || (!filters.include_attachments && place.attachment)
                    || (filters.exclude_physical && o.update_flags & 1 != 0)
                    || (filters.exclude_temporary && o.update_flags & (1 << 29) != 0)
                    || (filters.exclude_probes && o.extra.reflection_probe.is_some())
                {
                    return None;
                }
                let pos = if place.attachment {
                    let transform = Scene::object_transform(world, index, now, 0)?;
                    let position = if transform.2 {
                        // HUD coordinates are screen-space; their useful world
                        // distance and parcel are those of their wearer.
                        Scene::object_transform(world, place.wearer?, now, 0)?.0
                    } else {
                        transform.0
                    };
                    position - world.region_offset(o.key.region)?
                } else {
                    place.position
                };
                let (x, y) = aurora_net::handle_to_origin(o.key.region);
                let global = glam::DVec3::new(f64::from(x), f64::from(y), 0.0) + pos.as_dvec3();
                let on_parcel = crate::world::landmarks::in_parcel(bitmap, origin, global);
                if parcel_only && !on_parcel {
                    return None;
                }
                let mut row = Row::default();
                row.id = o.full_id;
                if !crate::ui::area_search::model::within_reach(global, agent) {
                    return None;
                }
                row.distance = global.distance(agent) as f32;
                row.other_level = (global.z - agent.z).abs() > SAME_LEVEL;
                row.on_parcel = on_parcel;
                row.child = place.child;
                row.attachment = place.attachment;
                row.flags = o.update_flags;
                row.click_action = o.click_action;
                row.probe = o.extra.reflection_probe.is_some();
                row.media =
                    o.te.as_ref()
                        .is_some_and(|te| te.faces.iter().any(|face| face.media_flags & 1 != 0));
                row.prim_count = store.children_of(&o.key).len() as u32 + 1;
                row.land_impact = area_costs.get(&o.full_id).copied();
                row.mine = o.update_flags & ui::context::flags::OBJECT_YOU_OWNER != 0;
                if let Some(p) = props.get(&o.full_id) {
                    row.loaded = true;
                    row.name.clone_from(&p.name);
                    row.description.clone_from(&p.description);
                    row.owner_id = p.owner_id;
                    row.creator_id = p.creator_id;
                    row.last_owner_id = p.last_owner_id;
                    row.owner_mask = p.owner_mask;
                    row.group_id = p.group_id;
                    if row.owner_id.is_nil() && !row.group_id.is_nil() {
                        row.owner_id = row.group_id;
                    }
                    row.price = (p.sale_type != 0).then_some(p.sale_price);
                }
                let mut payable = prices::payable(store, o);
                row.seller = !payable.is_empty() || o.click_action == crate::interaction::code::BUY;
                // an object for sale by itself keeps that price
                if !row.loaded || row.price.is_some() {
                    payable.clear();
                }
                (row.pay, row.pay_waiting) = prices.of(&payable, now);
                // its price comes after its name
                row.pay_waiting |= !row.loaded && row.seller;
                Some(((row, o.key), payable))
            })
            .collect();
        let (rows, payable): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        // the vendors by their place in the table
        let vendors: Vec<_> = rows
            .iter()
            .zip(payable)
            .enumerate()
            .filter(|(_, (_, prims))| !prims.is_empty())
            .map(|(i, ((_, key), prims))| (i, key.region, prims))
            .collect();
        let feed = &self.area_search_feed;
        let sellers = self.area_search_ui.goes_by_prices();
        let candidates = nearest_first(&rows, sellers, |id| feed.is_old(id));
        let packets = self.area_search_feed.requests(&candidates, now);
        let pending = rows.iter().filter(|(r, _)| !r.loaded).count();
        self.area_search_ui.table.pending = pending;
        if pending == 0
            && !rows.is_empty()
            && let Some(opened) = self.area_search_feed.opened.take()
        {
            let seconds = now.saturating_duration_since(opened).as_secs_f32();
            log::info!("area search: the names of {} objects read in {seconds:.1} s", rows.len());
        }
        // Name services are requested once per distinct identity per snapshot,
        // including filtered-out rows, so late replies can produce a match.
        let mut names = HashMap::new();
        let mut group_names = HashMap::new();
        for (r, _) in &rows {
            for id in [r.owner_id, r.creator_id, r.last_owner_id]
                .into_iter()
                .filter(|id| !id.is_nil() && *id != r.group_id)
            {
                // the names as a list of people shows them: the columns
                // hide them by their own rule, below
                names.entry(id).or_insert_with(|| {
                    self.world.social.want_name(id);
                    self.world.social.name_in(crate::world::names::NameScope::Roster, &id)
                });
            }
            if !r.group_id.is_nil() {
                group_names.entry(r.group_id).or_insert_with(|| {
                    self.world
                        .land
                        .group_name(&r.group_id, &self.world.groups.groups)
                        .unwrap_or_default()
                });
            }
        }
        // RLVa `@shownames`: RLVa_hideNameIfRestricted
        // (indra/newview/fsareasearch.cpp) replaces what the owner and the
        // last owner columns show by RlvStrings::getAnonym of that text,
        // whoever it names (oneself, an `@shownames:<uuid>` exception, a
        // group); the creator column is left as it is.
        let names_hidden = self.world.rlva.has("shownames");
        let hide = move |name: String| {
            if names_hidden && !name.is_empty() {
                crate::world::rlva::privacy::anonymous_named(&name).display_name.clone()
            } else {
                name
            }
        };
        let rows = rows
            .into_par_iter()
            .map(|(mut r, _)| {
                r.owner = hide(if r.owner_id == r.group_id && !r.group_id.is_nil() {
                    group_names.get(&r.group_id).cloned().unwrap_or_default()
                } else {
                    names.get(&r.owner_id).cloned().unwrap_or_default()
                });
                r.creator = names.get(&r.creator_id).cloned().unwrap_or_default();
                r.last_owner = hide(names.get(&r.last_owner_id).cloned().unwrap_or_default());
                r.group = group_names.get(&r.group_id).cloned().unwrap_or_default();
                r.names_hidden = names_hidden;
                r
            })
            .collect();
        self.area_search_ui.table.replace(rows);
        // the land impact is always shown (the badges, the totals)
        self.area_search_ui.table.prepare();
        let price_questions = self.area_search_price_questions(&vendors, now);
        let table = &self.area_search_ui.table;
        let visible: HashSet<_> = table.visible.iter().map(|i| table.rows[*i].id).collect();
        let candidates: Vec<_> = candidates.into_iter().filter(|(id, _)| visible.contains(id)).collect();
        let cost_batches = self.area_search_feed.cost_batches(&candidates, now);
        let kept: HashSet<_> = self
            .build
            .highlighted(&self.world)
            .into_iter()
            .chain(self.inspect_prims())
            .filter_map(|(i, _)| self.world.objects.get(i).map(|o| o.key))
            .collect();
        for (handle, ids) in cost_batches {
            let body = aurora_llsd::llsd_map! { "object_ids" => aurora_llsd::Llsd::Array(ids.iter().copied().map(aurora_llsd::Llsd::from).collect()) };
            let tag = self.build.cap(
                handle,
                "GetObjectCost",
                false,
                body,
                crate::build::edits::CapPurpose::AreaSearchCost,
            );
            self.area_search_feed.cost_pending.insert(tag, (now, ids));
        }
        for command in property_commands(packets, &kept).into_iter().chain(price_questions) {
            self.send(command);
        }
    }

    /// The vendors to ask their price now, by `turn`: all those the other filters
    /// keep, for the tile of what is for sale, and the one selected, for its
    /// card.
    fn area_search_price_questions(&mut self, vendors: &[(usize, aurora_net::RegionHandle, Vec<Uuid>)], now: Instant) -> Vec<NetCommand> {
        let ui = &self.area_search_ui;
        let kept = ui.table.kept_but_for_price();
        let selected = ui.selection.single();
        let prices = &self.area_search_feed.prices;
        let mut waiting = Vec::new();
        // the vendors with their price, and the farthest of them
        let (mut read, mut farthest) = (0, 0.0_f32);
        for (i, region, prims) in vendors {
            let row = &ui.table.rows[*i];
            if self.area_search_feed.pricing.is_some() && prims.iter().all(|id| prices.knows(id)) {
                read += 1;
                farthest = farthest.max(row.distance);
            }
            let mut missing = prims.iter().filter(|id| prices.is_old(id) || !prices.knows(id)).peekable();
            // (the filters last: they can be regular expressions)
            if missing.peek().is_some() && (selected == Some(row.id) || kept(row)) {
                waiting.extend(missing.map(|id| (prices.is_old(id), turn(row, true), *id, *region)));
            }
        }
        let silent = waiting.iter().filter(|(_, _, id, _)| prices.left_alone(id, now)).count();
        let last = prices.last_answer;
        let pricing = &mut self.area_search_feed.pricing;
        if silent < waiting.len() {
            pricing.get_or_insert(now);
        } else if ui.table.pending == 0
            && let Some(since) = pricing.take()
        {
            let seconds = last.map_or(0.0, |t| t.saturating_duration_since(since).as_secs_f32());
            log::info!(
                "area search: the prices of {read} vendors read in {seconds:.1} s, the farthest at {farthest:.0} m, {silent} left silent"
            );
        }
        waiting.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| by_turn(a.1, b.1)).then_with(|| a.2.cmp(&b.2)));
        let regions: HashMap<_, _> = waiting.iter().map(|(_, _, id, region)| (*id, *region)).collect();
        self.area_search_feed
            .prices
            .next_to_ask(waiting.into_iter().map(|(_, _, id, _)| id), now)
            .into_iter()
            .map(|object| NetCommand::RequestPayPrice {
                handle: regions[&object],
                object,
            })
            .collect()
    }
}

/// When a row is asked for: what is at the agent's height first, then the
/// other levels, each from the nearest. Regions often hold several places one
/// above the other. With `sellers`, what looks sold comes first on its level.
fn turn(row: &Row, sellers: bool) -> (bool, bool, f32) {
    (row.other_level, sellers && !row.seller, row.distance)
}

fn by_turn(a: (bool, bool, f32), b: (bool, bool, f32)) -> std::cmp::Ordering {
    (a.0, a.1).cmp(&(b.0, b.1)).then_with(|| a.2.total_cmp(&b.2))
}

/// What still waits for its name or its land impact, by `turn`. Firestorm
/// asks in the order of its object list (FSAreaSearch::findObjects); with everything around on its way, what is close is read
/// before the far end of the region. What shows an `old` value comes after.
fn nearest_first(rows: &[(Row, ObjKey)], sellers: bool, old: impl Fn(&Uuid) -> bool) -> Vec<(Uuid, ObjKey)> {
    let mut waiting: Vec<_> = rows
        .iter()
        .map(|(r, key)| (r.loaded && r.land_impact.is_some(), turn(r, sellers), r.id, *key))
        .filter(|(complete, _, id, _)| !complete || old(id))
        .collect();
    waiting.par_sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| by_turn(a.1, b.1)).then_with(|| a.2.cmp(&b.2)));
    waiting.into_iter().map(|(_, _, id, key)| (id, key)).collect()
}

fn property_commands(packets: HashMap<aurora_net::RegionHandle, Vec<u32>>, kept: &HashSet<ObjKey>) -> Vec<NetCommand> {
    let mut out = Vec::new();
    for (handle, local_ids) in packets {
        let deselect: Vec<_> = local_ids
            .iter()
            .copied()
            .filter(|id| {
                !kept.contains(&ObjKey {
                    region: handle,
                    local_id: *id,
                })
            })
            .collect();
        out.push(NetCommand::Build(BuildCmd::Select { handle, local_ids }));
        if !deselect.is_empty() {
            out.push(NetCommand::Build(BuildCmd::Deselect {
                handle,
                local_ids: deselect,
            }));
        }
    }
    out
}

/// Area reads have their own live cache. Filling Build's small cache with
/// thousands of unrelated results would evict its selected prims' properties.
fn for_build(
    props: Vec<ObjectProps>,
    area_reads: &HashSet<Uuid>,
    existing: &HashMap<Uuid, ObjectProps>,
    mut used: HashSet<Uuid>,
    take_ids: impl IntoIterator<Item = Uuid>,
) -> Vec<ObjectProps> {
    used.extend(take_ids);
    props
        .into_iter()
        .filter(|p| !p.full || !area_reads.contains(&p.object_id) || existing.contains_key(&p.object_id) || used.contains(&p.object_id))
        .collect()
}

/// What the blacklist takes of these rows, each with its linkset's root: the
/// row's object, and whether it is a linked part taken alone. A part whose
/// root is chosen too goes with it, whichever row comes first: one entry
/// brings the whole linkset back.
fn blacklisted(rows: &[(Uuid, Uuid)]) -> Vec<(Uuid, bool)> {
    rows.iter()
        .filter(|(id, root)| id == root || !rows.iter().any(|(other, _)| other == root))
        .map(|(id, root)| (*id, id != root))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    #[test]
    fn a_part_chosen_with_its_root_is_blacklisted_with_it_in_any_order() {
        let [root, part, other_root, other_part] = [1, 2, 3, 4].map(Uuid::from_u128);
        let whole = vec![(root, false)];
        assert_eq!(blacklisted(&[(root, root), (part, root)]), whole);
        assert_eq!(blacklisted(&[(part, root), (root, root)]), whole);
        assert_eq!(
            blacklisted(&[(other_part, other_root), (root, root)]),
            [(other_part, true), (root, false)],
            "a part chosen without its root stays alone"
        );
    }

    #[test]
    fn area_search_asks_for_the_nearest_first_and_only_for_what_is_missing() {
        let row = |id: u128, distance: f32, loaded: bool, land_impact: Option<f32>| {
            let mut r = Row::default();
            r.id = Uuid::from_u128(id);
            r.distance = distance;
            r.loaded = loaded;
            r.land_impact = land_impact;
            (
                r,
                ObjKey {
                    region: 1,
                    local_id: id as u32,
                },
            )
        };
        let mut rows: Vec<_> = (1..=900).map(|i| row(i, 1000.0 - i as f32, false, None)).collect();
        rows.push(row(901, 1.0, true, Some(2.0)));
        rows.push(row(902, 2.0, true, None));
        let order = nearest_first(&rows, false, |_| false);
        assert_eq!(order[0].0, Uuid::from_u128(902), "its land impact is missing");
        assert_eq!(order[1].0, Uuid::from_u128(900));
        assert!(order.iter().all(|(id, _)| *id != Uuid::from_u128(901)), "nothing left to ask");
        let mut feed = Feed::default();
        let asked = feed.requests(&order[1..], Instant::now());
        assert_eq!(asked[&1].len(), IN_FLIGHT);
        assert!(asked[&1].iter().all(|id| *id > 900 - IN_FLIGHT as u32), "the nearest go first");
        let order = nearest_first(&rows, false, |id| *id == Uuid::from_u128(901));
        assert_eq!(order.last().unwrap().0, Uuid::from_u128(901), "an old value after what is missing");
    }

    #[test]
    fn area_search_asks_for_the_agents_own_level_before_the_ones_above_and_below() {
        let row = |id: u128, distance: f32, other_level: bool| {
            let mut r = Row::default();
            (r.id, r.distance, r.other_level) = (Uuid::from_u128(id), distance, other_level);
            let key = ObjKey {
                region: 1,
                local_id: id as u32,
            };
            (r, key)
        };
        let mut rows = [row(1, 15.0, true), row(2, 90.0, false), row(3, 400.0, true), row(4, 5.0, false)];
        let order = |rows: &[(Row, ObjKey)], sellers| -> Vec<_> {
            let order = nearest_first(rows, sellers, |_| false);
            order.iter().map(|(id, _)| id.as_u128()).collect()
        };
        assert_eq!(order(&rows, true), [4, 2, 1, 3]);
        (rows[1].0.seller, rows[2].0.seller) = (true, true);
        assert_eq!(order(&rows, true), [2, 4, 3, 1], "what looks sold first, on its level");
        assert_eq!(order(&rows, false), [4, 2, 1, 3], "only when the list goes by prices");
    }

    #[test]
    fn area_search_reads_the_list_again_sooner_while_the_region_answers() {
        let now = Instant::now();
        let id = Uuid::from_u128(1);
        let mut feed = Feed::default();
        assert!(feed.reading_due(now), "at once on opening");
        feed.requests(&[(id, ObjKey { region: 1, local_id: 1 })], now);
        feed.next = Some(now + READING);
        assert!(!feed.reading_due(now + READING_ANSWERS), "nothing came");
        let props = |id| ObjectProps {
            object_id: id,
            full: true,
            ..Default::default()
        };
        feed.on_properties(&[props(Uuid::from_u128(2))]);
        assert!(!feed.reading_due(now + READING_ANSWERS), "not an answer of ours");
        feed.on_properties(&[props(id)]);
        assert!(!feed.reading_due(now + READING_ANSWERS / 2));
        assert!(feed.reading_due(now + READING_ANSWERS));
        feed.answered = false;
        assert!(feed.reading_due(now + READING));
    }

    #[test]
    fn area_search_keeps_what_it_read_until_the_region_answers_again() {
        let now = Instant::now();
        let id = Uuid::from_u128(1);
        let candidates = [(id, ObjKey { region: 1, local_id: 1 })];
        let read = |name: &str| ObjectProps {
            object_id: id,
            full: true,
            name: name.into(),
            ..Default::default()
        };
        let cost = |n: f64| {
            let mut reply = aurora_llsd::Llsd::new_map();
            reply.insert(id.to_string(), aurora_llsd::llsd_map! { "linked_set_resource_cost" => n });
            Ok(reply)
        };
        let mut feed = Feed {
            seeded: true,
            ..Default::default()
        };
        feed.on_properties(&[read("Before")]);
        feed.cost_pending.insert(1, (now, vec![id]));
        feed.on_cost_reply(1, &cost(2.0));
        assert!(feed.requests(&candidates, now).is_empty());
        assert!(feed.cost_batches(&candidates, now).is_empty());

        feed.close();
        assert_eq!(
            (feed.props[&id].name.as_str(), feed.costs[&id]),
            ("Before", 2.0),
            "kept once closed"
        );
        feed.renew(now);
        feed.seeded = true;
        assert!(feed.is_old(&id));
        assert_eq!(feed.requests(&candidates, now)[&1], [1], "asked again");
        assert!(feed.requests(&candidates, now).is_empty(), "once");
        assert_eq!(feed.cost_batches(&candidates, now)[&1], [id]);
        assert_eq!((feed.props[&id].name.as_str(), feed.costs[&id]), ("Before", 2.0), "shown meanwhile");
        feed.renew(now);
        assert!(feed.requests(&candidates, now).is_empty(), "Refresh does not go around the limit");
        assert!(feed.cost_batches(&candidates, now).is_empty());

        feed.on_properties(&[read("After")]);
        feed.cost_pending.insert(2, (now, vec![id]));
        feed.on_cost_reply(2, &cost(3.0));
        assert_eq!((feed.props[&id].name.as_str(), feed.costs[&id]), ("After", 3.0));
        assert!(!feed.is_old(&id));
        assert!(feed.requests(&candidates, now).is_empty());
        assert!(feed.cost_batches(&candidates, now).is_empty());
        feed.retain(|_| false);
        assert!(feed.props.is_empty() && feed.costs.is_empty(), "gone with their object");
    }

    #[test]
    fn area_search_cost_requests_are_bounded_and_late_invalid_or_partial_replies_stay_unknown() {
        let now = Instant::now();
        let mut feed = Feed {
            seeded: true,
            ..Default::default()
        };
        let candidates: Vec<_> = (1..=400)
            .map(|id| {
                (
                    Uuid::from_u128(id),
                    ObjKey {
                        region: 1,
                        local_id: id as u32,
                    },
                )
            })
            .collect();
        for tag in 1..=3 {
            let batch = feed.cost_batches(&candidates, now);
            assert_eq!(batch[&1].len(), 64);
            feed.cost_pending.insert(tag, (now, batch[&1].clone()));
        }
        assert!(feed.cost_batches(&candidates, now).is_empty());
        feed.close();
        feed.renew(now);
        assert!(
            feed.cost_batches(&candidates, now).is_empty(),
            "close/reopen cannot bypass the bound"
        );
        feed.reset();
        assert!(feed.cost_batches(&candidates, now).is_empty(), "nor can a crossing");
        feed.seeded = true;
        let id = feed.cost_pending[&1].1[0];
        let missing = feed.cost_pending[&1].1[1];
        let mut reply = aurora_llsd::Llsd::new_map();
        reply.insert(id.to_string(), aurora_llsd::llsd_map! { "linked_set_resource_cost" => 2.5 });
        reply.insert(missing.to_string(), aurora_llsd::llsd_map! { "linked_set_resource_cost" => -1.0 });
        feed.on_cost_reply(1, &Ok(reply));
        assert_eq!(feed.costs[&id], 2.5);
        assert!(!feed.costs.contains_key(&missing));
        let batches = feed.cost_batches(&candidates, now);
        assert!(!batches[&1].contains(&missing), "partial replies wait before retrying");
        feed.on_cost_reply(2, &Err("offline".into()));
        feed.on_cost_reply(3, &Err("offline".into()));
        let later = feed.cost_batches(&candidates[..64], now + TIMEOUT);
        assert_eq!(later[&1].len(), 63, "known values are reused, missing values retry");
    }
    #[test]
    fn area_search_does_not_fill_the_build_cache_or_hide_selected_or_unrelated_replies() {
        let mut props: Vec<_> = (1..=6000)
            .map(|id| ObjectProps {
                object_id: Uuid::from_u128(id),
                full: true,
                ..Default::default()
            })
            .collect();
        let mut feed = Feed::default();
        feed.on_properties(&props);
        props[5998].full = false;
        let area_reads = props.iter().take(5999).map(|p| p.object_id).collect();
        let existing = HashMap::from([(props[0].object_id, props[0].clone())]);
        let used = HashSet::from([props[1].object_id]);
        let pending_take = [props[2].object_id];
        let build_props = for_build(props, &area_reads, &existing, used, pending_take);
        assert_eq!(
            build_props.iter().map(|p| p.object_id.as_u128()).collect::<Vec<_>>(),
            [1, 2, 3, 5999, 6000]
        );
        assert_eq!(
            feed.props.len(),
            6000,
            "Area Search retains all full details independently of Build's 4096-entry cache"
        );
    }

    #[test]
    fn area_search_batches_preserve_selection_and_bound_requests_across_scope_changes() {
        let now = Instant::now();
        let candidates: Vec<_> = (1..=2000)
            .map(|n| (Uuid::from_u128(n as u128), ObjKey { region: 1, local_id: n }))
            .collect();
        let mut feed = Feed::default();
        let kept = HashSet::from([candidates[0].1, candidates[3].1]);
        let packets = feed.requests(&candidates, now);
        assert_eq!(packets[&1].len(), IN_FLIGHT, "all of them at once");
        let selected = packets[&1].clone();
        let expected: Vec<_> = selected
            .iter()
            .copied()
            .filter(|id| !kept.contains(&ObjKey { region: 1, local_id: *id }))
            .collect();
        let commands = property_commands(packets, &kept);
        assert!(matches!(&commands[0], NetCommand::Build(BuildCmd::Select { local_ids, .. }) if local_ids == &selected));
        assert!(matches!(&commands[1], NetCommand::Build(BuildCmd::Deselect { local_ids, .. }) if local_ids == &expected));
        assert_eq!(feed.requests.len(), IN_FLIGHT);
        assert!(
            feed.requests(&candidates[1500..], now).is_empty(),
            "changing scope cannot bypass outstanding limits"
        );
        let answer = |n: usize| ObjectProps {
            object_id: candidates[n].0,
            full: true,
            ..Default::default()
        };
        let first: Vec<_> = (0..IN_FLIGHT - REFILL - 1).map(answer).collect();
        feed.on_properties(&first);
        assert!(feed.requests(&candidates, now).is_empty(), "still busy with the last ones");
        feed.on_properties(&[answer(IN_FLIGHT - REFILL - 1)]);
        assert_eq!(feed.requests(&candidates, now)[&1].len(), IN_FLIGHT - REFILL, "full again");
        let packets = feed.requests(&candidates, now + TIMEOUT);
        assert_eq!(packets[&1].len(), IN_FLIGHT, "lost replies can retry");
        assert!(!packets[&1].contains(&1), "completed metadata is retained");
    }

    #[test]
    fn area_search_waits_for_full_metadata_and_counts_each_region_independently() {
        let now = Instant::now();
        let mut feed = Feed::default();
        let candidates: Vec<_> = (1..=800)
            .flat_map(|n| {
                [1, 2].map(|region| {
                    (
                        Uuid::from_u128((region * 1000 + n) as u128),
                        ObjKey {
                            region,
                            local_id: n as u32,
                        },
                    )
                })
            })
            .collect();
        let packets = feed.requests(&candidates, now);
        assert_eq!(packets.len(), 2);
        let id = candidates[0].0;
        feed.on_properties(&[ObjectProps {
            object_id: id,
            full: false,
            ..Default::default()
        }]);
        assert!(feed.requests.contains_key(&id));
        assert!(!feed.props.contains_key(&id));
        feed.on_properties(&[ObjectProps {
            object_id: id,
            full: true,
            ..Default::default()
        }]);
        assert!(feed.expects(&id), "reliable duplicates retain their Area Search provenance");
        feed.reset();
        assert!(feed.props.is_empty());
        assert!(feed.expects(&id), "closing or crossing must still recognize late replies");
        let pending = candidates[1].0;
        feed.on_closed_properties(&[ObjectProps {
            object_id: pending,
            full: true,
            ..Default::default()
        }]);
        assert!(!feed.requests.contains_key(&pending));
        assert!(feed.props.is_empty(), "closed windows do not cache replies");
        let commands = property_commands(HashMap::from([(1, vec![7])]), &HashSet::from([ObjKey { region: 1, local_id: 7 }]));
        assert_eq!(commands.len(), 1, "a selected prim must stay selected on the simulator");
    }

    fn update(id: u32, parent: u32, pos: Vec3) -> aurora_net::objects::ObjectUpdate {
        let mut update = crate::demo::action_avatar(false);
        update.local_id = id;
        update.full_id = Uuid::from_u128(id as u128);
        update.parent_id = parent;
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        update.position = pos;
        update.rotation = Quat::IDENTITY;
        update
    }

    #[test]
    fn area_search_distinguishes_attachment_roots_and_children_and_rejects_invalid_ancestry() {
        let mut store = ObjectStore::default();
        let mut root = update(1, 0, Vec3::new(10.0, 20.0, 0.0));
        root.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        store.upsert(1, root);
        let child = Object::from_update(1, update(2, 1, Vec3::X * 3.0));
        assert!(placement(&store, &child).unwrap().position.distance(Vec3::new(10.0, 23.0, 0.0)) < 0.0001);
        assert!(placement(&store, &Object::from_update(1, update(3, 999, Vec3::ZERO))).is_none());
        let mut avatar = update(10, 0, Vec3::ZERO);
        avatar.pcode = 47;
        store.upsert(1, avatar);
        let root = placement(&store, &Object::from_update(1, update(11, 10, Vec3::ZERO))).unwrap();
        assert!(root.attachment && !root.child);
        store.upsert(1, update(12, 10, Vec3::ZERO));
        let child = placement(&store, &Object::from_update(1, update(13, 12, Vec3::ZERO))).unwrap();
        assert!(child.attachment && child.child);
        // a loop the region sends is cut by the store (the newest link wins,
        // ObjectStore::break_parent_loop); one left in the fields is refused
        store.upsert(1, update(14, 15, Vec3::ZERO));
        let fifteen = store.upsert(1, update(15, 14, Vec3::ZERO));
        let fourteen = store.index_of_uuid(&Uuid::from_u128(14)).expect("14");
        assert_eq!(store.get(fourteen).expect("14").parent_id, 0);
        assert_eq!(store.get(fifteen).expect("15").parent_id, 14);
        store.get_mut(fourteen).expect("14").parent_id = 15;
        assert!(placement(&store, &Object::from_update(1, update(16, 14, Vec3::ZERO))).is_none());
        let local = Object::from_update(crate::world::objects::PREVIEW_REGION, update(17, 0, Vec3::ZERO));
        assert!(placement(&store, &local).is_none());
    }

    /// The demo world with RLVa on and a prim 1 m from the agent.
    fn rlva_world() -> (World, Uuid) {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let handle = world.main_region.expect("demo region");
        let id = crate::demo::action_id(35_000);
        let mut prim = crate::demo::action_avatar(false);
        prim.local_id = 35_000;
        prim.full_id = id;
        prim.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        prim.parent_id = 0;
        prim.position = Vec3::new(100.0, 120.0, 30.0);
        prim.name_values.clear();
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![prim],
        });
        world.agent.position = Vec3::new(100.0, 121.0, 30.0);
        world.rlva.configure(true);
        (world, id)
    }

    fn restrict(world: &mut World, text: &str) {
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Test object".to_owned(),
            source_id: Uuid::from_u128(1),
            owner_id: Uuid::from_u128(2),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: Vec3::ZERO,
            message: text.to_owned(),
        }));
    }

    #[test]
    fn area_search_menu_locks_follow_the_rlva_rule_of_each_word() {
        let now = Instant::now();
        let one = |f: fn(&mut MenuLocks)| {
            let mut locks = MenuLocks::default();
            f(&mut locks);
            locks
        };
        for (restriction, expected) in [
            ("@touchall=n", one(|l| l.touch = true)),
            ("@touchworld=n", one(|l| l.touch = true)),
            ("@sit=n", one(|l| l.sit = true)),
            ("@buy=n", one(|l| l.buy = true)),
            ("@interact=n", MenuLocks::ALL),
        ] {
            let (mut world, id) = rlva_world();
            assert_eq!(menu_locks(&world, &[id], now), MenuLocks::default(), "nothing refused yet");
            restrict(&mut world, restriction);
            assert_eq!(menu_locks(&world, &[id], now), expected, "{restriction}");
            // the preference off: no entry is hidden
            world.rlva.configure(false);
            assert_eq!(menu_locks(&world, &[id], now), MenuLocks::default(), "{restriction}, RLVa off");
        }
        // @fartouch: the object's own place is measured (no picked point),
        // for the touch as for the sit
        let (mut world, id) = rlva_world();
        restrict(&mut world, "@fartouch:0.5=n");
        let far = menu_locks(&world, &[id], now);
        assert!(far.touch && far.sit && !far.buy, "{far:?}");
        // a row whose object is gone hides every checked entry
        let (world, id) = rlva_world();
        assert_eq!(menu_locks(&world, &[id, Uuid::from_u128(77)], now), MenuLocks::ALL);
    }
}
