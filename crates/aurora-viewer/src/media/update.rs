// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewermedia.cpp, newview/llviewermedia.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llviewerparcelmedia.cpp, newview/llvovolume.cpp,
//   newview/llvovolume.h, newview/pipeline.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by shadoskill (Second Life viewer PR #6015: page alpha
//     kept in updateMediaImage, alpha pool of LLPipeline)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The per-frame media update (LLViewerMedia::updateMedia and the media
//! texture updates of LLViewerMediaImpl).

use super::filter::{Source, Verdict};
use super::*;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

/// The Dev Toolbox's M1 "Media debug", besides AURORA_MEDIA_DEBUG.
static DEBUG: AtomicBool = AtomicBool::new(false);

/// Turn the `media objects:` lines on or off while the viewer runs.
pub fn set_debug(on: bool) {
    DEBUG.store(on, Ordering::Relaxed);
}

/// Whether the media lines are written (AURORA_MEDIA_DEBUG or M1).
pub fn debug_on() -> bool {
    DEBUG.load(Ordering::Relaxed) || std::env::var_os("AURORA_MEDIA_DEBUG").is_some()
}

/// Upload budget per frame (bytes): a 1024² media is 4 MB.
const UPLOAD_BUDGET: usize = 16 << 20;
const RECENTLY_SHOWN: Duration = Duration::from_secs(60);
const FLAGS_LOST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a media texture whose layer was refused for good (the page
/// table full, a size refused) waits before it is made again.
const REFUSED_RETRY: Duration = Duration::from_secs(2);

fn request_priority(e: &ObjMedia, shown: bool) -> u8 {
    if shown {
        entry::SHOWN
    } else if e.hud {
        entry::HUD
    } else if e.on_own_avatar {
        entry::ATTACHMENT
    } else {
        entry::WORLD
    }
}

/// The running plugin receives changed media parameters without being
/// recreated or navigating away from its current page.
trait MediaConfigTarget {
    fn size(&mut self, width: i32, height: i32);
    fn auto_scale(&mut self, enabled: bool);
    fn looping(&mut self, enabled: bool);
}

impl MediaConfigTarget for MediaPlugin {
    fn size(&mut self, width: i32, height: i32) {
        self.set_size(width, height);
    }

    fn auto_scale(&mut self, enabled: bool) {
        self.set_auto_scale(enabled);
    }

    fn looping(&mut self, enabled: bool) {
        self.set_loop(enabled);
    }
}

fn apply_entry_to_plugin(plugin: &mut impl MediaConfigTarget, old: (i32, i32, bool, bool), entry: &MediaEntry) {
    let size = (entry.width_pixels as i32, entry.height_pixels as i32);
    if (old.0, old.1) != size {
        plugin.size(size.0, size.1);
    }
    if old.2 != entry.auto_scale {
        plugin.auto_scale(entry.auto_scale);
    }
    if old.3 != entry.auto_loop {
        plugin.looping(entry.auto_loop);
    }
}

/// Whether an upload must (re)register the slot's alpha
/// classification: a fresh slot always, and a plugin switch at the
/// same size whose page alpha (`preserve_alpha`, both directions:
/// capable CEF to video, video or older CEF to capable CEF) the slot
/// does not carry yet.
fn needs_registration(fresh: bool, registered_blend: bool, preserve_alpha: bool) -> bool {
    fresh || registered_blend != preserve_alpha
}

/// One plugin pixel (premultiplied BGRA) to the texture's RGBA bytes.
/// With transparency on (`preserve_alpha`), the alpha is kept and the
/// colour made straight again. With it off, a capable CEF plugin still
/// paints a transparent canvas (the patch always sets alpha 0), so its
/// premultiplied pixel is composited over white, as a window page is
/// (`ui::web_view::over_white`) and as the Default release's white
/// canvas did. A video plugin's fourth byte is not page alpha: it stays
/// opaque.
fn convert_pixel(s: &[u8; 4], capable: bool, preserve_alpha: bool) -> [u8; 4] {
    if preserve_alpha {
        return [
            aurora_media::unpremultiply(s[2], s[3]),
            aurora_media::unpremultiply(s[1], s[3]),
            aurora_media::unpremultiply(s[0], s[3]),
            s[3],
        ];
    }
    if capable {
        let white = 255 - s[3];
        return [
            s[2].saturating_add(white),
            s[1].saturating_add(white),
            s[0].saturating_add(white),
            255,
        ];
    }
    [s[2], s[1], s[0], 255]
}

impl MediaManager {
    /// Update running plugins immediately, including while the native window
    /// is minimized and media frames may no longer be drawn.
    pub fn set_channel_volume(&mut self, channel_volume: f32) {
        for media in &mut self.impls {
            let volume = media.output_volume(channel_volume);
            if let Some(plugin) = &mut media.plugin {
                plugin.set_volume_immediate(volume);
            }
        }
    }

    pub fn update(&mut self, world: &mut World, scene: &mut Scene, renderer: &mut Renderer, f: &MediaFrame) {
        let now = Instant::now();
        self.transparent_background = f.settings.transparent_background;
        self.free_slots(renderer, &mut scene.textures, now);
        let _ = self.plugins(f.settings);
        self.on_parcel_messages(world, f.settings);
        self.scan_objects(world, scene, now);
        self.fetch_media_data(scene, f);
        self.reconcile_prims(world, f);
        self.update_parcel(world, f);
        self.apply_filter(world, f);
        self.compute_interest(world, scene, f);
        self.assign_priorities(f);
        let navs = self.drive_plugins(f, now);
        self.send_navigates(world, f, navs);
        self.upload_textures(renderer, &mut scene.textures);
        self.publish(world);
        if !self.impls.is_empty() && now.duration_since(self.last_diag) > Duration::from_secs(20) {
            self.last_diag = now;
            for m in &self.impls {
                log::info!(
                    "media: {:?} {} [{}] wanted {} {:?} interest {:.0} px² at {:.0} m, {}{}",
                    m.key,
                    sanitize(&m.url),
                    m.mime,
                    m.wanted,
                    m.priority,
                    m.interest,
                    m.distance,
                    if m.is_loaded() {
                        format!("{:?}", m.status)
                    } else {
                        "not loaded".into()
                    },
                    m.failed.as_ref().map(|e| format!(", failed: {e}")).unwrap_or_default()
                );
            }
        }
    }

    fn free_slots(&mut self, renderer: &mut Renderer, textures: &mut TextureStreamer, now: Instant) {
        self.pending_free.retain(|(slot, id, at)| {
            if now.duration_since(*at) < FREE_DELAY {
                return true;
            }
            textures.unregister_local(id);
            renderer.free_texture(*slot);
            false
        });
    }

    fn scan_objects(&mut self, world: &mut World, scene: &Scene, now: Instant) {
        self.track_objects(world, &|idx| scene.gpu.get(idx).is_some_and(|g| g.hud), now);
    }

    /// Objects with media faces, their media version, and the objects
    /// showing the parcel placeholder, kept up to date from the store's
    /// media change feed: only the objects changed, added or removed since
    /// the last frame are visited (a pass over every object twice a second
    /// made a slow frame every 500 ms in big regions). Every object is
    /// visited only at the start, after `clear`, and the parcel list is
    /// rebuilt when the parcel's placeholder texture changes.
    ///
    /// Twice a second the media objects alone are visited again: what they
    /// derive from other objects or from the region (attached to another
    /// avatar or a HUD once their parents arrive, the ObjectMedia
    /// capability once the region has it) is refreshed as with the old scan.
    fn track_objects(&mut self, world: &mut World, hud: &dyn Fn(usize) -> bool, now: Instant) {
        let mut changes = std::mem::take(&mut self.changes);
        world.objects.take_media_changes(&mut changes);
        let parcel_tex = world.parcel.as_ref().map(|p| p.media.media_id).filter(|id| !id.is_nil());
        let rescan = std::mem::take(&mut self.rescan);
        if rescan || parcel_tex != self.parcel_tex {
            self.parcel_tex = parcel_tex;
            self.parcel_objects = IndexSet::default();
            if let Some(pt) = parcel_tex {
                for (idx, o) in world.objects.iter() {
                    if o.te.as_ref().is_some_and(|te| te.faces.iter().any(|f| f.texture == pt)) {
                        self.parcel_objects.insert(idx);
                    }
                }
            }
        }
        if rescan {
            changes.extend(world.objects.iter().map(|(idx, _)| idx));
        }
        for id in self.local_dirty.drain(..) {
            changes.extend(world.objects.index_of_uuid(&id));
        }
        let refresh = now.duration_since(self.last_refresh) >= Duration::from_millis(500);
        if refresh {
            self.last_refresh = now;
            // media objects by id, wherever they are now (a safety net for
            // the slot links)
            let mut gone = Vec::new();
            for id in self.objects.keys() {
                match world.objects.index_of_uuid(id) {
                    Some(idx) => changes.push(idx),
                    None => gone.push(*id),
                }
            }
            for id in gone {
                if let Some(e) = self.objects.remove(&id) {
                    forget_slot(&mut self.slot_ids, e.idx, &id);
                }
                self.client.cancel(&id);
            }
        }
        self.expire_visibility(now);
        self.note_shown(now);
        for &idx in &changes {
            self.visit(world, idx, hud, now);
        }
        changes.clear();
        self.changes = changes;
        if refresh && debug_on() {
            log::info!(
                "media objects: {} objects, {} with media, {} showing the parcel media, {} local entries",
                world.objects.len(),
                self.objects.len(),
                self.parcel_objects.len(),
                self.local_entries.len()
            );
        }
    }

    fn expire_visibility(&mut self, now: Instant) {
        self.recently_shown
            .retain(|_, at| now.saturating_duration_since(*at) < RECENTLY_SHOWN);
    }

    /// Stamps every prim whose media is showing now, in one pass over the
    /// media implementations: `visit` then only looks its object up, instead
    /// of searching every implementation for each media object.
    fn note_shown(&mut self, now: Instant) {
        for m in &self.impls {
            if let MediaKey::Prim { object, .. } = m.key
                && m.interest > 0.0
            {
                self.recently_shown.insert(object, now);
            }
        }
    }

    /// One slot of the store: what it held is forgotten if the object is
    /// gone, its media state is read again if it is (still) a media object.
    fn visit(&mut self, world: &World, idx: usize, hud: &dyn Fn(usize) -> bool, now: Instant) {
        let obj = world.objects.get(idx);
        if let Some(old) = self.slot_ids.get(&idx).copied()
            && obj.is_none_or(|o| o.full_id != old)
        {
            self.slot_ids.remove(&idx);
            // an object moved to another slot (region crossing) keeps its
            // media data: that slot is in the feed too
            match world.objects.index_of_uuid(&old) {
                Some(moved) => {
                    if let Some(e) = self.objects.get_mut(&old) {
                        e.idx = moved;
                    }
                }
                None => {
                    self.objects.remove(&old);
                    self.client.cancel(&old);
                }
            }
        }
        let shows_parcel = obj
            .and_then(|o| o.te.as_ref())
            .is_some_and(|te| self.parcel_tex.is_some_and(|pt| te.faces.iter().any(|f| f.texture == pt)));
        if shows_parcel {
            self.parcel_objects.insert(idx);
        } else {
            self.parcel_objects.remove(idx);
        }
        let Some(o) = obj else {
            return;
        };
        let local = self.local_entries.get(&o.full_id);
        let has_media =
            o.te.as_ref()
                .is_some_and(|te| local.is_some() || te.faces.iter().any(|f| f.media_flags & 1 != 0));
        let fetched_media = self
            .objects
            .get(&o.full_id)
            .is_some_and(|e| e.data.as_ref().is_some_and(|d| d.faces.iter().any(Option::is_some)));
        let flags_lost_expired = self.objects.get(&o.full_id).is_some_and(|e| {
            e.flags_lost_since
                .is_some_and(|since| now.saturating_duration_since(since) >= FLAGS_LOST_TIMEOUT)
        });
        if !has_media && fetched_media && o.te.is_some() && !flags_lost_expired {
            if let Some(e) = self.objects.get_mut(&o.full_id)
                && e.flags_lost_since.is_none()
            {
                e.flags_lost_since = Some(now);
                e.fetched_version = None;
                e.asked_version = None;
                log::info!("media: {} media flags cleared, asking its media again", o.full_id);
            }
        } else if !has_media {
            if let Some(e) = self.objects.remove(&o.full_id) {
                log::info!(
                    "media: {} has no media face any more ({}, hud {})",
                    o.full_id,
                    if o.te.is_some() {
                        "texture entry without media"
                    } else {
                        "no texture entry"
                    },
                    e.hud
                );
                forget_slot(&mut self.slot_ids, e.idx, &o.full_id);
            }
            self.client.cancel(&o.full_id);
            forget_slot(&mut self.slot_ids, idx, &o.full_id);
            return;
        }
        // stamped by `note_shown` before the visits
        let shown = self.recently_shown.contains_key(&o.full_id);
        let avatar = attachment_avatar(world, idx);
        let on_other_avatar = avatar.is_some_and(|a| a != world.agent_id);
        let on_own_avatar = !world.agent_id.is_nil() && avatar == Some(world.agent_id);
        let e = self.objects.entry(o.full_id).or_default();
        if e.idx != idx {
            forget_slot(&mut self.slot_ids, e.idx, &o.full_id);
            e.idx = idx;
        }
        self.slot_ids.insert(idx, o.full_id);
        e.hud = hud(idx);
        e.on_other_avatar = on_other_avatar;
        e.on_own_avatar = on_own_avatar;
        e.changed_by = entry::media_version_agent(&o.media_url);
        if has_media {
            e.flags_lost_since = None;
        }
        if let Some(local) = local {
            if e.data.is_none() {
                e.fetched_version = Some(local.version);
                e.data = Some(local.clone());
            }
            return;
        }
        // LLVOVolume::processUpdateMessage: fetch when the media version
        // grew (or never fetched), once per version: an answer that failed
        // (the simulator busy past the retries) waits for the next change,
        // instead of asking again at once and keeping the simulator's rate
        // limit full for every other screen
        let version = entry::media_version(&o.media_url);
        let need = match (e.fetched_version, version) {
            (None, _) => true,
            (Some(have), Some(v)) => v > have,
            (Some(_), None) => false,
        } && e.asked_version.is_none_or(|asked| version.unwrap_or(0) > asked);
        let priority = request_priority(e, shown);
        if self.client.is_queued(&o.full_id) {
            self.client.prioritize(&o.full_id, priority);
        }
        if need
            && !self.client.is_queued(&o.full_id)
            && let Some(cap) = world.regions.get(&o.key.region).and_then(|r| r.caps.get("ObjectMedia"))
        {
            e.asked_version = Some(version.unwrap_or(0));
            self.client.request(o.full_id, cap, e.fetched_version.is_some(), priority);
        }
    }

    fn fetch_media_data(&mut self, scene: &Scene, f: &MediaFrame) {
        let Some((rt, http)) = f.net.as_ref() else {
            return;
        };
        // LLMediaDataClientObjectImpl::getMediaInterest: the focused object
        // first, then the pixels on screen (HUDs count as a 512² page), the
        // nearest first among equals
        let (objects, focus) = (&self.objects, self.focus);
        let interest = |id: &Uuid| -> Option<(f32, f32)> {
            let om = objects.get(id)?;
            if matches!(focus, Some(MediaKey::Prim { object, .. }) if object == *id) {
                return Some((f32::MAX, 0.0));
            }
            if om.hud {
                return Some((512.0 * 512.0, 0.0));
            }
            Some(match scene.gpu.get(om.idx).filter(|g| g.radius > 0.0) {
                Some(g) => {
                    let px = if f.view.sphere_visible(g.center, g.radius) {
                        f.view.pixel_size(g.center, g.radius)
                    } else {
                        0.0
                    };
                    (px * px, g.center.distance(f.camera))
                }
                None => (0.0, f32::MAX),
            })
        };
        for got in self.client.update(rt, http, Instant::now(), interest) {
            let Some(e) = self.objects.get_mut(&got.object) else {
                continue;
            };
            match got.data {
                Ok(d) => {
                    // only newer data (updateObjectMediaData)
                    if e.fetched_version.is_none_or(|v| d.version >= v) {
                        log::debug!(
                            "media: {} has media on {} face(s) (version {})",
                            got.object,
                            d.faces.iter().filter(|x| x.is_some()).count(),
                            d.version
                        );
                        e.fetched_version = Some(d.version);
                        e.data = Some(d);
                    }
                }
                Err(err) => {
                    // not asked again until the version changes (asked_version)
                    log::info!("media: ObjectMedia for {} failed: {err}", got.object);
                    if e.flags_lost_since.take().is_some() {
                        // A terminal confirmation failure cannot justify
                        // keeping the stale media implementation alive.
                        e.data = None;
                    }
                }
            }
        }
    }

    /// One impl per media face (LLViewerMedia::updateMediaImpl).
    fn reconcile_prims(&mut self, world: &World, f: &MediaFrame) {
        let mut desired: HashSet<MediaKey> = HashSet::new();
        let allowed = f.settings.enabled && f.settings.prim_media;
        let mut created = Vec::new();
        for (id, om) in &self.objects {
            let Some(data) = om.data.as_ref() else {
                continue;
            };
            if !allowed || (om.on_other_avatar && (!f.settings.show_on_others || om.hud)) {
                continue;
            }
            let from_self = om.changed_by == world.agent_id && !om.changed_by.is_nil();
            // LLVOVolume::hasMediaPermission / LLViewerObject::permYouOwner:
            // use the root's simulator flag. ObjectUpdate.OwnerID is only
            // reliable for sounds/particles and may be null on owned HUDs.
            let you_own = world
                .objects
                .get(crate::build::root_of(world, om.idx))
                .is_some_and(|o| o.update_flags & crate::ui::context::flags::OBJECT_YOU_OWNER != 0);
            for (fi, entry) in data.faces.iter().enumerate() {
                let Some(entry) = entry else {
                    continue;
                };
                if entry.url().is_empty() {
                    continue;
                }
                let key = MediaKey::Prim {
                    object: *id,
                    face: fi as u8,
                };
                desired.insert(key);
                let may_navigate = entry.may_navigate(you_own);
                let may_control = entry.may_control(you_own);
                if let Some(m) = self.impls.iter_mut().find(|m| m.key == key) {
                    m.may_navigate = may_navigate;
                    m.may_control = may_control;
                    if m.entry.as_ref() != Some(entry) {
                        let old_url = m.entry.as_ref().map(|e| e.url().to_string()).unwrap_or_default();
                        let (width, height) = (entry.width_pixels as i32, entry.height_pixels as i32);
                        if let Some(plugin) = m.plugin.as_mut() {
                            apply_entry_to_plugin(plugin, (m.width, m.height, m.auto_scale, m.looping), entry);
                        }
                        m.entry = Some(entry.clone());
                        m.width = width;
                        m.height = height;
                        m.auto_scale = entry.auto_scale;
                        m.looping = entry.auto_loop;
                        // someone else navigated: follow (not our own change)
                        let new_url = entry.url();
                        if new_url != old_url && new_url != m.url && !from_self {
                            m.navigate(new_url);
                        }
                    }
                    continue;
                }
                let mut m = MediaImpl::new(key, entry.url().to_string(), String::new());
                m.width = entry.width_pixels as i32;
                m.height = entry.height_pixels as i32;
                m.auto_scale = entry.auto_scale;
                m.looping = entry.auto_loop;
                // isAutoPlayable; HUD media plays with MediaAutoPlayHuds
                m.wanted = entry.auto_play
                    && ((f.autoplay && self.tentative_autoplay) || (om.hud && f.settings.autoplay_huds) || self.force_autoplay);
                m.entry = Some(entry.clone());
                m.may_navigate = may_navigate;
                m.may_control = may_control;
                log::info!(
                    "media: {} face {fi}: {} (auto play {}, {}×{}, interact {}, first click {})",
                    id,
                    sanitize(&m.url),
                    entry.auto_play,
                    entry.width_pixels,
                    entry.height_pixels,
                    entry.perms_interact,
                    entry.first_click_interact
                );
                created.push(m);
            }
        }
        self.impls.extend(created);
        let stale: Vec<MediaKey> = self
            .impls
            .iter()
            .filter(|m| matches!(m.key, MediaKey::Prim { .. }) && !desired.contains(&m.key))
            .map(|m| m.key)
            .collect();
        for k in stale {
            self.remove(&k);
        }
    }

    /// The media filter (filterMediaUrl), before any plugin or type request
    /// reaches the site: a wanted media whose site has no answer yet waits
    /// unloaded, a refused one is no longer wanted. Media on items we wear
    /// (whoever made them) is not asked about (`filter_trust_own_worn`). A
    /// script, a file of this computer or a browser page never loads, with
    /// the filter off too (`filter::refused_scheme`).
    fn apply_filter(&mut self, world: &mut World, f: &MediaFrame) {
        let objects = &self.objects;
        for m in &mut self.impls {
            m.filter_hold = false;
            if !m.wanted {
                continue;
            }
            let source = match m.key {
                MediaKey::Parcel => Source::ParcelMedia,
                MediaKey::Prim { .. } => Source::PrimMedia,
            };
            if world.media_filter.refuse_scheme(&m.url, source) {
                m.wanted = false;
                continue;
            }
            if !f.settings.filter {
                continue;
            }
            let verdict = if trusted_by_filter(objects, m.key, f.settings) {
                world.media_filter.check_trusted(&m.url, source)
            } else {
                world.media_filter.check(&m.url, source)
            };
            match verdict {
                Verdict::Allow => {}
                Verdict::Ask => m.filter_hold = true,
                Verdict::Deny => {
                    log::info!("media: {} refused by the media filter", sanitize(&m.url));
                    m.wanted = false;
                }
            }
        }
    }

    /// Interest (pixels on screen, LLViewerMediaImpl::calculateInterest),
    /// distance to the camera and to the ear.
    fn compute_interest(&mut self, world: &World, scene: &Scene, f: &MediaFrame) {
        self.parcel_bounds.clear();
        for &idx in self.parcel_objects.as_slice() {
            if let Some(g) = scene.gpu.get(idx)
                && g.radius > 0.0
                && !g.hud
            {
                self.parcel_bounds.push((g.center, g.radius));
            }
        }
        let parcel_interest = self.parcel_interest(f.view, world);
        for m in &mut self.impls {
            match m.key {
                MediaKey::Parcel => {
                    m.interest = parcel_interest;
                    m.distance = 0.0;
                    m.ear_distance = 0.0;
                }
                MediaKey::Prim { object, .. } => {
                    let Some(om) = self.objects.get(&object) else {
                        m.interest = 0.0;
                        continue;
                    };
                    if om.hud {
                        m.interest = 512.0 * 512.0;
                        m.distance = 0.0;
                        m.ear_distance = 0.0;
                        continue;
                    }
                    match scene.gpu.get(om.idx).filter(|g| g.radius > 0.0) {
                        Some(g) => {
                            m.distance = g.center.distance(f.camera);
                            m.ear_distance = g.center.distance(f.ear);
                            m.interest = if f.view.sphere_visible(g.center, g.radius) {
                                let px = f.view.pixel_size(g.center, g.radius);
                                px * px
                            } else {
                                0.0
                            };
                        }
                        None => m.interest = 0.0,
                    }
                }
            }
        }
    }

    /// LLViewerMedia::updateMedia: sorted by priorityComparitor, then the
    /// instance limits.
    fn assign_priorities(&mut self, f: &MediaFrame) {
        let focus = self.focus;
        let mut order: Vec<usize> = (0..self.impls.len()).collect();
        let rank = |m: &MediaImpl| -> (bool, bool, bool, bool) {
            let off = !m.wanted || m.failed.is_some();
            (off, Some(m.key) != focus, m.key != MediaKey::Parcel, !m.wanted)
        };
        order.sort_by(|&a, &b| {
            let (ma, mb) = (&self.impls[a], &self.impls[b]);
            rank(ma)
                .cmp(&rank(mb))
                .then(mb.interest.partial_cmp(&ma.interest).unwrap_or(std::cmp::Ordering::Equal))
                .then(ma.distance.partial_cmp(&mb.distance).unwrap_or(std::cmp::Ordering::Equal))
        });
        let max_instances = f.settings.max_instances.max(1);
        let (mut total, mut normal, mut low) = (0usize, 0usize, 0usize);
        let mut cpu = 0.0f64;
        for i in order {
            let m = &mut self.impls[i];
            let is_parcel = m.key == MediaKey::Parcel;
            let small = {
                let (w, h) = m.plugin.as_ref().map(|p| p.full_size()).unwrap_or((1024, 1024));
                m.interest < (w.max(1) * h.max(1)) as f32 / 4.0
            };
            let mut p = if !m.wanted || m.filter_hold || m.failed.is_some() || !f.settings.enabled || total >= max_instances {
                Priority::Unloaded
            } else if !is_parcel && m.interest <= 0.0 && Some(m.key) != focus {
                // not visible
                Priority::Hidden
            } else if Some(m.key) == focus {
                Priority::High
            } else if is_parcel {
                Priority::Normal
            } else if cpu > INSTANCES_CPU_LIMIT {
                Priority::Slideshow
            } else if normal < INSTANCES_NORMAL && !small {
                normal += 1;
                Priority::Normal
            } else if normal + low < INSTANCES_NORMAL + INSTANCES_LOW {
                low += 1;
                Priority::Low
            } else {
                Priority::Slideshow
            };
            if p != Priority::Unloaded {
                total += 1;
                cpu += m.plugin.as_ref().map(|p| p.cpu_usage()).unwrap_or(0.0);
                // lost window focus: at most low priority
                if !f.window_focused && p > Priority::Low {
                    p = Priority::Low;
                }
                // gaming mode: loaded but not drawn, the sound going on
                // (app/gaming_mode.rs; not in the Legacy Viewer)
                if f.gaming_mode && p > Priority::Hidden {
                    p = Priority::Hidden;
                }
            }
            m.priority = p;
        }
    }

    /// Launch / drop plugins, navigate, feed priorities and volumes, read
    /// their events. Returns the prim navigations to report.
    fn drive_plugins(&mut self, f: &MediaFrame, now: Instant) -> Vec<(Uuid, u8, String)> {
        let mut navs = Vec::new();
        let mut messages = Vec::new();
        let mut links = Vec::new();
        let paths = self.paths.clone();
        let browser = browser_settings(f.cache_dir, f.language, f.settings);
        for m in &mut self.impls {
            if m.priority == Priority::Unloaded {
                if m.plugin.take().is_some() {
                    log::info!("media: unloaded {}", sanitize(&m.url));
                    m.texture.ready = false;
                    m.texture.clear_mask();
                    m.status = MediaStatus::None;
                    m.nav_pending = true;
                }
                continue;
            }
            // media type (navigateInternal / mimeDiscoveryCoro)
            if m.mime.is_empty() {
                if m.probe.is_none() {
                    match aurora_media::mime_from_scheme(&m.url) {
                        Some(t) => m.mime = t,
                        None => match f.net.as_ref() {
                            Some((rt, http)) => m.probe = Some(probe_mime(rt, http.clone(), m.url.clone())),
                            None => m.mime = "text/html".into(),
                        },
                    }
                }
                if let Some(rx) = &m.probe {
                    match rx.try_recv() {
                        Ok(t) => {
                            log::info!("media: {} is {t}", sanitize(&m.url));
                            m.mime = t;
                            m.probe = None;
                        }
                        Err(crossbeam_channel::TryRecvError::Empty) => continue,
                        Err(_) => {
                            m.mime = "text/html".into();
                            m.probe = None;
                        }
                    }
                }
            }
            let plugin_name = aurora_media::plugin_for_mime(&m.mime);
            if m.plugin.as_ref().is_some_and(|p| p.plugin_name != plugin_name) {
                // another kind of media: another plugin
                m.plugin = None;
                m.texture.ready = false;
                m.texture.clear_mask();
                m.nav_pending = true;
            }
            if m.plugin.is_none() {
                if m.failed.is_some() || now.duration_since(self.last_create) < CREATE_DELAY {
                    continue;
                }
                let Some(paths) = paths.as_ref() else {
                    continue;
                };
                self.last_create = now;
                match MediaPlugin::launch_in_world(paths, plugin_name, m.width, m.height, &browser, "") {
                    Ok(mut p) => {
                        p.set_auto_scale(m.auto_scale);
                        p.set_loop(m.looping);
                        m.plugin = Some(p);
                        m.texture.clear_mask();
                        m.nav_pending = true;
                        log::info!("media: {plugin_name} for {} ({})", sanitize(&m.url), m.mime);
                    }
                    Err(e) => {
                        log::warn!("media: cannot start {plugin_name}: {e}");
                        m.failed = Some(e.to_string());
                        continue;
                    }
                }
            }
            let volume = m.output_volume(f.channel_volume);
            let Some(p) = m.plugin.as_mut() else {
                continue;
            };
            if m.nav_pending {
                m.nav_pending = false;
                m.status = MediaStatus::Loading;
                p.load_uri(&m.url);
                if m.paused {
                    p.pause();
                }
            }
            p.set_priority(m.priority);
            if matches!(m.priority, Priority::Low | Priority::Slideshow) {
                p.set_low_priority_size_limit(m.interest.sqrt() as i32);
            }
            p.set_volume(volume);
            p.idle();
            let mut close = false;
            for ev in p.take_events() {
                if let Some(url) = ev.clicked_url() {
                    let object = match m.key {
                        MediaKey::Prim { object, .. } => Some(object),
                        _ => None,
                    };
                    links.push(super::PageLink {
                        object,
                        page: m.location.clone(),
                        url: url.to_owned(),
                    });
                }
                let complete = matches!(ev, MediaEvent::NavigateComplete { .. });
                match ev {
                    MediaEvent::StatusChanged(s) => m.status = s,
                    MediaEvent::NameChanged(t) => m.title = t,
                    MediaEvent::NavigateComplete { uri, .. } | MediaEvent::LocationChanged(uri) => {
                        // the browser plugin reports no "loaded" status
                        if complete && m.status == MediaStatus::Loading && p.plugin_name == "media_plugin_cef" {
                            m.status = MediaStatus::Loaded;
                        }
                        if uri.is_empty() || uri == m.location {
                            continue;
                        }
                        m.location = uri.clone();
                        // LLVOVolume::mediaNavigated
                        if let (MediaKey::Prim { object, face }, Some(entry)) = (m.key, m.entry.as_ref()) {
                            let refused = if !entry.check_url(&uri) {
                                Some("the whitelist")
                            } else if m.user_nav && uri != entry.current_url && !m.may_navigate {
                                Some("its interaction permissions")
                            } else {
                                None
                            };
                            if let Some(why) = refused {
                                // mediaNavigateBounceBack
                                log::info!("media: {} blocked by {why}", sanitize(&uri));
                                m.user_nav = false;
                                let back = entry.url().to_string();
                                if back != uri {
                                    m.url = back;
                                    m.nav_pending = true;
                                }
                            } else if m.user_nav && uri != entry.current_url {
                                m.user_nav = false;
                                navs.push((object, face, uri));
                            }
                        }
                    }
                    MediaEvent::ClickLinkHref { url, target } => {
                        if target == "_external" {
                            messages.push(aurora_i18n::tr!("media-update-external-link", url = url.to_string()));
                        } else if !url.is_empty() && url != m.location {
                            // in this media (no browser floater here)
                            m.user_nav = true;
                        }
                    }
                    MediaEvent::CloseRequest => close = true,
                    MediaEvent::CursorChanged(c) => m.cursor = c,
                    MediaEvent::PluginFailed(e) => {
                        log::warn!("media: plugin failed for {}: {e}", sanitize(&m.url));
                        m.failed = Some(e);
                    }
                    _ => {}
                }
            }
            m.can_back = p.history_back;
            m.can_forward = p.history_forward;
            m.current_time = p.current_time;
            m.duration = p.duration;
            if m.failed.is_some() {
                m.plugin = None;
                m.texture.ready = false;
                m.texture.clear_mask();
            }
            if close {
                m.wanted = false;
            }
        }
        self.messages.extend(messages);
        self.links.extend(links);
        navs
    }

    /// ObjectMediaNavigate: tell the region the face shows another page
    /// (others follow it); refused navigations bounce back.
    fn send_navigates(&mut self, world: &World, f: &MediaFrame, navs: Vec<(Uuid, u8, String)>) {
        while let Ok((object, face, result)) = self.nav_rx.try_recv() {
            if let Err(e) = result {
                log::info!("media: navigation of {object} face {face} refused ({e})");
                if let Some(m) = self.find_mut(&MediaKey::Prim { object, face })
                    && let Some(back) = m.entry.as_ref().map(|e| e.url().to_string())
                {
                    m.navigate(&back);
                }
            }
        }
        let Some((rt, http)) = f.net.as_ref() else {
            return;
        };
        for (object, face, url) in navs {
            let Some(cap) = self
                .objects
                .get(&object)
                .and_then(|om| world.objects.get(om.idx))
                .and_then(|o| world.regions.get(&o.key.region))
                .and_then(|r| r.caps.get("ObjectMediaNavigate"))
                .cloned()
            else {
                continue;
            };
            let (tx, http) = (self.nav_tx.clone(), http.clone());
            rt.spawn(async move {
                let mut m = Map::new();
                m.insert("object_id".into(), Llsd::Uuid(object));
                m.insert("current_url".into(), Llsd::String(url));
                m.insert("texture_index".into(), Llsd::Integer(face as i32));
                let r = async {
                    let resp = http
                        .post(&cap)
                        .header("Content-Type", "application/llsd+xml")
                        .header("Accept", "application/llsd+xml")
                        .body(aurora_llsd::to_xml(&Llsd::Map(m)))
                        .timeout(Duration::from_secs(30))
                        .send()
                        .await
                        .map_err(|e| e.without_url().to_string())?;
                    if !resp.status().is_success() {
                        return Err(format!("HTTP {}", resp.status()));
                    }
                    let body = aurora_net::http_body::read(resp, aurora_net::http_body::SMALL_REPLY)
                        .await
                        .map_err(|e| e.to_string())?;
                    match aurora_llsd::from_xml(&body) {
                        Ok(v) if v.has("error") => Err(format!("error {}", v.get("error").get("code").as_i32())),
                        _ => Ok(()),
                    }
                }
                .await;
                let _ = tx.send((object, face, r));
            });
        }
    }

    /// LLViewerMediaImpl::updateMediaImage: frames into the media textures
    /// (a power-of-two texture; the media fills its bottom-left part in GL
    /// terms, i.e. the bottom rows of our top-down textures).
    fn upload_textures(&mut self, renderer: &mut Renderer, textures: &mut TextureStreamer) {
        // A write the renderer confirmed since the last frame no longer
        // holds the slot: commit its pick mask before the in-flight guard,
        // so a continuously changing media uploads every frame rather than
        // every other one.
        let written = renderer.take_written_textures();
        if !written.is_empty() {
            self.texture_writes_confirmed(&written);
        }
        let mut budget = UPLOAD_BUDGET;
        let mut next_mask_write = self.next_mask_write;
        for m in &mut self.impls {
            let Some(p) = m.plugin.as_mut() else {
                continue;
            };
            if m.texture.pending.is_some() {
                // a write is in flight: its texels and alpha settle together
                // when the renderer confirms it (`texture_writes_confirmed`)
                continue;
            }
            let Some(frame) = p.frame() else {
                continue;
            };
            let (tw, th) = p.texture_size();
            let (tw, th) = (tw.max(1) as u32, th.max(1) as u32);
            let capable = p.transparent_capable();
            // A web page's alpha is real when the plugin advertises a
            // transparent canvas (only Aurora's patched CEF plugin does):
            // where the page paints no background its pixels are fully
            // transparent, so the texture keeps the page alpha and the
            // face blends (its registration below), as
            // LLViewerMediaImpl::updateMediaImage and LLPipeline do in
            // Second Life viewer PR #6015 by shadoskill
            // (indra/newview/llviewermedia.cpp, pipeline.cpp, originally
            // LGPL 2.1 only). The CEF buffer is premultiplied, so the
            // conversion below divides the alpha back out
            // (`aurora_media::unpremultiply`). A video plugin's fourth
            // byte is no alpha, and an older CEF plugin paints an opaque
            // canvas: both stay opaque.
            //
            // Justified difference from the rendering reference: the
            // Second Life viewer's Default release has no transparent
            // media background and draws every page opaque, so there is
            // no Default release behaviour to follow here (AGENTS.md
            // section 2). The behaviour follows the open Second Life
            // viewer PR #6015 against `develop` instead, behind the
            // off-by-default `transparent_background` setting; with the
            // setting off the Default release's opaque result stays.
            let preserve_alpha = self.transparent_background && capable;
            let fresh = m.texture.slot == 0 || m.texture.size != (tw, th);
            // A plugin switch at the same size (web page to video or
            // back, an older plugin for a capable one) reuses the slot:
            // its first frame still needs the new alpha classification.
            // Compare with `preserve_alpha`, what the slot must hold, not
            // with the plugin capability alone: with the setting off a
            // capable plugin keeps the opaque classification.
            let reclassify = needs_registration(fresh, m.texture.blend, preserve_alpha) && !fresh;
            let (mw, mh) = (frame.media_width.min(tw), frame.media_height.min(th));
            // A stopped page restarts with its mask cleared, and a resize
            // can keep the power-of-two slot: the mask starts over at
            // this frame's size and the frame uploads whole. Only a page's
            // alpha (transparency on) has a mask; with it off the slot
            // keeps its plain in-place upload. The displayed mask (`mask`)
            // is only replaced once the renderer confirms this write; the
            // new alpha is built in `next_mask`.
            let resize = preserve_alpha && m.texture.mask.dims() != (mw, mh);
            if !fresh && !reclassify && !resize && p.dirty().is_none() {
                continue;
            }
            let stride = frame.texture_width as usize;
            let bottom_up = frame.bottom_up;
            let rect = match (fresh || reclassify || resize, p.dirty()) {
                (false, Some(r)) => (
                    (r.left.max(0) as u32).min(mw),
                    (r.right.max(0) as u32).min(mw),
                    (r.bottom.max(0) as u32).min(mh),
                    (r.top.max(0) as u32).min(mh),
                ),
                _ => (0, mw, 0, mh),
            };
            let (x0, x1, y0, y1) = rect;
            let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
            if !fresh && !reclassify && (w as usize * h as usize * 4) > budget {
                // over budget: next frame
                continue;
            }
            if fresh && m.texture.retry_at.is_some_and(|at| Instant::now() < at) {
                continue;
            }
            if fresh {
                let clear: Vec<u8> = if preserve_alpha {
                    [255u8, 255, 255, 0].repeat((tw * th) as usize)
                } else {
                    [0u8, 0, 0, 255].repeat((tw * th) as usize)
                };
                let level = [MipLevel {
                    width: tw,
                    height: th,
                    data: &clear,
                }];
                let slot = if m.texture.slot == 0 {
                    renderer.create_texture(&level)
                } else if renderer.replace_texture(m.texture.slot, &level) {
                    Some(m.texture.slot)
                } else {
                    None
                };
                let Some(slot) = slot else {
                    // (when video memory may hold its page again; refused
                    // for good, or that time past, a little later all
                    // the same)
                    let now = Instant::now();
                    let at = renderer.textures.retry_after_refusal().filter(|&at| at > now);
                    m.texture.retry_at = Some(at.unwrap_or(now + REFUSED_RETRY));
                    continue;
                };
                m.texture.retry_at = None;
                m.texture.slot = slot;
                m.texture.size = (tw, th);
                if preserve_alpha {
                    textures.register_local_image(m.texture.id, slot, crate::scene::jobs::AlphaKind::Blend, true);
                } else {
                    textures.register_local(m.texture.id, slot);
                }
                m.texture.blend = preserve_alpha;
            } else if reclassify {
                // the slot is reused at the same size: its classification
                // starts over with this plugin's first frame, uploaded whole
                // below
                if preserve_alpha {
                    textures.register_local_image(m.texture.id, m.texture.slot, crate::scene::jobs::AlphaKind::Blend, true);
                } else {
                    textures.register_local(m.texture.id, m.texture.slot);
                }
                m.texture.blend = preserve_alpha;
            }
            let mut next_mask = if fresh || reclassify || resize {
                let mut mask = AlphaMask::default();
                mask.reset(mw, mh);
                mask
            } else {
                m.texture.mask.clone()
            };
            if w > 0 && h > 0 {
                let data = frame.data;
                let need = (w * h * 4) as usize;
                self.scratch.resize(need, 0);
                let mut ok = true;
                for k in 0..h {
                    // scratch row k = our texture row (th - y1 + k) when
                    // bottom-up, i.e. GL row (y1 - 1 - k)
                    let src_row = if bottom_up { y1 - 1 - k } else { y0 + k } as usize;
                    let s = (src_row * stride + x0 as usize) * 4;
                    let Some(src) = data.get(s..s + w as usize * 4) else {
                        ok = false;
                        break;
                    };
                    let dst = &mut self.scratch[(k * w * 4) as usize..((k + 1) * w * 4) as usize];
                    for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                        *d = convert_pixel(s, capable, preserve_alpha);
                    }
                }
                if ok {
                    if preserve_alpha {
                        // the transparency of the frame about to be queued,
                        // from its staged bytes; it becomes the displayed
                        // mask only when the renderer confirms the write (a
                        // deferred upload above never reaches here, so
                        // picking keeps the displayed frame's alpha)
                        for k in 0..h as usize {
                            let y_media = if bottom_up { mh - y1 + k as u32 } else { y0 + k as u32 };
                            let row = &self.scratch[(k * w as usize * 4)..((k + 1) * w as usize * 4)];
                            for (col, px) in row.as_chunks::<4>().0.iter().enumerate() {
                                next_mask.set(x0 + col as u32, y_media, px[3] == 0);
                            }
                        }
                    }
                    let y = if bottom_up { th - y1 } else { y0 };
                    if renderer.update_texture_region(m.texture.slot, x0, y, w, h, &self.scratch[..need]) {
                        budget = budget.saturating_sub(need);
                        m.texture.pending = Some(PendingMask {
                            mask: next_mask,
                            slot: m.texture.slot,
                            token: next_mask_write,
                        });
                        next_mask_write += 1;
                    } else {
                        // the renderer refused the write: drop this frame's
                        // alpha, keep the displayed mask and the old texels,
                        // and make the slot fresh for a full retry
                        m.texture.size = (0, 0);
                        m.texture.ready = false;
                        continue;
                    }
                }
            }
            p.reset_dirty();
            m.texture.ready = true;
        }
        self.next_mask_write = next_mask_write;
    }

    /// Texture overrides for the scene; objects whose faces change are rebuilt.
    fn publish(&mut self, world: &mut World) {
        let mut by_texture = HashMap::new();
        let mut by_face = HashMap::new();
        for m in &self.impls {
            if !m.texture.ready || m.plugin.is_none() {
                continue;
            }
            match m.key {
                MediaKey::Parcel => {
                    if !m.media_id.is_nil() {
                        by_texture.insert(m.media_id, m.texture.id);
                    }
                }
                MediaKey::Prim { object, face } => {
                    by_face.insert((object, face), m.texture.id);
                }
            }
        }
        if by_texture == world.media.by_texture && by_face == world.media.by_face {
            return;
        }
        let mut dirty_tex: HashSet<Uuid> = HashSet::new();
        for (k, v) in by_texture.iter() {
            if world.media.by_texture.get(k) != Some(v) {
                dirty_tex.insert(*k);
            }
        }
        for k in world.media.by_texture.keys() {
            if !by_texture.contains_key(k) {
                dirty_tex.insert(*k);
            }
        }
        let mut dirty_obj: HashSet<Uuid> = HashSet::new();
        for (k, v) in by_face.iter() {
            if world.media.by_face.get(k) != Some(v) {
                dirty_obj.insert(k.0);
            }
        }
        for k in world.media.by_face.keys() {
            if !by_face.contains_key(k) {
                dirty_obj.insert(k.0);
            }
        }
        world.media.by_texture = by_texture;
        world.media.by_face = by_face;
        if dirty_tex.is_empty() && dirty_obj.is_empty() {
            return;
        }
        // through `get_mut`: the scene sync visits the objects it marks; the
        // prim media objects by id, the users of a parcel placeholder (old
        // or new, so not only those of the parcel list) by a pass over every
        // object, done only when the parcel media starts, stops or changes
        let mut marked: Vec<usize> = dirty_obj.iter().filter_map(|id| world.objects.index_of_uuid(id)).collect();
        if !dirty_tex.is_empty() {
            marked.extend(
                world
                    .objects
                    .iter()
                    .filter(|(_, o)| {
                        o.te.as_ref()
                            .is_some_and(|te| te.faces.iter().any(|f| dirty_tex.contains(&f.texture)))
                    })
                    .map(|(i, _)| i),
            );
        }
        for i in marked {
            if let Some(o) = world.objects.get_mut(i) {
                o.material_dirty = true;
            }
        }
    }
}

/// Drop the slot → object link if the slot still names that object.
fn forget_slot(slot_ids: &mut HashMap<usize, Uuid>, idx: usize, id: &Uuid) {
    if slot_ids.get(&idx) == Some(id) {
        slot_ids.remove(&idx);
    }
}

/// Whether the media filter loads a media without asking: on items we wear
/// (attachments and HUDs), whoever made them, when the option is on.
/// Another avatar's attachments, objects in the world, the parcel media,
/// and an item whose avatar has not arrived yet are asked about. The Legacy
/// Viewer filters only the parcel media and music (filterMediaUrl,
/// indra/newview/llviewerparcelmedia.cpp), never prim media: asking about
/// the world's objects is already stricter, and asking about the HUDs one
/// bought too would question every worn item, with nothing playing until
/// answered.
fn trusted_by_filter(objects: &HashMap<Uuid, ObjMedia>, key: MediaKey, settings: &MediaSettings) -> bool {
    settings.filter_trust_own_worn
        && match key {
            MediaKey::Prim { object, .. } => objects.get(&object).is_some_and(|om| om.on_own_avatar),
            MediaKey::Parcel => false,
        }
}

/// Root avatar of an attachment.
fn attachment_avatar(world: &World, mut idx: usize) -> Option<Uuid> {
    for _ in 0..16 {
        let o = world.objects.get(idx)?;
        if o.is_avatar() {
            return Some(o.full_id);
        }
        idx = world.objects.parent_of(o)?;
    }
    None
}

/// mimeDiscoveryCoro: headers-only request following redirects; the type
/// up to ';', "text/html" when absent or on failure.
fn probe_mime(rt: &tokio::runtime::Handle, http: reqwest::Client, url: String) -> crossbeam_channel::Receiver<String> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let url = if url.contains("://") { url } else { format!("http://{url}") };
    rt.spawn(async move {
        let t = match http.head(&url).timeout(Duration::from_secs(15)).send().await {
            Ok(resp) => resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "text/html".into()),
            Err(e) => {
                log::info!("media: type probe of {} failed: {}", sanitize(&url), e.without_url());
                "text/html".into()
            }
        };
        let _ = tx.send(t);
    });
    rx
}

impl MediaImpl {
    /// LLViewerMediaImpl::updateVolume: retain per-source mute, volume and
    /// distance attenuation when the global audio override changes.
    fn output_volume(&self, channel_volume: f32) -> f32 {
        if self.muted {
            return 0.0;
        }
        let mut volume = channel_volume * self.volume;
        // measured from the ear, camera or avatar (mProximityCamera)
        if matches!(self.key, MediaKey::Prim { .. }) {
            if self.ear_distance > ROLLOFF_MAX {
                volume = 0.0;
            } else if self.ear_distance > ROLLOFF_MIN {
                let attenuation = 1.0 + ROLLOFF_RATE * (self.ear_distance - ROLLOFF_MIN);
                volume *= (1.0 / (attenuation * attenuation)).min(1.0);
            }
        }
        volume
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn capable_cef_pixels_composite_over_white_when_transparency_is_off() {
        // opaque BGRA keeps its colours
        assert_eq!(convert_pixel(&[10, 20, 30, 255], true, false), [30, 20, 10, 255]);
        // a transparent canvas pixel becomes white, not black
        assert_eq!(convert_pixel(&[0, 0, 0, 0], true, false), [255, 255, 255, 255]);
        // premultiplied half red over white, as a window page (`over_white`)
        assert_eq!(convert_pixel(&[0, 0, 128, 128], true, false), [255, 127, 127, 255]);
        // a video plugin's fourth byte is not alpha
        assert_eq!(convert_pixel(&[10, 20, 30, 0], false, false), [30, 20, 10, 255]);
        // with transparency on, the page alpha and straight colour are kept
        assert_eq!(convert_pixel(&[0, 0, 128, 128], true, true), [255, 0, 0, 128]);
    }

    #[test]
    fn the_pick_mask_commits_only_when_the_renderer_confirms_the_write() {
        let mut m = MediaManager::default();
        let mut media = MediaImpl::new(MediaKey::Parcel, String::new(), "text/html".into());
        media.texture.slot = 7;
        media.texture.size = (4, 4);
        media.texture.mask.reset(4, 4);
        m.impls.push(media);
        // a queued write's alpha stays pending until the renderer reports it made
        let mut next = AlphaMask::default();
        next.reset(4, 4);
        next.set(0, 0, true);
        m.impls[0].texture.pending = Some(PendingMask {
            mask: next,
            slot: 7,
            token: 1,
        });
        assert!(!m.impls[0].texture.mask.transparent(0, 0), "unconfirmed alpha is not displayed");
        m.texture_writes_confirmed(&[9]);
        assert!(m.impls[0].texture.pending.is_some(), "another slot's write does not confirm it");
        m.texture_writes_confirmed(&[7]);
        assert!(
            m.impls[0].texture.mask.transparent(0, 0),
            "the confirmed write's alpha is displayed"
        );
        assert!(m.impls[0].texture.pending.is_none());
        // a lost write keeps the displayed mask and discards the pending alpha
        let mut lost = AlphaMask::default();
        lost.reset(4, 4);
        lost.set(1, 1, true);
        m.impls[0].texture.pending = Some(PendingMask {
            mask: lost,
            slot: 7,
            token: 2,
        });
        m.note_lost_textures(&[7]);
        assert!(m.texture_lost(7));
        assert!(m.impls[0].texture.pending.is_none());
        assert!(m.impls[0].texture.mask.transparent(0, 0), "the displayed mask stays in force");
        assert!(!m.impls[0].texture.mask.transparent(1, 1));
    }

    #[test]
    fn a_delayed_loss_does_not_touch_a_new_owner_of_the_slot() {
        let mut m = MediaManager::default();
        let mut media = MediaImpl::new(MediaKey::Parcel, String::new(), "text/html".into());
        media.texture.slot = 7;
        media.texture.size = (4, 4);
        media.texture.mask.reset(4, 4);
        media.texture.pending = Some(PendingMask {
            mask: {
                let mut mask = AlphaMask::default();
                mask.reset(4, 4);
                mask.set(0, 0, true);
                mask
            },
            slot: 7,
            token: 3,
        });
        m.impls.push(media);
        // the renderer reports the loss now: the waiting entry keeps this
        // write's token, then the media face is replaced in the same slot
        m.note_lost_textures(&[7]);
        let mut fresh = MediaImpl::new(MediaKey::Parcel, String::new(), "text/html".into());
        fresh.texture.slot = 7;
        fresh.texture.size = (4, 4);
        fresh.texture.mask.reset(4, 4);
        fresh.texture.mask.set(2, 2, true);
        fresh.texture.pending = Some(PendingMask {
            mask: {
                let mut mask = AlphaMask::default();
                mask.reset(4, 4);
                mask.set(1, 1, true);
                mask
            },
            slot: 7,
            token: 4,
        });
        m.impls[0] = fresh;
        assert!(m.texture_lost(7), "the old loss is handled");
        assert!(m.impls[0].texture.pending.is_some(), "the new owner's write is untouched");
        assert_eq!(m.impls[0].texture.size, (4, 4), "the new owner's frame is not made fresh");
        // a healthy displayed frame with no recorded loss is untouched too
        m.impls[0].texture.pending = None;
        assert!(!m.texture_lost(7));
        assert_eq!(m.impls[0].texture.size, (4, 4));
        assert!(m.impls[0].texture.mask.transparent(2, 2));
    }

    #[test]
    fn a_same_size_plugin_switch_reregisters_the_alpha_classification() {
        // a fresh slot always registers
        assert!(needs_registration(true, false, true));
        assert!(needs_registration(true, true, false));
        // capable CEF (blended) to video or an older CEF (opaque)
        assert!(needs_registration(false, true, false));
        // video or an older CEF (opaque) to capable CEF (blended)
        assert!(needs_registration(false, false, true));
        // the same classification keeps the slot's registration
        assert!(!needs_registration(false, true, true));
        assert!(!needs_registration(false, false, false));
    }

    #[test]
    fn the_alpha_mask_follows_the_displayed_frame_only() {
        let mut mask = AlphaMask::default();
        assert!(!mask.transparent(0, 0), "no frame displayed reads opaque");
        mask.reset(4, 3);
        assert!(!mask.transparent(0, 0), "a fresh frame starts opaque");
        // a staged rect: the left half transparent
        for y in 0..3 {
            for x in 0..2 {
                mask.set(x, y, true);
            }
        }
        assert!(mask.transparent(0, 0));
        assert!(mask.transparent(1, 2));
        assert!(!mask.transparent(2, 0));
        assert!(!mask.transparent(4, 0), "outside the frame is opaque");
        assert!(!mask.transparent(-1, 0));
        // a later staged rect paints the left half opaque again; an
        // upload deferred between the two never touches the mask, so
        // picking keeps the displayed frame's alpha in force
        for y in 0..3 {
            for x in 0..2 {
                mask.set(x, y, false);
            }
        }
        assert!(!mask.transparent(0, 0));
        // replacement invalidates
        mask.set(0, 0, true);
        mask.clear();
        assert!(!mask.transparent(0, 0));
        assert_eq!(mask.dims(), (0, 0));
    }

    #[test]
    fn running_media_receives_changed_dimensions_scale_and_loop() {
        #[derive(Default)]
        struct Effective {
            size: (i32, i32),
            scale: bool,
            looping: bool,
            calls: usize,
        }
        impl MediaConfigTarget for Effective {
            fn size(&mut self, width: i32, height: i32) {
                self.size = (width, height);
                self.calls += 1;
            }
            fn auto_scale(&mut self, enabled: bool) {
                self.scale = enabled;
                self.calls += 1;
            }
            fn looping(&mut self, enabled: bool) {
                self.looping = enabled;
                self.calls += 1;
            }
        }
        let mut running = Effective {
            size: (640, 360),
            ..Default::default()
        };
        let changed = MediaEntry {
            width_pixels: 1024,
            height_pixels: 512,
            auto_scale: true,
            auto_loop: true,
            ..Default::default()
        };
        apply_entry_to_plugin(&mut running, (640, 360, false, false), &changed);
        assert_eq!(
            (running.size, running.scale, running.looping, running.calls),
            ((1024, 512), true, true, 3)
        );
        apply_entry_to_plugin(&mut running, (1024, 512, true, true), &changed);
        assert_eq!(running.calls, 3, "an unchanged entry must not reconfigure the plugin");
    }

    #[test]
    fn custom_scheme_links_in_media_act_only_on_a_click() {
        let link = |nav_type: &str| MediaEvent::ClickLinkNoFollow {
            url: "secondlife:///app/chat/824619/hello".into(),
            nav_type: nav_type.into(),
        };
        assert_eq!(link("clicked").clicked_url(), Some("secondlife:///app/chat/824619/hello"));
        assert_eq!(link("navigated").clicked_url(), None);
        assert_eq!(
            MediaEvent::clicked_url(&MediaEvent::ClickLinkNoFollow {
                url: String::new(),
                nav_type: "clicked".into()
            }),
            None
        );
        assert_eq!(MediaEvent::CloseRequest.clicked_url(), None);
    }

    #[test]
    fn minimized_mute_restores_media_source_volume_and_rolloff() {
        for key in [
            MediaKey::Parcel,
            MediaKey::Prim {
                object: Uuid::nil(),
                face: 0,
            },
        ] {
            let mut media = MediaImpl::new(key, String::new(), "text/html".into());
            media.volume = 0.6;
            media.ear_distance = 60.0;
            let before = media.output_volume(0.5);
            assert!(before > 0.0);
            assert_eq!(media.output_volume(0.0), 0.0);
            assert_eq!(media.output_volume(0.5), before);
            if key == MediaKey::Parcel {
                assert_eq!(before, 0.3);
            } else {
                assert!(before < 0.3);
                media.ear_distance = ROLLOFF_MAX + 1.0;
                assert_eq!(media.output_volume(0.5), 0.0);
            }
            media.muted = true;
            assert_eq!(media.output_volume(0.5), 0.0);
        }
    }

    /// The demo place, its media screen, and an ObjectMedia capability.
    fn world() -> (World, Uuid) {
        let mut w = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events() {
            w.apply(ev);
        }
        let (ev, screen, _) = crate::demo::media_screen();
        w.apply(ev);
        let main = w.main_region.expect("demo region");
        let r = w.regions.get_mut(&main).expect("demo region");
        Arc::make_mut(&mut r.caps).insert("ObjectMedia".into(), "http://example.invalid/media".into());
        (w, screen)
    }

    fn track(m: &mut MediaManager, w: &mut World) {
        m.track_objects(w, &|_| false, m.last_refresh);
    }

    fn reconcile(m: &mut MediaManager, w: &World) {
        let view = CullView::new(Mat4::IDENTITY, Vec3::ZERO, 720.0, 1.0);
        let settings = MediaSettings::default();
        m.reconcile_prims(
            w,
            &MediaFrame {
                view: &view,
                camera: Vec3::ZERO,
                ear: Vec3::ZERO,
                settings: &settings,
                autoplay: true,
                channel_volume: 1.0,
                agent_speed: 0.0,
                window_focused: true,
                gaming_mode: false,
                net: None,
                cache_dir: std::path::Path::new(""),
                language: "en",
            },
        );
    }

    #[test]
    fn prim_media_owner_navigation_uses_simulator_rights_not_owner_uuid_or_controls() {
        use crate::ui::context::flags::OBJECT_YOU_OWNER;

        let (mut w, screen) = world();
        w.agent_id = crate::demo::DEMO_AGENT;
        let idx = w.objects.index_of_uuid(&screen).expect("screen");
        let key = MediaKey::Prim { object: screen, face: 0 };
        let mut m = MediaManager::default();
        for owned in [true, false] {
            for owner in [Uuid::nil(), w.agent_id, Uuid::from_u128(42)] {
                let o = w.objects.get_mut(idx).expect("screen");
                o.owner_id = owner;
                o.update_flags = if owned { OBJECT_YOU_OWNER } else { 0 };
                for (interact, expected) in [(entry::PERM_OWNER, owned), (entry::PERM_ANYONE, true), (0, false)] {
                    for (controls, control_expected) in [(0, false), (entry::PERM_OWNER, owned), (entry::PERM_ANYONE, true), (7, true)] {
                        m.set_object_media(
                            screen,
                            ObjectMediaData {
                                version: 1,
                                faces: vec![Some(MediaEntry {
                                    current_url: "https://example.invalid/home".into(),
                                    perms_interact: interact,
                                    perms_control: controls,
                                    ..Default::default()
                                })],
                            },
                            true,
                        );
                        track(&mut m, &mut w);
                        reconcile(&mut m, &w);
                        let media = m.find(&key).expect("media");
                        assert_eq!(
                            media.may_navigate, expected,
                            "owned={owned}, owner={owner}, interact={interact}, controls={controls}"
                        );
                        assert_eq!(
                            media.may_control, control_expected,
                            "control owned={owned}, owner={owner}, interact={interact}, controls={controls}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn prim_media_child_navigation_follows_current_root_rights_without_media_updates() {
        use crate::ui::context::flags::OBJECT_YOU_OWNER;

        let (mut w, screen) = world();
        w.agent_id = crate::demo::DEMO_AGENT;
        let idx = w.objects.index_of_uuid(&screen).expect("screen");
        let (root, _) = plain(&w);
        let own_avatar = w.objects.index_of_uuid(&w.agent_id).expect("our avatar");
        let own_local = w.objects.get(own_avatar).expect("our avatar").key.local_id;
        let root_local = w.objects.get(root).expect("root").key.local_id;
        let key = MediaKey::Prim { object: screen, face: 0 };
        let mut m = MediaManager::default();
        m.demo_entry(screen, 0, "https://example.invalid/home");
        let data = m.local_entries.get_mut(&screen).expect("local data");
        let entry = data.faces[0].as_mut().expect("media entry");
        entry.perms_interact = entry::PERM_OWNER;
        entry.perms_control = 0;
        let child = w.objects.get_mut(idx).expect("screen");
        child.parent_id = root_local;
        child.owner_id = Uuid::nil();
        child.update_flags = 0;
        w.objects.get_mut(own_avatar).expect("our avatar").update_flags = OBJECT_YOU_OWNER;
        for worn in [false, true] {
            w.objects.get_mut(root).expect("root").parent_id = if worn { own_local } else { 0 };
            for owned in [true, false, true] {
                let o = w.objects.get_mut(root).expect("root");
                o.owner_id = Uuid::nil();
                o.update_flags = if owned { OBJECT_YOU_OWNER } else { 0 };
                w.objects.get_mut(idx).expect("screen").update_flags = if owned { 0 } else { OBJECT_YOU_OWNER };
                track(&mut m, &mut w);
                reconcile(&mut m, &w);
                assert_eq!(m.find(&key).expect("media").may_navigate, owned, "worn={worn}, owned={owned}");
            }
        }
    }

    /// A demo object without media faces.
    fn plain(w: &World) -> (usize, Uuid) {
        w.objects
            .iter()
            .find(|(_, o)| !o.is_avatar() && o.te.as_ref().is_some_and(|te| te.faces.iter().all(|f| f.media_flags & 1 == 0)))
            .map(|(i, o)| (i, o.full_id))
            .expect("plain object")
    }

    fn set_media_flag(w: &mut World, idx: usize, on: bool, tracked: bool) {
        let o = if tracked {
            w.objects.get_mut(idx)
        } else {
            w.objects.slots.get_mut(idx).and_then(|o| o.as_mut())
        }
        .expect("object");
        let te = Arc::make_mut(o.te.as_mut().expect("texture entry"));
        te.faces[0].media_flags = u8::from(on);
    }

    #[test]
    fn media_objects_follow_the_change_feed() {
        let (mut w, screen) = world();
        let mut m = MediaManager::default();
        // first update: every object, the screen's data is asked for
        track(&mut m, &mut w);
        assert!(m.objects.contains_key(&screen));
        assert!(m.client.is_queued(&screen));
        let (idx, id) = plain(&w);
        assert!(!m.objects.contains_key(&id));
        // an object gains media
        set_media_flag(&mut w, idx, true, true);
        track(&mut m, &mut w);
        assert_eq!(m.objects.get(&id).map(|e| e.idx), Some(idx));
        assert!(m.client.is_queued(&id));
        // and loses it
        set_media_flag(&mut w, idx, false, true);
        track(&mut m, &mut w);
        assert!(!m.objects.contains_key(&id));
        assert!(!m.slot_ids.contains_key(&idx));
        // a change behind the store's back is not visited: no full pass
        set_media_flag(&mut w, idx, true, false);
        track(&mut m, &mut w);
        assert!(!m.objects.contains_key(&id));
        // ...except after `clear`
        m.clear();
        track(&mut m, &mut w);
        assert!(m.objects.contains_key(&id) && m.objects.contains_key(&screen));
    }

    #[test]
    fn removed_media_objects_are_forgotten_even_when_the_slot_is_reused() {
        let (mut w, screen) = world();
        let mut m = MediaManager::default();
        track(&mut m, &mut w);
        let idx = w.objects.index_of_uuid(&screen).expect("screen");
        w.objects.remove_idx(idx);
        // the freed slot takes another object before the media update
        let (ev, _, _) = crate::demo::media_screen();
        let aurora_net::NetEvent::ObjectUpdates { handle, mut objects } = ev else {
            panic!("object update");
        };
        let mut other = objects.remove(0);
        other.full_id = Uuid::from_u128(0xfeed);
        other.local_id += 1000;
        if let Some(te) = other.texture_entry.as_mut() {
            Arc::make_mut(te).faces.iter_mut().for_each(|f| f.media_flags = 0);
        }
        let reused = w.objects.upsert(handle, other);
        assert_eq!(reused, idx);
        track(&mut m, &mut w);
        assert!(!m.objects.contains_key(&screen));
        assert!(!m.objects.contains_key(&Uuid::from_u128(0xfeed)));
        assert!(m.slot_ids.is_empty(), "{:?}", m.slot_ids);
    }

    #[test]
    fn fetch_follows_the_media_version() {
        let (mut w, screen) = world();
        let mut m = MediaManager::default();
        track(&mut m, &mut w);
        // as if the data of version 5 had arrived
        m.client.clear();
        if let Some(e) = m.objects.get_mut(&screen) {
            e.fetched_version = Some(5);
        }
        let idx = w.objects.index_of_uuid(&screen).expect("screen");
        let agent = Uuid::from_u128(7);
        let set_url = |w: &mut World, v: u32| {
            if let Some(o) = w.objects.get_mut(idx) {
                o.media_url = format!("x-mv:{v:010}/{agent}");
            }
        };
        set_url(&mut w, 5);
        track(&mut m, &mut w);
        assert!(!m.client.is_queued(&screen), "same version: no fetch");
        assert_eq!(m.objects.get(&screen).map(|e| e.changed_by), Some(agent));
        set_url(&mut w, 6);
        track(&mut m, &mut w);
        assert!(m.client.is_queued(&screen), "newer version: fetched");
    }

    #[test]
    fn visibility_expiry_demotes_an_already_queued_refresh_below_a_hud_load() {
        let (mut w, screen) = world();
        let idx = w.objects.index_of_uuid(&screen).expect("screen");
        let mut m = MediaManager::default();
        track(&mut m, &mut w);
        m.client.clear();
        m.client.request(screen, "cap", true, entry::WORLD);
        let entry = m.objects.get_mut(&screen).expect("tracked screen");
        entry.fetched_version = Some(0);
        entry.asked_version = Some(0);
        let shown_at = Instant::now();
        let mut media = MediaImpl::new(
            MediaKey::Prim { object: screen, face: 0 },
            "https://example.invalid".into(),
            String::new(),
        );
        media.interest = 10.0;
        m.impls.push(media);
        m.note_shown(shown_at);
        m.visit(&w, idx, &|_| false, shown_at);
        assert_eq!(m.client.queued_priority(&screen), Some(entry::SHOWN));
        m.impls[0].interest = 0.0;

        // A new scan expires history once, then visiting demotes the existing
        // request even though its version was already asked.
        let expired = shown_at + RECENTLY_SHOWN + Duration::from_millis(1);
        m.expire_visibility(expired);
        m.note_shown(expired);
        m.visit(&w, idx, &|_| false, expired);
        assert_eq!(m.client.queued_priority(&screen), Some(entry::WORLD));

        let hud = Uuid::from_u128(0x2260);
        m.client.request(hud, "cap", false, entry::HUD);
        assert_eq!(m.client.next_due_object(expired, |_| Some((0.0, 1.0))), Some(hud));
    }

    #[test]
    fn a_failed_fetch_waits_for_the_next_media_change() {
        let (mut w, screen) = world();
        let idx = w.objects.index_of_uuid(&screen).expect("screen");
        let set_url = |w: &mut World, v: u32| {
            if let Some(o) = w.objects.get_mut(idx) {
                o.media_url = format!("x-mv:{v:010}/{}", Uuid::from_u128(7));
            }
        };
        set_url(&mut w, 3);
        let mut m = MediaManager::default();
        track(&mut m, &mut w);
        assert!(m.client.is_queued(&screen));
        // the simulator stayed busy past the retries: the client gave up
        m.client.clear();
        for later in 1..4 {
            let at = m.last_refresh + Duration::from_millis(600 * later);
            m.track_objects(&mut w, &|_| false, at);
            assert!(!m.client.is_queued(&screen), "same version: not asked again");
        }
        // the script changes the screen: its new data is asked for
        set_url(&mut w, 4);
        track(&mut m, &mut w);
        assert!(m.client.is_queued(&screen));
        assert_eq!(m.objects.get(&screen).and_then(|e| e.asked_version), Some(4));
    }

    #[test]
    fn fetch_waits_for_the_capability_without_a_full_pass() {
        let (mut w, screen) = world();
        let main = w.main_region.expect("demo region");
        if let Some(r) = w.regions.get_mut(&main) {
            r.caps = Arc::default();
        }
        let mut m = MediaManager::default();
        track(&mut m, &mut w);
        assert!(m.objects.contains_key(&screen) && !m.client.is_queued(&screen));
        if let Some(r) = w.regions.get_mut(&main) {
            Arc::make_mut(&mut r.caps).insert("ObjectMedia".into(), "http://example.invalid/media".into());
        }
        track(&mut m, &mut w);
        assert!(!m.client.is_queued(&screen), "not before the refresh");
        let later = m.last_refresh + Duration::from_millis(600);
        m.track_objects(&mut w, &|_| false, later);
        assert!(m.client.is_queued(&screen));
    }

    #[test]
    fn media_on_another_avatar_is_seen_once_its_parents_arrive() {
        let (mut w, screen) = world();
        let mut m = MediaManager::default();
        track(&mut m, &mut w);
        assert_eq!(m.objects.get(&screen).map(|e| e.on_other_avatar), Some(false));
        // the screen becomes the child of an avatar not known yet
        let idx = w.objects.index_of_uuid(&screen).expect("screen");
        let (ev, _, _) = crate::demo::media_screen();
        let aurora_net::NetEvent::ObjectUpdates { handle, mut objects } = ev else {
            panic!("object update");
        };
        let mut avatar = objects.remove(0);
        avatar.pcode = aurora_prim::params::LL_PCODE_LEGACY_AVATAR;
        avatar.texture_entry = None;
        avatar.full_id = Uuid::from_u128(0xa1);
        avatar.local_id = 0xa1a1;
        if let Some(o) = w.objects.get_mut(idx) {
            o.parent_id = avatar.local_id;
        }
        track(&mut m, &mut w);
        assert_eq!(m.objects.get(&screen).map(|e| e.on_other_avatar), Some(false));
        // the avatar arrives: seen at the next refresh, without the screen changing
        w.objects.upsert(handle, avatar);
        let later = m.last_refresh + Duration::from_millis(600);
        m.track_objects(&mut w, &|_| false, later);
        assert_eq!(m.objects.get(&screen).map(|e| e.on_other_avatar), Some(true));
    }

    #[test]
    fn only_media_on_our_own_worn_items_skips_the_filter_question() {
        let (mut w, screen) = world();
        w.agent_id = crate::demo::DEMO_AGENT;
        let own = w
            .objects
            .iter()
            .find(|(_, o)| o.full_id == crate::demo::DEMO_AGENT)
            .map(|(_, o)| o.key.local_id)
            .expect("our avatar");
        let mut m = MediaManager::default();
        let on = MediaSettings::default();
        let off = MediaSettings {
            filter_trust_own_worn: false,
            ..MediaSettings::default()
        };
        let key = MediaKey::Prim { object: screen, face: 0 };
        let idx = w.objects.index_of_uuid(&screen).expect("screen");
        let parent_to = |w: &mut World, parent: u32| {
            if let Some(o) = w.objects.get_mut(idx) {
                o.parent_id = parent;
            }
        };
        // in the world
        track(&mut m, &mut w);
        assert!(!trusted_by_filter(&m.objects, key, &on));
        // worn by us, its item not known yet (or a temporary attachment,
        // worn from no item): trusted
        parent_to(&mut w, own);
        let item = Uuid::from_u128(0x17e3);
        if let Some(o) = w.objects.get_mut(idx) {
            o.name_values = format!("AttachItemID STRING RW SV {item}");
        }
        track(&mut m, &mut w);
        assert!(m.objects.get(&screen).is_some_and(|e| e.on_own_avatar));
        assert!(trusted_by_filter(&m.objects, key, &on), "creator unknown");
        // whoever made the item: a HUD bought from someone else is trusted
        // as one we made
        let made_by = |w: &mut World, creator: Uuid| {
            w.inventory.add_items(vec![aurora_net::inventory::InvItem {
                id: item,
                name: "Screen".into(),
                creator,
                owner: w.agent_id,
                ..Default::default()
            }]);
        };
        // the item arrives later: seen at the next refresh
        let refresh = |m: &mut MediaManager, w: &mut World| {
            let later = m.last_refresh + Duration::from_millis(600);
            m.track_objects(w, &|_| false, later);
        };
        made_by(&mut w, Uuid::from_u128(0x5747));
        refresh(&mut m, &mut w);
        assert!(trusted_by_filter(&m.objects, key, &on), "made by someone else");
        assert!(!trusted_by_filter(&m.objects, key, &off), "the option off asks");
        // made by us, as an attachment or a HUD
        made_by(&mut w, crate::demo::DEMO_AGENT);
        refresh(&mut m, &mut w);
        assert!(trusted_by_filter(&m.objects, key, &on));
        assert!(!trusted_by_filter(&m.objects, key, &off), "the option off asks again");
        m.track_objects(&mut w, &|_| true, m.last_refresh);
        assert!(trusted_by_filter(&m.objects, key, &on), "a HUD of ours");
        // worn, but the avatar (or a parent) has not arrived: asked
        parent_to(&mut w, 0xdead);
        track(&mut m, &mut w);
        assert!(!trusted_by_filter(&m.objects, key, &on));
        // worn by someone else
        let (ev, _, _) = crate::demo::media_screen();
        let aurora_net::NetEvent::ObjectUpdates { handle, mut objects } = ev else {
            panic!("object update");
        };
        let mut avatar = objects.remove(0);
        avatar.pcode = aurora_prim::params::LL_PCODE_LEGACY_AVATAR;
        avatar.texture_entry = None;
        avatar.full_id = Uuid::from_u128(0xa1);
        avatar.local_id = 0xa1a1;
        w.objects.upsert(handle, avatar);
        parent_to(&mut w, 0xa1a1);
        track(&mut m, &mut w);
        assert!(m.objects.get(&screen).is_some_and(|e| e.on_other_avatar));
        assert!(!trusted_by_filter(&m.objects, key, &on));
        // the parcel media never
        assert!(!trusted_by_filter(&m.objects, MediaKey::Parcel, &on));
    }

    #[test]
    fn parcel_list_follows_objects_and_the_parcel_texture() {
        let (mut w, _) = world();
        let mut m = MediaManager::default();
        let tex = crate::demo::parcel_media_texture();
        let users = |w: &World, t: Uuid| -> Vec<usize> {
            let mut v: Vec<usize> = w
                .objects
                .iter()
                .filter(|(_, o)| o.te.as_ref().is_some_and(|te| te.faces.iter().any(|f| f.texture == t)))
                .map(|(i, _)| i)
                .collect();
            v.sort();
            v
        };
        let listed = |m: &MediaManager| -> Vec<usize> {
            let mut v = m.parcel_objects.as_slice().to_vec();
            v.sort();
            v
        };
        Arc::make_mut(w.parcel.as_mut().expect("demo parcel")).media.media_id = Uuid::nil();
        track(&mut m, &mut w);
        assert!(listed(&m).is_empty(), "no parcel media");
        Arc::make_mut(w.parcel.as_mut().expect("demo parcel")).media.media_id = tex;
        track(&mut m, &mut w);
        assert!(!users(&w, tex).is_empty());
        assert_eq!(listed(&m), users(&w, tex));
        // an object starts showing the placeholder, another one is removed
        let (idx, _) = plain(&w);
        if let Some(o) = w.objects.get_mut(idx) {
            Arc::make_mut(o.te.as_mut().expect("texture entry")).faces[0].texture = tex;
        }
        let gone = users(&w, tex).into_iter().find(|&i| i != idx).expect("another user");
        w.objects.remove_idx(gone);
        track(&mut m, &mut w);
        assert!(listed(&m).contains(&idx) && !listed(&m).contains(&gone));
        assert_eq!(listed(&m), users(&w, tex));
        // another placeholder: the list is rebuilt
        let other = w
            .objects
            .get(idx)
            .and_then(|o| o.te.as_ref())
            .map(|te| te.faces[1].texture)
            .expect("face 1");
        Arc::make_mut(w.parcel.as_mut().expect("demo parcel")).media.media_id = other;
        track(&mut m, &mut w);
        assert_eq!(listed(&m), users(&w, other));
    }

    #[test]
    fn local_entries_count_as_media() {
        let (mut w, _) = world();
        let mut m = MediaManager::default();
        track(&mut m, &mut w);
        let (_, id) = plain(&w);
        m.demo_entry(id, 0, "https://example.invalid/page");
        track(&mut m, &mut w);
        let e = m.objects.get(&id).expect("local media object");
        assert_eq!(e.fetched_version, Some(1));
        assert!(e.data.as_ref().is_some_and(|d| d.faces[0].is_some()));
        assert!(!m.client.is_queued(&id), "local data is not fetched");
    }
}
