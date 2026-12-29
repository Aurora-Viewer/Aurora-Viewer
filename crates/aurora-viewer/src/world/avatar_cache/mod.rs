// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Avatars drawn from a cache while the region sends them: their look and
//! what they wear. Aurora's own: the Legacy Viewer draws an avatar as a
//! cloud until its appearance comes, and its attachments only once the
//! region has sent them. At login our outfit took 15 to 74 s to be whole
//! (the region puts back about half of it by itself, `outfit.rs` asks for
//! the rest once it is quiet), and the objects another avatar wears came
//! 0.5 to 4 s after it (grid logs of 2026-11-19).
//!
//! What an avatar wears is kept ([`capture`]) in a sealed store file of its
//! own ([`file`]), written in the background once what it wears is whole
//! and changed. When the avatar is seen again, the objects it is known to
//! wear now are drawn from that file as copies, until the region's own
//! come and are drawn:
//! - ours: the objects the Current Outfit folder links to, by inventory
//!   item;
//! - another avatar's: the objects its appearance lists
//!   (LLVOAvatar::mSimAttachments), by object id. An object's id changes
//!   each time it is attached, so only an avatar still logged in since it
//!   was kept is matched: a copy is never of something it no longer wears.
//!
//! A copy is a client-only object (`objects::PREVIEW_REGION`, like the
//! mirror and Blender Live's previews: never clicked, picked, selected or
//! listed) under the real avatar, without the AttachItemID name-value, so
//! that the outfit restore, RLVa and the attachment counts never take it
//! for a worn object. It goes when the region's object is drawn (5 s at
//! most after it came), when the avatar no longer wears it or when the
//! avatar leaves or changes region; ours, also when the time it was waited
//! for is over. Nothing about a copy is sent to the region.
//!
//! The file also keeps the avatar's last appearance (its shape, bakes and
//! hover height). Until the region's AvatarAppearance comes for an avatar,
//! that look is drawn in its place (`World::shown_appearance`): the avatar
//! shows as it was, not as a cloud. It is never taken for the region's: the
//! outfit's COF checks, the list of worn objects and the appearance editor
//! read the region's only. When the region's comes, it replaces the kept
//! one (a shape that changed glides to it, like any new appearance).
//!
//! Ours also keeps the animations its worn objects' scripts were playing on
//! it (a bento tail's wag): at login those scripts only run again once the
//! region has attached their objects, 10 to 16 s after arriving on a busy
//! region. Each is played on our avatar while the copy of its object is
//! drawn, until the region lists it (AvatarAnimation); it takes over from
//! there without a restart. The blocked animations (Asset Blacklist) are
//! not played, and nothing is sent to the region.

pub mod capture;
pub mod file;

use super::objects::{ObjKey, PREVIEW_REGION};
use super::{PlayingAnimation, World};
use aurora_net::types::AvatarAppearance;
use file::{KeptAvatar, WornObject};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

/// The copies' local ids: below the mirror's (`mirror::FIRST_LOCAL`), far
/// above Blender Live's.
const FIRST_LOCAL: u32 = 0xFFE0_0000;
const LAST_LOCAL: u32 = 0xFFEF_FFFF;
/// How long after an avatar is first seen copies of what it wears may
/// still be drawn: ours waits for the outfit restore (74 s on a busy
/// region). Ours go then; those of another stay as long as the region lists
/// their object: it may come minutes later or never, and the avatar was left
/// undressed (318 of 626 copies gone with nothing in their place on a busy
/// region, 2026-12-01).
const WINDOW_OWN: Duration = Duration::from_secs(120);
const WINDOW: Duration = Duration::from_secs(60);
/// A copy whose object came stays until that object is drawn, at most this.
const HANDOVER: Duration = Duration::from_secs(5);
/// How often what the avatars wear is looked at, and how many are written
/// at most each time.
const CAPTURE_EVERY: Duration = Duration::from_secs(15);
const CAPTURES_PER_PASS: usize = 8;
/// An avatar written is not written again before this: what changes all
/// the time (a prim updated by its script) would otherwise be written at
/// each pass.
const REWRITE_AFTER: Duration = Duration::from_secs(120);
/// A file older than this is not used (what was worn a month ago).
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

enum Job {
    Read(Ask, PathBuf),
    Write(Ask, PathBuf, Vec<u8>),
}

/// An avatar, and the number of what was asked for them: only the answer to
/// the last one asked counts.
type Ask = (Uuid, u64);

/// What the thread did.
enum Done {
    Read(Ask, Option<KeptAvatar>),
    /// A set written, or refused by the disk.
    Written(Ask, bool),
}

/// The store files, read and written by a thread of their own.
struct Io {
    dir: PathBuf,
    jobs: Sender<Job>,
    // (behind a lock: the world is shared with the frame's worker threads)
    done: std::sync::Mutex<Receiver<Done>>,
}

impl Io {
    fn start(dir: PathBuf) -> Option<Io> {
        let (jobs, todo) = std::sync::mpsc::channel::<Job>();
        let (done, results) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("aurora-avatar-cache".into()).spawn(move || {
            for job in todo {
                let result = match job {
                    Job::Read(avatar, path) => Done::Read(avatar, crate::cache::read_touch(&path).ok().and_then(|d| file::decode(&d))),
                    Job::Write(avatar, path, bytes) => {
                        let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
                        let written = folder.and_then(|()| crate::cache::write(&path, &bytes));
                        if let Err(e) = &written {
                            log::warn!("avatar cache: cannot write a file: {e}");
                        }
                        Done::Written(avatar, written.is_ok())
                    }
                };
                // (nobody listens any more once the viewer closes: the writes
                // left are still made)
                let _ = done.send(result);
            }
        });
        match spawned {
            Ok(_) => Some(Io {
                dir,
                jobs,
                done: std::sync::Mutex::new(results),
            }),
            Err(e) => {
                log::warn!("avatar cache: cannot start its thread: {e}");
                None
            }
        }
    }

    fn path(&self, avatar: &Uuid) -> PathBuf {
        crate::cache::path(&self.dir, "objects", avatar, "look")
    }
}

/// A copy drawn for an avatar.
#[derive(Debug, Clone)]
struct Copy {
    /// The avatar it hangs from, as it was then: a copy goes when its
    /// avatar changes key (another region).
    avatar: ObjKey,
    root: ObjKey,
    /// What it stands for: the root's id when kept, its inventory item.
    root_id: Uuid,
    item_id: Uuid,
    /// When the region's object came.
    real_since: Option<Instant>,
}

#[derive(Default)]
pub struct AvatarCache {
    enabled: bool,
    io: Option<Io>,
    /// The files read: none when there was none (or it was too old).
    sets: HashMap<Uuid, Option<Arc<KeptAvatar>>>,
    first_seen: HashMap<Uuid, Instant>,
    copies: HashMap<Uuid, Vec<Copy>>,
    /// The kept looks drawn for avatars no appearance came for yet, with
    /// their generation (`World::appearance_generation`).
    looks: HashMap<Uuid, (AvatarAppearance, u64)>,
    /// The animations of our worn objects played from the cache, until the
    /// region lists them.
    motions: HashMap<Uuid, PlayingAnimation>,
    /// Our animations in the region's last AvatarAnimation.
    region_motions: HashSet<Uuid>,
    /// What was last written for each avatar ([`capture::signature`]), and
    /// when: no signature when the disk refused it, so that it is written
    /// again.
    saved: HashMap<Uuid, (Option<u64>, Instant)>,
    /// The avatars whose set is on its way to the disk, or was refused by
    /// it: the only copy. With the number of its write.
    writing: HashMap<Uuid, u64>,
    /// The avatars whose file is being read, with the number of the read.
    reading: HashMap<Uuid, u64>,
    /// The number of the last read or write asked.
    asked: u64,
    next_local: u32,
    last_capture: Option<Instant>,
    /// Counts for the log line at the end of a login's restore.
    drawn: usize,
    handed_over: usize,
}

impl AvatarCache {
    /// Use the store at `dir` (the asset cache folder), or none.
    pub fn set_store(&mut self, dir: Option<PathBuf>) {
        self.io = dir.and_then(Io::start);
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    /// What the next login keeps (back to the login screen,
    /// `World::reset`): the store and its thread, which write what is
    /// queued before they read anything for it; nothing of this session.
    pub fn next_login(&mut self) -> AvatarCache {
        AvatarCache {
            enabled: self.enabled,
            io: self.io.take(),
            // (what was asked for this session is still answered)
            asked: self.asked,
            ..AvatarCache::default()
        }
    }

    /// Copies drawn now, for all avatars.
    pub fn copy_count(&self) -> usize {
        self.copies.values().map(Vec::len).sum()
    }

    /// The copies of `avatar` standing in for objects the region has not
    /// sent yet: the cloud gate counts them as come (scene/loading.rs), or
    /// the avatar would stay hidden while they are drawn.
    pub fn standing_in(&self, avatar: &Uuid) -> usize {
        self.copies
            .get(avatar)
            .map_or(0, |v| v.iter().filter(|c| c.real_since.is_none()).count())
    }

    /// The look kept for `avatar`, drawn while no appearance came for it.
    pub fn kept_look(&self, avatar: &Uuid) -> Option<&(AvatarAppearance, u64)> {
        self.looks.get(avatar)
    }

    /// The region's appearance came for `avatar`: its kept look goes.
    pub fn appearance_came(&mut self, avatar: &Uuid) -> Option<AvatarAppearance> {
        self.looks.remove(avatar).map(|(a, _)| a)
    }

    /// Whether `avatar` is drawn from the cache now: its kept look, or
    /// copies of what it wears (until the region's objects are drawn). The rez effect shows it as it
    /// is, with no grid over the rest (scene/rez.rs).
    pub fn draws(&self, avatar: &Uuid) -> bool {
        self.looks.contains_key(avatar) || self.copies.get(avatar).is_some_and(|v| !v.is_empty())
    }

    /// Whether a copy of `avatar`'s stands for the region's object
    /// `object` (worn from `item`): that object takes the copy's place,
    /// with no rez effect of its own.
    pub fn replaced_by(&self, avatar: &Uuid, object: Uuid, item: Option<Uuid>) -> bool {
        self.copies.get(avatar).is_some_and(|v| {
            v.iter()
                .any(|c| c.root_id == object || item.is_some_and(|i| !i.is_nil() && c.item_id == i))
        })
    }

    /// The region listed our animations (AvatarAnimation): those it lists
    /// are its own from now on.
    pub fn region_signals(&mut self, ids: impl Iterator<Item = Uuid>) {
        self.region_motions = ids.collect();
        let region = &self.region_motions;
        self.motions.retain(|id, _| !region.contains(id));
    }

    /// Our animations played from the cache now.
    pub fn played_motions(&self) -> impl Iterator<Item = &PlayingAnimation> {
        self.motions.values()
    }

    /// Give a set read elsewhere (the demo, the tests).
    pub fn insert_set(&mut self, avatar: Uuid, set: KeptAvatar) {
        self.sets.insert(avatar, Some(Arc::new(set)));
    }

    fn alloc_local(&mut self, taken: impl Fn(u32) -> bool) -> Option<u32> {
        let span = LAST_LOCAL - FIRST_LOCAL + 1;
        for _ in 0..span {
            if !(FIRST_LOCAL..=LAST_LOCAL).contains(&self.next_local) {
                self.next_local = FIRST_LOCAL;
            }
            let id = self.next_local;
            self.next_local += 1;
            if !taken(id) {
                return Some(id);
            }
        }
        None
    }
}

/// A prim of a copy drawn from the cache (other client previews are not).
pub fn is_copy(key: ObjKey) -> bool {
    key.region == PREVIEW_REGION && (FIRST_LOCAL..=LAST_LOCAL).contains(&key.local_id)
}

/// The id of the copy of the object `id`: fixed, like the mirror's.
pub fn copy_id(id: Uuid) -> Uuid {
    Uuid::from_u128(id.as_u128() ^ 0x776f_726e_0000_0000_0000_0000_0000_0001)
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Whether a set written at `saved_at` is still used at `now` (Unix seconds).
fn fresh(saved_at: u64, now: u64) -> bool {
    now.saturating_sub(saved_at) <= MAX_AGE.as_secs()
}

/// Which of the kept objects are wanted now: for us, those whose item the
/// outfit links to; for another avatar, those whose id its appearance lists.
/// `present` tells whether the region's object of a kept one is there.
pub fn wanted<'a>(
    set: &'a KeptAvatar,
    own: bool,
    outfit: &HashSet<Uuid>,
    listed: &HashSet<Uuid>,
    present: impl Fn(&WornObject) -> bool,
) -> Vec<&'a WornObject> {
    set.objects
        .iter()
        .filter(|o| {
            if own {
                !o.item_id.is_nil() && outfit.contains(&o.item_id)
            } else {
                listed.contains(&o.root_id)
            }
        })
        .filter(|o| !present(o))
        .collect()
}

impl World {
    /// Read, draw, hand over and keep what the avatars wear (every frame).
    pub fn update_avatar_cache(&mut self, now: Instant) {
        if !self.avatar_cache.enabled {
            if self.avatar_cache.copy_count() > 0 {
                let all: Vec<Copy> = self.avatar_cache.copies.drain().flat_map(|(_, v)| v).collect();
                for c in all {
                    self.remove_worn_copy(c.root);
                }
            }
            self.draw_kept_motions(now);
            let looks: Vec<Uuid> = self.avatar_cache.looks.drain().map(|(id, _)| id).collect();
            for id in looks {
                // (back to a cloud: the appearance generation moves on)
                self.appearance_counter += 1;
                self.mark_avatar_materials_dirty(&id);
            }
            return;
        }
        self.read_worn_sets(now);
        self.draw_kept_looks();
        self.draw_worn_copies(now);
        self.retire_worn_copies(now);
        self.draw_kept_motions(now);
        self.capture_worn_sets(now);
    }

    /// The avatars in the world a copy can hang from (not the viewer's own
    /// previews, the mirror among them).
    fn avatar_cache_avatars(&self) -> Vec<(usize, Uuid, ObjKey)> {
        self.objects
            .avatars()
            .filter(|(_, o)| !o.is_client_preview())
            .map(|(i, o)| (i, o.full_id, o.key))
            .collect()
    }

    fn read_worn_sets(&mut self, now: Instant) {
        let cache = &mut self.avatar_cache;
        if let Some(io) = &cache.io
            && let Ok(done) = io.done.lock()
        {
            let today = unix_now();
            while let Ok(result) = done.try_recv() {
                match result {
                    // (one captured since it was asked is newer)
                    Done::Read((avatar, number), set) => {
                        if cache.reading.get(&avatar) == Some(&number) {
                            cache.reading.remove(&avatar);
                            if let Some(waiting @ None) = cache.sets.get_mut(&avatar) {
                                *waiting = set.filter(|s| fresh(s.saved_at, today)).map(Arc::new);
                            }
                        }
                    }
                    Done::Written((avatar, number), written) => {
                        if cache.writing.get(&avatar) == Some(&number) {
                            if written {
                                cache.writing.remove(&avatar);
                            } else if let Some((signature, _)) = cache.saved.get_mut(&avatar) {
                                *signature = None;
                            }
                        }
                    }
                }
            }
        }
        let avatars = self.avatar_cache_avatars();
        let present: HashSet<Uuid> = avatars.iter().map(|a| a.1).collect();
        let me = self.agent_id;
        let cache = &mut self.avatar_cache;
        // an avatar gone is seen for the first time again when it comes back
        cache.first_seen.retain(|id, _| present.contains(id));
        // and its set is read again, once it is on the disk
        if cache.io.is_some() {
            let writing = &cache.writing;
            cache
                .sets
                .retain(|id, _| *id == me || present.contains(id) || writing.contains_key(id));
        }
        for (_, id, _) in avatars {
            cache.first_seen.entry(id).or_insert(now);
            if !cache.sets.contains_key(&id)
                && let Some(io) = &cache.io
            {
                let path = io.path(&id);
                cache.asked += 1;
                if io.jobs.send(Job::Read((id, cache.asked), path)).is_ok() {
                    // (none until it is read)
                    cache.reading.insert(id, cache.asked);
                    cache.sets.insert(id, None);
                }
            }
        }
    }

    /// Draw the look kept for each avatar no appearance came for yet.
    fn draw_kept_looks(&mut self) {
        let mut todo = Vec::new();
        for (_, id, _) in self.avatar_cache_avatars() {
            if self.appearances.contains_key(&id) || self.avatar_cache.looks.contains_key(&id) {
                continue;
            }
            let Some(Some(set)) = self.avatar_cache.sets.get(&id) else {
                continue;
            };
            // (an empty one is no look: AvatarAppearance's own rule,
            // `appearance_verdict`)
            if let Some(look) = set.look.as_ref().filter(|l| l.visual_params.len() > 1) {
                todo.push(capture::appearance_of(id, look));
            }
        }
        if !todo.is_empty() {
            log::info!("avatar cache: {} kept looks drawn until their appearance comes", todo.len());
        }
        for a in todo {
            let id = a.avatar_id;
            self.appearance_counter += 1;
            self.avatar_cache.looks.insert(id, (a, self.appearance_counter));
            self.mark_avatar_materials_dirty(&id);
        }
    }

    /// Play the kept animations of our worn objects whose copy is drawn,
    /// until the region lists them; stop those whose copy went.
    fn draw_kept_motions(&mut self, now: Instant) {
        let me = self.agent_id;
        let cache = &self.avatar_cache;
        let wanted: HashSet<Uuid> = match (cache.enabled, cache.sets.get(&me), cache.copies.get(&me)) {
            (true, Some(Some(set)), Some(copies)) => set
                .motions
                .iter()
                .filter(|m| copies.iter().any(|c| c.item_id == m.item_id))
                .map(|m| m.animation)
                .filter(|id| !self.derender.animation_blocked(id))
                .collect(),
            _ => HashSet::new(),
        };
        let gone: Vec<Uuid> = cache.motions.keys().filter(|id| !wanted.contains(id)).copied().collect();
        for id in gone {
            self.avatar_cache.motions.remove(&id);
            if !self.avatar_cache.region_motions.contains(&id)
                && let Some(list) = self.animations.get_mut(&me)
            {
                list.retain(|a| a.id != id);
            }
        }
        let cache = &self.avatar_cache;
        let mut new: Vec<Uuid> = wanted
            .into_iter()
            .filter(|id| !cache.motions.contains_key(id) && !cache.region_motions.contains(id))
            .collect();
        if new.is_empty() {
            return;
        }
        new.sort();
        log::info!(
            "avatar cache: {} animations of our worn objects played until the region's",
            new.len()
        );
        for id in new {
            let motion = PlayingAnimation::from_signal(id, 0, now, None);
            self.avatar_cache.motions.insert(id, motion);
            let list = self.animations.entry(me).or_default();
            if !list.iter().any(|a| a.id == id) {
                list.push(motion);
            }
        }
    }

    /// The objects our Current Outfit folder links to, while it is known.
    fn avatar_cache_outfit(&self) -> Option<HashSet<Uuid>> {
        super::outfit::current_outfit_objects(&self.inventory).map(|v| v.into_iter().collect())
    }

    fn draw_worn_copies(&mut self, now: Instant) {
        let outfit = self.avatar_cache_outfit().unwrap_or_default();
        let worn_items = self.outfit_attachment_items();
        for (_, id, key) in self.avatar_cache_avatars() {
            let own = id == self.agent_id;
            let Some(Some(set)) = self.avatar_cache.sets.get(&id).cloned() else {
                continue;
            };
            let window = if own { WINDOW_OWN } else { WINDOW };
            if self
                .avatar_cache
                .first_seen
                .get(&id)
                .is_none_or(|t| now.saturating_duration_since(*t) > window)
            {
                continue;
            }
            let listed: HashSet<Uuid> = if own {
                HashSet::new()
            } else {
                self.listed_attachments(&id).iter().map(|(object, _)| *object).collect()
            };
            let shown: HashSet<Uuid> = self
                .avatar_cache
                .copies
                .get(&id)
                .map(|v| v.iter().map(|c| c.root_id).collect())
                .unwrap_or_default();
            let objects = &self.objects;
            let derender = &self.derender;
            let todo: Vec<WornObject> = wanted(&set, own, &outfit, &listed, |o| {
                shown.contains(&o.root_id)
                    || derender.contains(&o.root_id)
                    || if own {
                        worn_items.contains(&o.item_id)
                    } else {
                        objects.index_of_uuid(&o.root_id).is_some()
                    }
            })
            .into_iter()
            .cloned()
            .collect();
            for object in todo {
                if let Some(root) = self.insert_worn_copy(key, &object) {
                    self.avatar_cache.drawn += 1;
                    self.avatar_cache.copies.entry(id).or_default().push(Copy {
                        avatar: key,
                        root,
                        root_id: object.root_id,
                        item_id: object.item_id,
                        real_since: None,
                    });
                }
            }
        }
    }

    /// Draw a copy of `object` on the avatar `avatar`; its root's key.
    fn insert_worn_copy(&mut self, avatar: ObjKey, object: &WornObject) -> Option<ObjKey> {
        // (never a HUD, even from a file of another version: its prims
        // would be picked and selected on the screen)
        if capture::is_hud_point(object.point) {
            return None;
        }
        let mut locals: HashMap<u32, u32> = HashMap::new();
        let mut root = None;
        for (i, prim) in object.prims.iter().enumerate() {
            let Some(mut u) = aurora_net::objects::parse_compressed(&prim.data, prim.update_flags) else {
                if i == 0 {
                    return None;
                }
                continue;
            };
            let parent = if i == 0 {
                avatar
            } else {
                // (a child whose parent was not drawn is left out)
                let Some(&parent) = locals.get(&u.parent_id) else { continue };
                ObjKey {
                    region: PREVIEW_REGION,
                    local_id: parent,
                }
            };
            let objects = &self.objects;
            let local = self.avatar_cache.alloc_local(|id| {
                objects
                    .index_of(&ObjKey {
                        region: PREVIEW_REGION,
                        local_id: id,
                    })
                    .is_some()
            })?;
            locals.insert(u.local_id, local);
            u.local_id = local;
            u.parent_id = parent.local_id;
            u.full_id = copy_id(u.full_id);
            // (what capture leaves out, again: a file of another version)
            u.update_flags = 0;
            u.click_action = 0;
            u.name_values.clear();
            u.text.clear();
            u.media_url.clear();
            u.sound = Default::default();
            u.particles = aurora_net::objects::ParticleUpdate::Clear;
            self.objects.upsert_preview(Some(parent), u);
            let key = ObjKey {
                region: PREVIEW_REGION,
                local_id: local,
            };
            let sides = capture::read_overrides(&prim.overrides);
            if !sides.is_empty() {
                self.gltf_overrides.insert(key, sides.into());
            }
            if i == 0 {
                root = Some(key);
            }
        }
        root
    }

    /// Take a copy away, with its prims. Not as a kill: the region's object
    /// takes its place where it stood, with no derez in between.
    fn remove_worn_copy(&mut self, root: ObjKey) {
        let Some(idx) = self.objects.index_of(&root) else {
            return;
        };
        let keys: Vec<ObjKey> = self
            .objects
            .subtree(idx)
            .iter()
            .filter_map(|&i| self.objects.get(i).map(|o| o.key))
            .collect();
        for key in keys {
            self.objects.remove(&key);
            self.gltf_overrides.remove(&key);
        }
    }

    /// Whether the region's object `root` is drawn (each of its prims has
    /// its geometry), so that its copy can go without a gap.
    fn worn_object_drawn(&self, root: usize) -> bool {
        self.objects
            .subtree(root)
            .iter()
            .filter_map(|&i| self.objects.get(i))
            .all(|o| o.render.geom.is_some() && o.render.pending_geom.is_none())
    }

    fn retire_worn_copies(&mut self, now: Instant) {
        if self.avatar_cache.copies.is_empty() {
            return;
        }
        let outfit = self.avatar_cache_outfit();
        let worn_items: HashMap<Uuid, usize> = self
            .objects
            .index_of_uuid(&self.agent_id)
            .and_then(|i| self.objects.get(i))
            .map(|me| {
                self.objects
                    .children_of(&me.key)
                    .iter()
                    .filter_map(|&i| self.objects.get(i).and_then(|o| o.attachment_item_id()).map(|item| (item, i)))
                    .collect()
            })
            .unwrap_or_default();
        let mut gone = Vec::new();
        let mut handed = 0;
        let mut copies = std::mem::take(&mut self.avatar_cache.copies);
        for (avatar, list) in &mut copies {
            let own = *avatar == self.agent_id;
            let current = self.objects.index_of_uuid(avatar).and_then(|i| self.objects.get(i)).map(|o| o.key);
            let late = own
                && self
                    .avatar_cache
                    .first_seen
                    .get(avatar)
                    .is_none_or(|t| now.saturating_duration_since(*t) > WINDOW_OWN);
            let listed: Option<HashSet<Uuid>> = (!own).then(|| self.listed_attachments(avatar).iter().map(|(o, _)| *o).collect());
            list.retain_mut(|c| {
                let real = if own {
                    worn_items.get(&c.item_id).copied()
                } else {
                    self.objects.index_of_uuid(&c.root_id)
                };
                if let Some(real) = real {
                    let since = *c.real_since.get_or_insert(now);
                    if self.worn_object_drawn(real) || now.saturating_duration_since(since) >= HANDOVER {
                        handed += 1;
                        gone.push(c.root);
                        return false;
                    }
                    return true;
                }
                let still_worn = if own {
                    outfit.as_ref().is_none_or(|o| o.contains(&c.item_id))
                } else {
                    listed.as_ref().is_some_and(|l| l.contains(&c.root_id))
                };
                // (a derendered object never comes)
                let hidden = self.derender.contains(&c.root_id);
                let keep = current == Some(c.avatar) && self.objects.index_of(&c.root).is_some() && still_worn && !late && !hidden;
                if !keep {
                    gone.push(c.root);
                }
                keep
            });
        }
        copies.retain(|_, list| !list.is_empty());
        self.avatar_cache.copies = copies;
        self.avatar_cache.handed_over += handed;
        for root in gone {
            self.remove_worn_copy(root);
        }
        if self.avatar_cache.copies.is_empty() && self.avatar_cache.drawn > 0 {
            log::info!(
                "avatar cache: {} copies drawn, {} handed over to the region's objects",
                self.avatar_cache.drawn,
                self.avatar_cache.handed_over
            );
            self.avatar_cache.drawn = 0;
            self.avatar_cache.handed_over = 0;
        }
    }

    /// Keep how the avatars look and what they wear, once it is whole and
    /// changed.
    fn capture_worn_sets(&mut self, now: Instant) {
        if self.avatar_cache.io.is_none() {
            return;
        }
        if self
            .avatar_cache
            .last_capture
            .is_some_and(|t| now.saturating_duration_since(t) < CAPTURE_EVERY)
        {
            return;
        }
        self.avatar_cache.last_capture = Some(now);
        let today = unix_now();
        let mut written = 0;
        for (idx, id, _) in self.avatar_cache_avatars() {
            if written >= CAPTURES_PER_PASS {
                break;
            }
            if self.avatar_cache.copies.contains_key(&id) || !self.worn_set_whole(idx, id) {
                continue;
            }
            if self
                .avatar_cache
                .saved
                .get(&id)
                .is_some_and(|(_, at)| now.saturating_duration_since(*at) < REWRITE_AFTER)
            {
                continue;
            }
            let signature = capture::signature(self, idx);
            if self.avatar_cache.saved.get(&id).is_some_and(|(s, _)| *s == Some(signature)) {
                continue;
            }
            let set = capture::capture(self, idx, today);
            let bytes = file::encode(&set);
            let number = self.avatar_cache.asked + 1;
            let Some(io) = &self.avatar_cache.io else { return };
            if io.jobs.send(Job::Write((id, number), io.path(&id), bytes)).is_ok() {
                self.avatar_cache.asked = number;
                self.avatar_cache.saved.insert(id, (Some(signature), now));
                self.avatar_cache.writing.insert(id, number);
                // what a return to this avatar later in the session draws
                self.avatar_cache.sets.insert(id, Some(Arc::new(set)));
                written += 1;
            }
        }
        if written > 0 {
            log::info!("avatar cache: {written} avatars kept");
        }
    }

    /// Whether what the avatar wears is all there: ours once the outfit
    /// restore is over, another's once every object its appearance lists
    /// has come.
    fn worn_set_whole(&self, idx: usize, id: Uuid) -> bool {
        if id == self.agent_id {
            return self.outfit.is_done();
        }
        if !self.listed_worn.contains_key(&id) {
            return false;
        }
        let roots: HashSet<Uuid> = capture::worn_roots(self, idx)
            .into_iter()
            .filter_map(|i| self.objects.get(i).map(|o| o.full_id))
            .collect();
        self.listed_attachments(&id)
            .iter()
            .all(|(object, point)| capture::is_hud_point(*point) || roots.contains(object))
    }
}

#[cfg(test)]
mod tests;
