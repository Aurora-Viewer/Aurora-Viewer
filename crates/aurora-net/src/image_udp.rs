// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/lltexturefetch.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, OpenSim compatibility)
//   [Firestorm] newview/llvoavatar.cpp, newview/llviewertexture.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, Legacy Bake)
//   [Firestorm] newview/llviewertexturelist.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llimage/llimage.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! UDP fetch of a bake the simulator keeps itself.
//!
//! `LLTextureFetch::sendRequestListToSimulators`, `receiveImageHeader`,
//! `receiveImagePacket` and `LLTextureFetchWorker::insertPacket`
//! (`indra/newview/lltexturefetch.cpp`). When the login has no appearance
//! service, `LLVOAvatar::getImage` asks the avatar's object host with
//! `RequestImage` (`FTT_HOST_BAKE`, `mCanUseHTTP = false` in
//! `LLViewerFetchedTexture`) instead of HTTP. OpenSim stores an uploaded
//! bake only in that simulator's local cache, so an external asset server
//! answers 404.
//!
//! Visible difference from Firestorm, kept on purpose: a packet that
//! arrives before its header is stored and used, and a duplicate packet or
//! a duplicate header is ignored. Firestorm cancels the transfer
//! (`mCancelQueue`) in those cases and asks again. Cancelling drops bytes
//! that are already arriving. A transfer the viewer no longer wants is
//! still cancelled with `DiscardLevel` -1.
//!
//! The simulator's numbers are bounded: an image larger than
//! [`MAX_IMAGE_BYTES`], a packet count that does not fit, or a packet index
//! past that size is ignored, and the packets held before their header are
//! capped for all the images together ([`MAX_EARLY_PACKETS`]), so a broken or
//! hostile simulator cannot make the viewer keep or reserve unbounded memory.
//! All the unfinished images share [`MAX_HELD_BYTES`], and one that receives
//! nothing for a while gives its bytes back.
//! Packets that do not add up to the header's size are asked again a few
//! times, waiting longer each time, then the image is given up as missing.
//!
//! `ImageNotInDatabase` marks an image missing only when it comes from the
//! simulator it was asked of and the image is not already complete. Two
//! circuits can hold the same region handle for a while (a handoff): the
//! circuit is what a transfer belongs to ([`Fetch::asked`]), and one whose
//! region moves to another circuit starts over there. A missing
//! image is asked again when the viewer acquires it afresh ([`Want::fresh`]),
//! as `LLVOAvatar::getBakedTextureImage` clears the missing flag
//! (`setIsMissingAsset(false)`) on every `setTETexture`, or when the avatar's
//! region changes.

use aurora_msg::msgs::{self, RequestImage};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Images in one `RequestImage` (`IMAGES_PER_REQUEST`).
const IMAGES_PER_REQUEST: usize = 50;
/// How often a simulator is asked (`REQUEST_DELTA_TIME`, 10 Hz).
const REQUEST_DELTA: Duration = Duration::from_millis(100);
/// Priority must move by this much, and a second must pass, before another
/// request (`MIN_DELTA_PRIORITY`, `MIN_REQUEST_TIME`).
const MIN_DELTA_PRIORITY: f32 = 1000.0;
const MIN_REQUEST_TIME: Duration = Duration::from_secs(1);
/// A request is repeated at least this often (`SIM_LAZY_FLUSH_TIMEOUT`).
const SIM_LAZY_FLUSH: Duration = Duration::from_secs(10);
/// Header data, and every packet that is not the first or the last
/// (`FIRST_PACKET_SIZE`, `MAX_IMG_PACKET_SIZE` in `llimage.h`).
const FIRST_PACKET_SIZE: usize = 600;
const MAX_IMG_PACKET_SIZE: usize = 1000;
/// Largest image accepted over UDP. A 1024×1024 bake is far below this.
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
/// Packets of a [`MAX_IMAGE_BYTES`] image: the 600-byte first packet, then
/// 1000 bytes each.
const MAX_PACKETS: usize = 1 + (MAX_IMAGE_BYTES - FIRST_PACKET_SIZE).div_ceil(MAX_IMG_PACKET_SIZE);
/// Packets held before their image's header, all images together. Firestorm
/// drops every one of them (`receiveImagePacket` before the
/// header cancels); a reordered packet or two is what this keeps.
pub const MAX_EARLY_PACKETS: usize = 256;
/// Bytes held for unfinished images, all together: some sixty bakes of
/// 1 MB under way at once. A packet past it is dropped, and asked again with
/// the next lazy request; only the fullest image goes on ([`Fetch::packet`]),
/// by [`MAX_IMAGE_BYTES`] at most.
pub const MAX_HELD_BYTES: usize = 64 * 1024 * 1024;
/// An unfinished image that receives nothing for this long, three lazy
/// requests, gives back what it holds and starts over at the next one.
const STALLED: Duration = Duration::from_secs(30);
/// Times packets short of the header's size are asked again before the
/// image is given up as missing. The first retry waits [`MIN_REQUEST_TIME`],
/// each next one twice as long.
const MAX_SHORT_RETRIES: u8 = 3;

/// Missing images remembered once nobody asks for them any more. Past it they
/// are all forgotten, and the viewer is told as when their circuit changes
/// ([`Fetch::take_reopened`]): it stopped asking for one it still shows, and
/// nothing here would ask the region's next circuit for it. Such a bake is
/// asked once more; the others are forgotten there too.
const MAX_UNWANTED_MISSING: usize = 1024;

/// `IMG_TYPE` (`llimage.h`). A host bake is `TYPE_AVATAR_BAKE`
/// (`LLTextureFetchWorker::mType` when the host is set).
pub const TYPE_NORMAL: u8 = 0;
pub const TYPE_AVATAR_BAKE: u8 = 1;

/// One image the viewer wants from a simulator.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    pub region: u64,
    pub image: Uuid,
    /// Identifies this request generation, so a late reply from an earlier
    /// request can be rejected by the viewer.
    pub generation: u64,
    pub discard: i8,
    pub priority: f32,
    pub bake: bool,
    /// The viewer has just acquired the texture (a new entry, or one nothing
    /// held any more): an earlier `ImageNotInDatabase` is forgotten and the
    /// image is asked again (`setIsMissingAsset(false)` on `setTETexture`).
    pub fresh: bool,
}

/// What a received packet completed.
#[derive(Debug, Clone, PartialEq)]
pub enum Arrival {
    /// Every packet, in index order, cut to the header's size.
    Complete(Vec<u8>),
    /// The packets never added up to the header's size: given up as missing.
    GaveUp,
}

/// One `RequestImage` block.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRequest {
    pub image: Uuid,
    pub discard: i8,
    pub priority: f32,
    pub packet: u32,
    pub type_: u8,
}

/// One `RequestImage` message for a single simulator.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub region: u64,
    /// The circuit it goes to: a cancel goes where the request went, even
    /// once another circuit has the region.
    pub to: SocketAddr,
    pub items: Vec<ImageRequest>,
}

#[derive(Debug)]
struct Slot {
    region: u64,
    generation: u64,
    discard: i8,
    priority: f32,
    bake: bool,
    /// Present in the latest [`Fetch::sync`]. A missing image stays.
    seen: bool,
    /// `ImageNotInDatabase`: never asked again.
    missing: bool,
    header: bool,
    total: u16,
    size: u32,
    /// Highest contiguous packet index stored, or -1 when packet 0 is absent
    /// (`mLastPacket` starts at -1, so the first request asks for packet 0).
    last: i32,
    /// Packet index to bytes. Kept even when the header has not arrived.
    parts: std::collections::HashMap<u16, Vec<u8>>,
    /// Bytes in `parts`.
    held: usize,
    /// When its last packet was kept.
    heard: Option<Instant>,
    done: bool,
    sent_discard: Option<i8>,
    sent_priority: f32,
    sent_at: Option<Instant>,
    /// The circuit it was last asked of.
    asked: Option<SocketAddr>,
    /// That circuit was closed since: one opened again at the same address
    /// is another one.
    closed: bool,
    /// Times the packets came short of the header's size.
    short: u8,
    /// Not asked again before this (after packets that came short).
    not_before: Option<Instant>,
}

/// Images in flight over UDP, and the requests waiting to leave.
#[derive(Debug, Default)]
pub struct Fetch {
    slots: std::collections::HashMap<Uuid, Slot>,
    cancels: Vec<Cancel>,
    reopened: Vec<(Uuid, u64, u64)>,
    last_flush: Option<Instant>,
}

/// A transfer to stop, on the circuit it was asked of.
#[derive(Debug)]
struct Cancel {
    region: u64,
    to: SocketAddr,
    image: Uuid,
}

impl Fetch {
    /// Replace the set of images we want. One we drop is cancelled.
    /// `ImageNotInDatabase` stays missing, so a later want does not ask again
    /// unless it is [`Want::fresh`] or names another region. Returns the
    /// images wanted that stay missing, for the viewer to be told again (an
    /// entry that missed the first answer would otherwise wait forever).
    pub fn sync(&mut self, wants: &[Want]) -> Vec<Uuid> {
        for slot in self.slots.values_mut() {
            slot.seen = false;
        }
        let mut still_missing = Vec::new();
        for w in wants {
            if let Some(slot) = self.slots.get_mut(&w.image) {
                slot.seen = true;
                if slot.generation != w.generation && slot.region == w.region {
                    self.cancels.extend(slot.cancel(w.image));
                    *slot = Slot::new(w);
                    continue;
                }
                if slot.missing && (slot.region != w.region || w.fresh) {
                    // Another simulator may have it (the avatar moved, or we
                    // did), or the viewer acquired it again.
                    *slot = Slot::new(w);
                    continue;
                }
                if slot.missing {
                    still_missing.push(w.image);
                    continue;
                }
                if slot.region != w.region {
                    // The avatar's new simulator is asked at once, not at the
                    // next lazy flush, and the old one is told to stop
                    // (an unfinished bake follows its avatar). A completed
                    // transfer is reset too: its queued reply may belong to
                    // the old region and must not be joined to the new one.
                    self.cancels.extend(slot.cancel(w.image));
                    *slot = Slot::new(w);
                    continue;
                }
                slot.discard = w.discard;
                slot.priority = w.priority;
                slot.bake = w.bake;
            } else {
                self.slots.insert(w.image, Slot::new(w));
            }
        }
        // A finished transfer is left alone (`removeFromNetworkQueue(worker,
        // false)`); only one still in flight is cancelled.
        let unwanted = self.slots.values().filter(|slot| slot.missing && !slot.seen).count();
        let remember = unwanted <= MAX_UNWANTED_MISSING;
        let (cancels, reopened) = (&mut self.cancels, &mut self.reopened);
        self.slots.retain(|id, slot| {
            let keep = slot.seen || slot.missing && remember;
            if !keep {
                cancels.extend(slot.cancel(*id));
                if slot.missing {
                    reopened.push((*id, slot.region, slot.generation));
                }
            }
            keep
        });
        still_missing
    }

    /// Requests and cancels that are due at `now`. Empty when the last send
    /// was under 100 ms ago, or when nothing is due. The timer advances only
    /// when something is returned, so the first want leaves at once and an
    /// idle fetch does not postpone the next one.
    ///
    /// `circuit` is where a region is sent to: a slot of a region without one
    /// is left unmarked, so it leaves at once when the circuit comes. A slot
    /// whose region is on another circuit now is asked again there from its
    /// start, and one the first circuit did not have is reopened
    /// ([`Fetch::take_reopened`]). `open`: whether a circuit is still there; a
    /// cancel to one that is gone is dropped (nothing there to stop).
    pub fn take_outbound(
        &mut self,
        now: Instant,
        circuit: impl Fn(u64) -> Option<SocketAddr>,
        open: impl Fn(SocketAddr) -> bool,
    ) -> Vec<Batch> {
        if self.last_flush.is_some_and(|t| now.saturating_duration_since(t) < REQUEST_DELTA) {
            return Vec::new();
        }
        let mut requests: BTreeMap<(u64, SocketAddr), Vec<ImageRequest>> = BTreeMap::new();
        let (cancels, reopened) = (&mut self.cancels, &mut self.reopened);
        self.slots.retain(|id, slot| {
            let replaced = slot.missing
                && slot
                    .asked
                    .is_some_and(|asked| circuit(slot.region).is_some_and(|addr| slot.closed || addr != asked));
            if replaced {
                reopened.push((*id, slot.region, slot.generation));
            }
            !replaced
        });
        for (id, slot) in &mut self.slots {
            if slot.held > 0 && slot.heard.is_none_or(|at| now.saturating_duration_since(at) >= STALLED) {
                slot.clear_parts();
            }
            let Some(addr) = circuit(slot.region) else {
                continue;
            };
            if slot.closed {
                // (the new circuit knows nothing of the transfer: no cancel)
                slot.restart();
            } else if slot.asked.is_some_and(|asked| asked != addr) {
                cancels.extend(slot.cancel(*id));
                slot.restart();
            }
            if !slot.due(now) {
                continue;
            }
            slot.asked = Some(addr);
            let item = ImageRequest {
                image: *id,
                discard: slot.discard,
                priority: slot.priority,
                packet: (slot.last + 1) as u32,
                type_: if slot.bake { TYPE_AVATAR_BAKE } else { TYPE_NORMAL },
            };
            slot.sent_discard = Some(slot.discard);
            slot.sent_priority = slot.priority;
            slot.sent_at = Some(now);
            requests.entry((slot.region, addr)).or_default().push(item);
        }
        // A cancel for an image asked again of the same circuit is dropped
        // (`LLTextureFetch::addToNetworkQueue` erases it from mCancelQueue),
        // else it would leave after the new request and stop it.
        let mut cancel_by: BTreeMap<(u64, SocketAddr), Vec<ImageRequest>> = BTreeMap::new();
        for Cancel { region, to, image } in std::mem::take(&mut self.cancels) {
            if !open(to) || self.slots.get(&image).is_some_and(|slot| slot.asked == Some(to)) {
                continue;
            }
            cancel_by.entry((region, to)).or_default().push(ImageRequest {
                image,
                discard: -1,
                priority: 0.0,
                packet: 0,
                type_: TYPE_NORMAL,
            });
        }
        let mut batches = Vec::new();
        for ((region, to), mut items) in requests {
            // LLTextureFetchWorker::Compare (indra/newview/lltexturefetch.cpp):
            // the highest priority first, so a simulator with more than 50
            // wants gets the most important ones in the first message; the
            // id keeps equal priorities in a stable order
            items.sort_by(|a, b| b.priority.total_cmp(&a.priority).then(a.image.cmp(&b.image)));
            push_chunks(region, to, items, &mut batches);
        }
        for ((region, to), mut items) in cancel_by {
            items.sort_by_key(|item| item.image);
            push_chunks(region, to, items, &mut batches);
        }
        if !batches.is_empty() {
            self.last_flush = Some(now);
        }
        batches
    }

    /// The circuit to `addr` is closed: what it was asked, or did not have,
    /// is asked again once its region has a circuit, at the same address too.
    pub fn circuit_closed(&mut self, addr: SocketAddr) {
        for slot in self.slots.values_mut().filter(|slot| slot.asked == Some(addr)) {
            slot.closed = true;
        }
    }

    /// The images a circuit did not have whose region is on another circuit
    /// now, or that are forgotten ([`MAX_UNWANTED_MISSING`]), with the region and the generation of their want: the viewer,
    /// which no longer asks for them, is told to ask again.
    pub fn take_reopened(&mut self) -> Vec<(Uuid, u64, u64)> {
        std::mem::take(&mut self.reopened)
    }

    /// Whether no unfinished image holds more than this one: at
    /// [`MAX_HELD_BYTES`] it still grows, so that one finishes and makes room
    /// (images that fill the limit together would all wait for each other).
    fn is_fullest(&self, id: &Uuid) -> bool {
        self.slots
            .iter()
            .max_by_key(|(id, slot)| (slot.held, **id))
            .is_some_and(|(most, _)| most == id)
    }

    /// Bytes held for the unfinished images.
    fn held(&self) -> usize {
        self.slots.values().map(|slot| slot.held).sum()
    }

    /// `ImageData`: packet 0. `None` when it is ignored or the file is not
    /// complete yet.
    pub fn header(&mut self, id: Uuid, region: u64, packets: u16, size: u32, data: Vec<u8>, now: Instant) -> Option<Arrival> {
        let held = self.held();
        let fullest = held + data.len() > MAX_HELD_BYTES && self.is_fullest(&id);
        let slot = self.slots.get_mut(&id)?;
        // (a late answer of the simulator it was asked of before)
        if slot.region != region || slot.missing || slot.done || slot.header {
            return None;
        }
        // receiveImageHeader: empty data, and data that is neither the first
        // packet's 600 bytes nor the whole file (a single-packet image).
        if data.is_empty() || size == 0 || packets == 0 {
            return None;
        }
        if data.len() != FIRST_PACKET_SIZE && data.len() != size as usize {
            return None;
        }
        if size as usize > MAX_IMAGE_BYTES || usize::from(packets) != packet_count(size as usize) {
            return None;
        }
        if held + data.len() > MAX_HELD_BYTES && !fullest {
            return None;
        }
        slot.header = true;
        slot.total = packets;
        slot.size = size;
        slot.parts.insert(0, data);
        let total = packets;
        slot.parts.retain(|&index, bytes| packet_fits(index, total, bytes));
        slot.held = slot.parts.values().map(Vec::len).sum();
        slot.heard = Some(now);
        // insertPacket resets the request timer as the bytes arrive.
        slot.sent_at = Some(now);
        assemble(slot, now)
    }

    /// `ImagePacket`. Stored by index even before the header, so a packet
    /// that overtakes `ImageData` is not thrown away, up to
    /// [`MAX_EARLY_PACKETS`] for all the images. A duplicate is ignored.
    pub fn packet(&mut self, id: Uuid, region: u64, num: u16, data: Vec<u8>, now: Instant) -> Option<Arrival> {
        let (early, held) = (self.early_packets(), self.held());
        let fullest = held + data.len() > MAX_HELD_BYTES && self.is_fullest(&id);
        let slot = self.slots.get_mut(&id)?;
        if slot.region != region || slot.missing || slot.done || data.is_empty() {
            return None;
        }
        if slot.header && !packet_fits(num, slot.total, &data) {
            return None;
        }
        if usize::from(num) >= MAX_PACKETS || data.len() > MAX_IMG_PACKET_SIZE {
            return None;
        }
        if slot.parts.contains_key(&num) {
            return None;
        }
        if (!slot.header && early >= MAX_EARLY_PACKETS) || (held + data.len() > MAX_HELD_BYTES && !fullest) {
            return None;
        }
        slot.held += data.len();
        slot.heard = Some(now);
        slot.parts.insert(num, data);
        slot.sent_at = Some(now);
        assemble(slot, now)
    }

    /// Packets held for images whose header has not arrived.
    fn early_packets(&self) -> usize {
        self.slots.values().filter(|slot| !slot.header).map(|slot| slot.parts.len()).sum()
    }

    /// `ImageNotInDatabase` from `region` (`LLViewerTextureList::
    /// processImageNotInDatabase`, indra/newview/llviewertexturelist.cpp, sets
    /// the image missing). Sticky: there is no retry timer, only a fresh want.
    /// An image we never asked for is ignored, as Firestorm marks
    /// only an image `findImage` knows; so is the answer of a simulator the
    /// image is no longer asked of, and one for an image already complete.
    pub fn not_in_database(&mut self, id: Uuid, region: u64) -> bool {
        let Some(slot) = self.slots.get_mut(&id) else {
            return false;
        };
        if slot.region != region || slot.done || slot.missing {
            return false;
        }
        slot.missing = true;
        slot.seen = true;
        slot.clear_parts();
        true
    }

    /// The circuit the image was last asked of: the answers of any other are
    /// late ones, even from the same region handle.
    pub fn asked(&self, id: &Uuid) -> Option<SocketAddr> {
        self.slots.get(id).and_then(|slot| slot.asked)
    }

    pub fn is_missing(&self, id: &Uuid) -> bool {
        self.slots.get(id).is_some_and(|slot| slot.missing)
    }

    /// The region and request generation of the current want, for replies
    /// emitted to the viewer.
    pub fn request(&self, id: &Uuid) -> Option<(u64, u64)> {
        self.slots.get(id).map(|slot| (slot.region, slot.generation))
    }
}

impl Slot {
    fn new(w: &Want) -> Self {
        Self {
            region: w.region,
            generation: w.generation,
            discard: w.discard,
            priority: w.priority,
            bake: w.bake,
            seen: true,
            missing: false,
            header: false,
            total: 0,
            size: 0,
            last: -1,
            parts: std::collections::HashMap::new(),
            held: 0,
            heard: None,
            done: false,
            sent_discard: None,
            sent_priority: 0.0,
            sent_at: None,
            asked: None,
            closed: false,
            short: 0,
            not_before: None,
        }
    }

    /// What was received of it is given back.
    fn clear_parts(&mut self) {
        self.header = false;
        self.total = 0;
        self.size = 0;
        self.last = -1;
        self.parts = std::collections::HashMap::new();
        self.held = 0;
        self.heard = None;
    }

    /// The cancel of its transfer, when one may be under way.
    fn cancel(&self, image: Uuid) -> Option<Cancel> {
        let to = self.asked.filter(|_| !self.done && !self.missing && !self.closed)?;
        Some(Cancel {
            region: self.region,
            to,
            image,
        })
    }

    /// Forget what another circuit sent of an unfinished transfer.
    fn restart(&mut self) {
        self.asked = None;
        self.closed = false;
        if self.done || self.missing {
            return;
        }
        self.clear_parts();
        self.sent_discard = None;
        self.sent_at = None;
        self.short = 0;
        self.not_before = None;
    }

    /// Not missing, not already complete, and the discard changed, or the
    /// priority moved enough after a second, or ten seconds have passed.
    /// The first request is due because nothing has been sent.
    fn due(&self, now: Instant) -> bool {
        if self.missing || self.done || self.not_before.is_some_and(|t| now < t) {
            return false;
        }
        if self.header && self.total > 0 && self.last >= i32::from(self.total) - 1 {
            return false;
        }
        match (self.sent_discard, self.sent_at) {
            (None, _) => true,
            (Some(sent), Some(at)) => {
                let elapsed = now.saturating_duration_since(at);
                sent != self.discard
                    || ((self.priority - self.sent_priority).abs() > MIN_DELTA_PRIORITY && elapsed >= MIN_REQUEST_TIME)
                    || elapsed >= SIM_LAZY_FLUSH
            }
            (Some(_), None) => true,
        }
    }
}

/// Index 0 is the header. A middle packet is exactly 1000 bytes. The last
/// packet may be short. An index past the header's count does not fit.
fn packet_fits(index: u16, total: u16, data: &[u8]) -> bool {
    if total == 0 || index >= total || data.is_empty() {
        return false;
    }
    let last = total - 1;
    if index > 0 && index < last {
        data.len() == MAX_IMG_PACKET_SIZE
    } else {
        true
    }
}

/// Packets the simulator sends for an image of `size` bytes
/// (`LLImageJ2C` over UDP: 600 bytes, then 1000 each).
fn packet_count(size: usize) -> usize {
    if size <= FIRST_PACKET_SIZE {
        1
    } else {
        1 + (size - FIRST_PACKET_SIZE).div_ceil(MAX_IMG_PACKET_SIZE)
    }
}

fn advance(slot: &mut Slot) {
    if !slot.header || slot.total == 0 {
        return;
    }
    while slot.last + 1 < i32::from(slot.total) && slot.parts.contains_key(&((slot.last + 1) as u16)) {
        slot.last += 1;
    }
}

fn assemble(slot: &mut Slot, now: Instant) -> Option<Arrival> {
    advance(slot);
    if slot.done || !slot.header || slot.total == 0 || slot.last < i32::from(slot.total) - 1 {
        return None;
    }
    let mut bytes = Vec::with_capacity((slot.size as usize).min(MAX_IMAGE_BYTES));
    for index in 0..slot.total {
        bytes.extend_from_slice(slot.parts.get(&index)?);
    }
    if bytes.len() < slot.size as usize {
        // The packets do not add up to the header's size: ask again from the
        // start, later each time, then give up rather than download it again
        // and again.
        slot.clear_parts();
        slot.short = slot.short.saturating_add(1);
        if slot.short > MAX_SHORT_RETRIES {
            slot.missing = true;
            slot.seen = true;
            return Some(Arrival::GaveUp);
        }
        slot.sent_discard = None;
        slot.not_before = Some(now + MIN_REQUEST_TIME * (1u32 << (slot.short - 1)));
        return None;
    }
    bytes.truncate(slot.size as usize);
    slot.clear_parts();
    slot.done = true;
    Some(Arrival::Complete(bytes))
}

fn push_chunks(region: u64, to: SocketAddr, items: Vec<ImageRequest>, out: &mut Vec<Batch>) {
    let mut items = items;
    while !items.is_empty() {
        let end = items.len().min(IMAGES_PER_REQUEST);
        let chunk: Vec<ImageRequest> = items.drain(..end).collect();
        out.push(Batch { region, to, items: chunk });
    }
}

/// `RequestImage` for `items` (at most 50; the caller splits).
pub fn request_message(agent: Uuid, session: Uuid, items: &[ImageRequest]) -> RequestImage {
    let mut message = RequestImage::default();
    message.agent_data.agent_id = agent;
    message.agent_data.session_id = session;
    message.request_image = items
        .iter()
        .map(|item| msgs::request_image::RequestImage {
            image: item.image,
            discard_level: item.discard,
            download_priority: item.priority,
            packet: item.packet,
            type_: item.type_,
        })
        .collect();
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_msg::packet::{build_packet, parse_packet};

    fn sim(n: u8) -> Option<SocketAddr> {
        Some(SocketAddr::from(([127, 0, 0, n], 13000)))
    }

    /// A region that moves to another circuit under the same handle: the
    /// bytes of the first are dropped, and the second is asked at once.
    #[test]
    fn a_new_circuit_of_the_same_region_starts_the_transfer_over() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(1);
        fetch.sync(&[want(1)]);
        let t0 = Instant::now();
        assert_eq!(fetch.take_outbound(t0, |_| sim(1), |_| true).len(), 1);
        assert_eq!(fetch.asked(&id), sim(1));
        let size = (FIRST_PACKET_SIZE + 10) as u32;
        assert_eq!(fetch.header(id, 7, 2, size, vec![1; FIRST_PACKET_SIZE], t0), None);
        let out = fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(2), |_| true);
        assert_eq!((out[0].to, out[0].items[0].packet), (sim(2).unwrap(), 0), "asked from its start");
        // and the first circuit is told to stop
        assert_eq!((out.len(), cancels(&out)), (2, vec![(sim(1).unwrap(), id)]));
        assert_eq!(fetch.asked(&id), sim(2));
        // the last packet alone completes nothing: the header is the new one's
        assert_eq!(fetch.packet(id, 7, 1, vec![2; 10], t0), None);
        let whole = fetch.header(id, 7, 2, size, vec![3; FIRST_PACKET_SIZE], t0);
        let Some(Arrival::Complete(bytes)) = whole else {
            panic!("complete from the second circuit");
        };
        assert_eq!((bytes[0], bytes[FIRST_PACKET_SIZE]), (3, 2));
        // a finished one is not asked again for another handoff
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA * 2, |_| sim(3), |_| true).is_empty());
    }

    fn want(n: u128) -> Want {
        Want {
            region: 7,
            image: Uuid::from_u128(n),
            generation: 0,
            discard: 3,
            priority: 12.5,
            bake: true,
            fresh: false,
        }
    }

    #[test]
    fn requests_leave_in_batches_of_fifty_with_the_bake_type() {
        let mut fetch = Fetch::default();
        let wants: Vec<Want> = (1..=51).map(want).collect();
        fetch.sync(&wants);
        let t0 = Instant::now();
        let batches = fetch.take_outbound(t0, |_| sim(1), |_| true);
        assert_eq!(batches.len(), 2, "{batches:?}");
        assert_eq!(batches[0].items.len(), 50);
        assert_eq!(batches[1].items.len(), 1);
        assert!(batches.iter().all(|batch| batch.region == 7));
        for item in batches.iter().flat_map(|batch| &batch.items) {
            assert_eq!(item.packet, 0);
            assert_eq!(item.type_, TYPE_AVATAR_BAKE);
            assert_eq!(item.discard, 3);
            assert_eq!(item.priority, 12.5);
        }
        let agent = Uuid::from_u128(9);
        let session = Uuid::from_u128(8);
        let message = request_message(agent, session, &batches[0].items);
        assert_eq!(message.agent_data.agent_id, agent);
        assert_eq!(message.agent_data.session_id, session);
        assert_eq!(message.request_image.len(), 50);
        assert_eq!(message.request_image[0].discard_level, 3);
        assert_eq!(message.request_image[0].download_priority, 12.5);
        assert_eq!(message.request_image[0].packet, 0);
        assert_eq!(message.request_image[0].type_, TYPE_AVATAR_BAKE);
        let mut buf = Vec::new();
        build_packet(&message, 1, true, false, &[], &mut buf);
        let back: RequestImage = parse_packet(&buf).unwrap().decode().unwrap();
        assert_eq!(back, message);
        // 10 Hz: nothing else leaves in the same tenth of a second.
        assert!(fetch.take_outbound(t0 + Duration::from_millis(50), |_| sim(1), |_| true).is_empty());
    }

    #[test]
    fn the_most_wanted_bakes_leave_in_the_first_message() {
        let mut fetch = Fetch::default();
        // 51 wants: the one of id 51 ranks first, ids 1 and 2 share the
        // lowest priority, every other one is in between
        let wants: Vec<Want> = (1..=51)
            .map(|n| Want {
                priority: match n {
                    51 => 900.0,
                    1 | 2 => 1.0,
                    _ => 500.0,
                },
                ..want(n)
            })
            .collect();
        fetch.sync(&wants);
        let batches = fetch.take_outbound(Instant::now(), |_| sim(1), |_| true);
        assert_eq!(batches.len(), 2, "{batches:?}");
        assert_eq!(batches[0].items[0].image, Uuid::from_u128(51));
        assert_eq!(batches[0].items[1].image, Uuid::from_u128(3));
        // the lowest two, in id order, are the last: one ends the first
        // message, the other is alone in the second
        assert_eq!(batches[0].items[49].image, Uuid::from_u128(1));
        assert_eq!(batches[1].items.len(), 1);
        assert_eq!(batches[1].items[0].image, Uuid::from_u128(2));
    }

    /// A want for a region with no circuit yet is not spent on a send that
    /// cannot leave: it goes out as soon as the circuit is there, not after
    /// SIM_LAZY_FLUSH; a cancel to such a region is dropped.
    #[test]
    fn a_region_without_a_circuit_keeps_its_requests_due() {
        let mut fetch = Fetch::default();
        fetch.sync(&[want(1)]);
        let t0 = Instant::now();
        assert!(fetch.take_outbound(t0, |_| None, |_| true).is_empty());
        let out = fetch.take_outbound(t0 + REQUEST_DELTA, |region| sim(1).filter(|_| region == 7), |_| true);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].items[0].packet, 0);
        // given up while unreachable: no cancel is sent anywhere
        fetch.sync(&[]);
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA * 2, |_| None, |_| false).is_empty());
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA * 3, |_| sim(1), |_| true).is_empty());
    }

    #[test]
    fn the_next_request_asks_for_the_packet_after_the_header() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(4);
        fetch.sync(&[want(4)]);
        let t0 = Instant::now();
        let first = fetch.take_outbound(t0, |_| sim(1), |_| true);
        assert_eq!(first[0].items[0].packet, 0);
        let header = vec![1u8; FIRST_PACKET_SIZE];
        assert!(fetch.header(id, 7, 2, 610, header, t0).is_none());
        let again = fetch.take_outbound(t0 + SIM_LAZY_FLUSH, |_| sim(1), |_| true);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].items[0].packet, 1);
        assert_eq!(again[0].items[0].type_, TYPE_AVATAR_BAKE);
    }

    #[test]
    fn out_of_order_packets_reassemble_in_index_order() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(5);
        fetch.sync(&[want(5)]);
        let t0 = Instant::now();
        let tail = vec![2u8; 10];
        assert!(fetch.packet(id, 7, 1, tail.clone(), t0).is_none());
        // a duplicate is ignored, not a reason to cancel the transfer
        assert!(fetch.packet(id, 7, 1, vec![9u8; 10], t0).is_none());
        let head = vec![1u8; FIRST_PACKET_SIZE];
        let got = fetch
            .header(id, 7, 2, (FIRST_PACKET_SIZE + tail.len()) as u32, head.clone(), t0)
            .unwrap();
        let mut expect = head;
        expect.extend_from_slice(&tail);
        assert_eq!(got, Arrival::Complete(expect));
    }

    /// A long session meets many bakes no simulator has.
    #[test]
    fn missing_images_nobody_wants_are_not_kept_without_end() {
        let mut fetch = Fetch::default();
        let kept = want(1);
        let mut now = Instant::now();
        let mut most = 0;
        let mut told = std::collections::HashSet::new();
        for n in 2..=3000 {
            fetch.sync(&[kept.clone(), want(n)]);
            now += Duration::from_secs(1);
            fetch.take_outbound(now, |_| sim(1), |_| true);
            fetch.not_in_database(Uuid::from_u128(1), 7);
            assert!(fetch.not_in_database(Uuid::from_u128(n), 7));
            most = most.max(fetch.slots.len());
            for (id, region, generation) in fetch.take_reopened() {
                assert_eq!((region, generation), (7, 0));
                assert!(told.insert(id), "told once");
            }
        }
        assert!(
            (2..=3000).all(|n| told.contains(&Uuid::from_u128(n)) != fetch.is_missing(&Uuid::from_u128(n))),
            "the viewer is told of each one forgotten, and of no other"
        );
        assert!(!told.contains(&Uuid::from_u128(1)));
        assert!(most <= MAX_UNWANTED_MISSING + 3, "{most}");
        assert!(fetch.is_missing(&Uuid::from_u128(1)), "one still wanted stays missing");
    }

    #[test]
    fn image_not_in_database_is_not_asked_again() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(6);
        let w = want(6);
        fetch.sync(std::slice::from_ref(&w));
        let t0 = Instant::now();
        assert_eq!(fetch.take_outbound(t0, |_| sim(1), |_| true).len(), 1);
        assert!(fetch.not_in_database(id, 7));
        assert!(fetch.is_missing(&id));
        assert!(fetch.take_outbound(t0 + Duration::from_secs(600), |_| sim(1), |_| true).is_empty());
        // still missing: the viewer is told again, nothing is asked
        assert_eq!(fetch.sync(std::slice::from_ref(&w)), vec![id]);
        assert!(fetch.take_outbound(t0 + Duration::from_secs(601), |_| sim(1), |_| true).is_empty());
    }

    #[test]
    fn a_dropped_want_is_cancelled_with_discard_level_minus_one() {
        let mut fetch = Fetch::default();
        fetch.sync(&[want(3)]);
        let t0 = Instant::now();
        assert_eq!(fetch.take_outbound(t0, |_| sim(1), |_| true).len(), 1);
        fetch.sync(&[]);
        let cancel = fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(1), |_| true);
        assert_eq!(cancel.len(), 1);
        assert_eq!(
            cancel[0].items,
            vec![ImageRequest {
                image: Uuid::from_u128(3),
                discard: -1,
                priority: 0.0,
                packet: 0,
                type_: TYPE_NORMAL,
            }]
        );
    }

    #[test]
    fn a_simulator_cannot_make_us_hold_unbounded_bytes() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(10);
        fetch.sync(&[want(10)]);
        let t0 = Instant::now();
        // a packet index past the largest image accepted is not kept
        assert!(fetch.packet(id, 7, u16::MAX, vec![0u8; 1000], t0).is_none());
        assert!(fetch.packet(id, 7, 1, vec![0u8; MAX_IMG_PACKET_SIZE + 1], t0).is_none());
        assert!(fetch.slots[&id].parts.is_empty());
        // a size beyond the limit, or a packet count that does not match it
        let head = vec![1u8; FIRST_PACKET_SIZE];
        assert!(fetch.header(id, 7, 2, u32::MAX, head.clone(), t0).is_none());
        assert!(fetch.header(id, 7, 60_000, 610, head.clone(), t0).is_none());
        assert!(!fetch.slots[&id].header);
        // a sane header is still taken
        assert!(fetch.header(id, 7, 2, 610, head, t0).is_none());
        assert!(fetch.slots[&id].header);
    }

    #[test]
    fn packets_short_of_the_header_size_are_asked_again() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(11);
        fetch.sync(&[want(11)]);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        // header says 2600 bytes in 3 packets; the last one comes short
        let head = vec![1u8; FIRST_PACKET_SIZE];
        assert!(fetch.header(id, 7, 3, 2600, head, t0).is_none());
        assert!(fetch.slots[&id].header);
        assert!(fetch.packet(id, 7, 1, vec![2u8; 1000], t0).is_none());
        assert!(fetch.packet(id, 7, 2, vec![4u8; 10], t0).is_none());
        // asked again from the start, but not before a second has passed
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(1), |_| true).is_empty());
        let again = fetch.take_outbound(t0 + MIN_REQUEST_TIME, |_| sim(1), |_| true);
        assert_eq!(again[0].items[0].packet, 0, "{again:?}");
    }

    /// Header, middle packet and a short last packet: 2600 bytes announced,
    /// 1610 sent.
    fn send_short(fetch: &mut Fetch, id: Uuid, now: Instant) -> Option<Arrival> {
        assert!(fetch.header(id, 7, 3, 2600, vec![1u8; FIRST_PACKET_SIZE], now).is_none());
        assert!(fetch.packet(id, 7, 1, vec![2u8; 1000], now).is_none());
        fetch.packet(id, 7, 2, vec![4u8; 10], now)
    }

    #[test]
    fn packets_that_keep_coming_short_are_given_up_with_a_growing_wait() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(16);
        fetch.sync(&[want(16)]);
        let mut now = Instant::now();
        assert_eq!(fetch.take_outbound(now, |_| sim(1), |_| true).len(), 1);
        for wait in [1, 2, 4] {
            assert!(send_short(&mut fetch, id, now).is_none());
            let wait = Duration::from_secs(wait);
            assert!(
                fetch.take_outbound(now + wait - REQUEST_DELTA, |_| sim(1), |_| true).is_empty(),
                "asked again before {wait:?}"
            );
            now += wait;
            assert_eq!(
                fetch.take_outbound(now, |_| sim(1), |_| true).len(),
                1,
                "asked again after {wait:?}"
            );
        }
        assert_eq!(send_short(&mut fetch, id, now), Some(Arrival::GaveUp));
        assert!(fetch.is_missing(&id));
        assert!(fetch.take_outbound(now + SIM_LAZY_FLUSH, |_| sim(1), |_| true).is_empty());
    }

    #[test]
    fn a_missing_image_acquired_afresh_is_asked_again() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(17);
        fetch.sync(&[want(17)]);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        assert!(fetch.not_in_database(id, 7));
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(1), |_| true).is_empty());
        let fresh = Want { fresh: true, ..want(17) };
        assert!(fetch.sync(std::slice::from_ref(&fresh)).is_empty());
        assert!(!fetch.is_missing(&id));
        let out = fetch.take_outbound(t0 + REQUEST_DELTA * 2, |_| sim(1), |_| true);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].items[0].packet, 0);
    }

    #[test]
    fn image_not_in_database_counts_only_from_the_region_asked_and_before_the_end() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(18);
        fetch.sync(&[want(18)]);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        // another simulator does not decide for the one asked
        assert!(!fetch.not_in_database(id, 8));
        assert!(!fetch.is_missing(&id));
        // a finished image stays finished
        assert_eq!(
            fetch.header(id, 7, 1, 300, vec![5u8; 300], t0),
            Some(Arrival::Complete(vec![5u8; 300]))
        );
        assert!(!fetch.not_in_database(id, 7));
        assert!(!fetch.is_missing(&id));
    }

    #[test]
    fn a_want_that_moves_region_is_asked_at_once_and_cancelled_at_the_old_one() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(19);
        fetch.sync(&[want(19)]);
        let t0 = Instant::now();
        assert!(fetch.header(id, 7, 2, 610, vec![1u8; FIRST_PACKET_SIZE], t0).is_none());
        // (each region on its own circuit)
        let circuit = |region: u64| sim(region as u8);
        assert_eq!(fetch.take_outbound(t0, circuit, |_| true).len(), 1);
        let moved = Want { region: 8, ..want(19) };
        fetch.sync(std::slice::from_ref(&moved));
        let out = fetch.take_outbound(t0 + REQUEST_DELTA, circuit, |_| true);
        let by_region: Vec<(u64, i8, u32)> = out
            .iter()
            .flat_map(|batch| batch.items.iter().map(|item| (batch.region, item.discard, item.packet)))
            .collect();
        // the new simulator is asked from packet 0: its bytes may differ
        assert!(by_region.contains(&(8, moved.discard, 0)), "{out:?}");
        assert!(by_region.contains(&(7, -1, 0)), "{out:?}");
        assert_eq!(by_region.len(), 2, "{out:?}");
        // the same region again sends no cancel
        fetch.sync(std::slice::from_ref(&moved));
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA * 2, circuit, |_| true).is_empty());
        // a late answer of the old simulator is not joined to the new one's
        assert!(fetch.packet(id, 7, 1, vec![2u8; 10], t0).is_none());
        assert!(fetch.slots[&id].parts.is_empty() && !fetch.slots[&id].header);
        assert_eq!(
            fetch.header(id, 8, 1, 300, vec![5u8; 300], t0),
            Some(Arrival::Complete(vec![5u8; 300]))
        );
    }

    #[test]
    fn a_completed_transfer_moves_region_and_requests_again() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(20);
        fetch.sync(&[want(20)]);
        let t0 = Instant::now();
        assert_eq!(
            fetch.header(id, 7, 1, 300, vec![5u8; 300], t0),
            Some(Arrival::Complete(vec![5u8; 300]))
        );
        assert!(fetch.slots[&id].done);
        let moved = Want { region: 8, ..want(20) };
        fetch.sync(std::slice::from_ref(&moved));
        assert!(!fetch.slots[&id].done);
        let out = fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(1), |_| true);
        assert!(
            out.iter()
                .any(|batch| { batch.region == 8 && batch.items.iter().any(|item| item.packet == 0) })
        );
    }

    #[test]
    fn packets_before_their_header_are_capped_for_all_images_together() {
        let mut fetch = Fetch::default();
        let wants: Vec<Want> = (100..110).map(want).collect();
        fetch.sync(&wants);
        let t0 = Instant::now();
        let mut kept = 0;
        for w in &wants {
            for num in 1..=100u16 {
                fetch.packet(w.image, 7, num, vec![0u8; MAX_IMG_PACKET_SIZE], t0);
            }
            kept += fetch.slots[&w.image].parts.len();
        }
        assert_eq!(kept, MAX_EARLY_PACKETS);
        assert_eq!(fetch.early_packets(), MAX_EARLY_PACKETS);
        // once a header arrives, that image's packets no longer count
        let first = wants[0].image;
        let held = fetch.slots[&first].parts.len();
        assert!(
            fetch
                .header(first, 7, 200, 600 + 199 * 1000, vec![1u8; FIRST_PACKET_SIZE], t0)
                .is_none()
        );
        assert_eq!(fetch.early_packets(), MAX_EARLY_PACKETS - held);
        assert!(fetch.packet(wants[9].image, 7, 101, vec![0u8; MAX_IMG_PACKET_SIZE], t0).is_none());
        assert_eq!(fetch.early_packets(), MAX_EARLY_PACKETS - held + 1);
    }

    #[test]
    fn an_image_wanted_again_is_not_cancelled_after_its_new_request() {
        let mut fetch = Fetch::default();
        fetch.sync(&[want(12)]);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        fetch.sync(&[]);
        fetch.sync(&[want(12)]);
        let out = fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(1), |_| true);
        let items: Vec<&ImageRequest> = out.iter().flat_map(|batch| &batch.items).collect();
        assert_eq!(items.len(), 1, "{out:?}");
        assert_eq!(items[0].discard, 3);
    }

    #[test]
    fn a_finished_image_is_not_cancelled() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(13);
        fetch.sync(&[want(13)]);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        assert!(fetch.header(id, 7, 1, 300, vec![5u8; 300], t0).is_some());
        fetch.sync(&[]);
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(1), |_| true).is_empty());
    }

    #[test]
    fn image_not_in_database_counts_only_for_an_image_we_asked_for() {
        let mut fetch = Fetch::default();
        assert!(!fetch.not_in_database(Uuid::from_u128(14), 7));
        assert!(fetch.slots.is_empty());
    }

    #[test]
    fn a_missing_bake_is_asked_of_the_avatars_new_region() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(15);
        fetch.sync(&[want(15)]);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        assert!(fetch.not_in_database(id, 7));
        let moved = Want { region: 8, ..want(15) };
        fetch.sync(std::slice::from_ref(&moved));
        assert!(!fetch.is_missing(&id));
        let out = fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(1), |_| true);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].region, 8);
    }

    fn cancels(out: &[Batch]) -> Vec<(SocketAddr, Uuid)> {
        out.iter()
            .flat_map(|batch| {
                batch
                    .items
                    .iter()
                    .filter(|item| item.discard == -1)
                    .map(|item| (batch.to, item.image))
            })
            .collect()
    }

    /// Another circuit has the region now: the first one, still open, is
    /// told to stop, whether the image is still wanted or not; not once it
    /// is gone.
    #[test]
    fn a_cancel_goes_to_the_circuit_that_was_asked() {
        let (first, id) = (sim(1).unwrap(), Uuid::from_u128(1));
        for (wanted, open, expected) in [
            (true, true, vec![(first, id)]),
            (false, true, vec![(first, id)]),
            (false, false, Vec::new()),
        ] {
            let mut fetch = Fetch::default();
            fetch.sync(&[want(1)]);
            let t0 = Instant::now();
            assert_eq!(fetch.take_outbound(t0, |_| sim(1), |_| true).len(), 1);
            if !wanted {
                fetch.sync(&[]);
            }
            let out = fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(2), |_| open);
            assert_eq!(cancels(&out), expected, "{out:?}");
            let asked = out.iter().any(|batch| Some(batch.to) == sim(2) && batch.items[0].discard == 3);
            assert_eq!(asked, wanted, "{out:?}");
        }
    }

    /// What one circuit did not have is asked of the one that takes its
    /// region over: the viewer is told once.
    #[test]
    fn a_missing_image_is_reopened_on_another_circuit() {
        let mut fetch = Fetch::default();
        let id = Uuid::from_u128(1);
        fetch.sync(&[want(1)]);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        assert!(fetch.not_in_database(id, 7));
        // the viewer asks for it no more
        fetch.sync(&[]);
        fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(1), |_| true);
        fetch.take_outbound(t0 + REQUEST_DELTA * 2, |_| None, |_| true);
        assert!(fetch.take_reopened().is_empty(), "the same circuit, or none");
        fetch.take_outbound(t0 + REQUEST_DELTA * 3, |_| sim(2), |_| true);
        assert_eq!(fetch.take_reopened(), vec![(id, 7, 0)]);
        assert!(!fetch.is_missing(&id));
        fetch.sync(&[want(1)]);
        let out = fetch.take_outbound(t0 + REQUEST_DELTA * 4, |_| sim(2), |_| true);
        assert_eq!((out.len(), out[0].items[0].packet), (1, 0));
        assert!(fetch.take_reopened().is_empty());
    }

    /// The same address again after its circuit closed: a new circuit, asked
    /// from the start for what was under way and for what was missing.
    #[test]
    fn a_circuit_opened_again_at_the_same_address_is_asked_afresh() {
        let mut fetch = Fetch::default();
        let (gone, under_way) = (Uuid::from_u128(1), Uuid::from_u128(2));
        fetch.sync(&[want(1), want(2)]);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        assert!(fetch.not_in_database(gone, 7));
        fetch.header(under_way, 7, 3, 2000, vec![1; FIRST_PACKET_SIZE], t0);
        fetch.sync(&[want(2)]);
        fetch.circuit_closed(sim(9).unwrap());
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA, |_| sim(1), |_| true).is_empty());
        assert!(fetch.take_reopened().is_empty(), "another circuit closed");
        fetch.circuit_closed(sim(1).unwrap());
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA * 2, |_| None, |_| false).is_empty());
        let out = fetch.take_outbound(t0 + REQUEST_DELTA * 3, |_| sim(1), |_| true);
        assert_eq!(fetch.take_reopened(), vec![(gone, 7, 0)]);
        assert!(cancels(&out).is_empty(), "{out:?}");
        assert_eq!((out.len(), out[0].items.len(), out[0].items[0].packet), (1, 1, 0));
        // once only
        assert!(fetch.take_outbound(t0 + REQUEST_DELTA * 4, |_| sim(1), |_| true).is_empty());
    }

    /// At the shared limit the fullest image still grows, so one always
    /// finishes and makes room.
    #[test]
    fn at_the_shared_limit_the_fullest_image_still_finishes() {
        let mut fetch = Fetch::default();
        let count = MAX_HELD_BYTES / MAX_IMAGE_BYTES + 2;
        let wants: Vec<Want> = (1..=count as u128).map(want).collect();
        fetch.sync(&wants);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        let packets = packet_count(MAX_IMAGE_BYTES) as u16;
        for w in &wants {
            fetch.header(w.image, 7, packets, MAX_IMAGE_BYTES as u32, vec![1; FIRST_PACKET_SIZE], t0);
        }
        // one packet of each in turn
        let last = MAX_IMAGE_BYTES - FIRST_PACKET_SIZE - (usize::from(packets) - 2) * MAX_IMG_PACKET_SIZE;
        let mut done = 0;
        for num in 1..packets {
            let size = if num == packets - 1 { last } else { MAX_IMG_PACKET_SIZE };
            for w in &wants {
                if fetch.packet(w.image, 7, num, vec![2; size], t0).is_some() {
                    done += 1;
                }
            }
            assert!(fetch.held() <= MAX_HELD_BYTES + MAX_IMAGE_BYTES);
        }
        assert!(done >= 1);
    }

    /// The unfinished images share one limit, and those that receive nothing
    /// more give their bytes back.
    #[test]
    fn unfinished_images_share_a_limit_and_stalled_ones_let_go() {
        let mut fetch = Fetch::default();
        let count = MAX_HELD_BYTES / MAX_IMAGE_BYTES + 2;
        let wants: Vec<Want> = (1..=count as u128).map(want).collect();
        fetch.sync(&wants);
        let t0 = Instant::now();
        fetch.take_outbound(t0, |_| sim(1), |_| true);
        let packets = packet_count(MAX_IMAGE_BYTES) as u16;
        for w in &wants {
            fetch.header(w.image, 7, packets, MAX_IMAGE_BYTES as u32, vec![1; FIRST_PACKET_SIZE], t0);
            // (all but the last packet)
            for num in 1..packets - 1 {
                fetch.packet(w.image, 7, num, vec![2; MAX_IMG_PACKET_SIZE], t0);
            }
        }
        assert!(fetch.held() <= MAX_HELD_BYTES && fetch.held() > MAX_HELD_BYTES - 2 * MAX_IMG_PACKET_SIZE);
        fetch.take_outbound(t0 + STALLED - REQUEST_DELTA, |_| sim(1), |_| true);
        assert!(fetch.held() > 0, "still waiting for the rest");
        let later = t0 + STALLED;
        fetch.take_outbound(later, |_| sim(1), |_| true);
        assert_eq!(fetch.held(), 0);
        // and they start over
        let out = fetch.take_outbound(later + SIM_LAZY_FLUSH, |_| sim(1), |_| true);
        assert!(out[0].items.iter().all(|item| item.packet == 0), "{out:?}");
        let id = wants[count - 1].image;
        assert!(fetch.header(id, 7, 1, 300, vec![5; 300], later).is_some());
    }
}
