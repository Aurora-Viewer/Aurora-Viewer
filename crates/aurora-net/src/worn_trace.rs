//! What the regions sent of the objects the avatars wear (issue #1858):
//! avatars that stay in their system body, the region having listed what
//! they wear. The viewer only knows what is in its scene; this says whether
//! an object never came in any packet, came and could not be read, or came
//! and was killed, so that a missing one can be told from a lost one.
//! Diagnostic only, off unless `AURORA_WORN_TRACE=1`: nothing is recorded
//! and nothing is asked for differently.

use crate::objects::ObjectUpdate;
use crate::{AgentControls, RegionHandle};
use glam::Vec3;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Objects followed at most: a forgotten one would read as never received.
const MAX_FOLLOWED: usize = 100_000;
/// An object asked for (RequestMultipleObjects) is expected within this.
pub const ANSWER: Duration = Duration::from_secs(5);

/// The variable is set (read once).
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_WORN_TRACE").as_deref() == Ok("1"))
}

/// The message an object came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Full,
    Compressed,
    /// Announced by the region, read from the object cache.
    Cached,
}

/// What came of one worn object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Receipt {
    pub region: RegionHandle,
    pub local_id: u32,
    /// Local id of what it hung from (0 when it could not be read).
    pub parent_id: u32,
    /// The last message read, and how many were.
    pub form: Form,
    pub read: u32,
    pub first: Instant,
    pub last: Instant,
    /// Messages that could not be read.
    pub unread: u32,
    /// The last KillObject of its local id, if any came since.
    pub killed: Option<Instant>,
}

#[derive(Debug, Default)]
struct Region {
    /// Local ids of everything that came, worn or not.
    known: HashSet<u32>,
    /// Asked for after a cache miss, since when, not come yet.
    asked: HashMap<u32, Instant>,
    /// Moves (terse updates) of objects that never came.
    moves_unknown: HashSet<u32>,
    worn: HashMap<u32, Uuid>,
}

/// One region's counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub known: usize,
    /// Asked for more than [`ANSWER`] ago and never received.
    pub unanswered: usize,
    pub moves_unknown: usize,
}

/// What the last AgentUpdate said of the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraSent {
    pub center: Vec3,
    pub at: Vec3,
    pub far: f32,
    pub when: Instant,
}

#[derive(Debug, Default)]
pub struct WornTrace {
    regions: HashMap<RegionHandle, Region>,
    receipts: HashMap<Uuid, Receipt>,
    camera: Option<CameraSent>,
    /// Too many objects: some are not followed.
    pub full: bool,
}

impl WornTrace {
    /// Objects read from a message.
    pub fn read(&mut self, region: RegionHandle, form: Form, objects: &[ObjectUpdate], now: Instant) {
        let full = self.receipts.len() >= MAX_FOLLOWED;
        let r = self.regions.entry(region).or_default();
        for o in objects {
            r.known.insert(o.local_id);
            r.asked.remove(&o.local_id);
            r.moves_unknown.remove(&o.local_id);
            // (an attachment point, under something)
            if o.state == 0 || o.parent_id == 0 || o.is_avatar() {
                continue;
            }
            if full && !self.receipts.contains_key(&o.full_id) {
                self.full = true;
                continue;
            }
            r.worn.insert(o.local_id, o.full_id);
            let receipt = self.receipts.entry(o.full_id).or_insert(Receipt {
                region,
                local_id: o.local_id,
                parent_id: o.parent_id,
                form,
                read: 0,
                first: now,
                last: now,
                unread: 0,
                killed: None,
            });
            receipt.region = region;
            receipt.local_id = o.local_id;
            receipt.parent_id = o.parent_id;
            receipt.form = form;
            receipt.read += 1;
            receipt.last = now;
            receipt.killed = None;
        }
    }

    /// An object that came and could not be read.
    pub fn unread(&mut self, region: RegionHandle, form: Form, id: Uuid, local_id: u32, now: Instant) {
        let receipt = self.receipts.entry(id).or_insert(Receipt {
            region,
            local_id,
            parent_id: 0,
            form,
            read: 0,
            first: now,
            last: now,
            unread: 0,
            killed: None,
        });
        receipt.unread += 1;
    }

    /// Cache misses asked of the region.
    pub fn asked(&mut self, region: RegionHandle, local_ids: impl IntoIterator<Item = u32>, now: Instant) {
        let r = self.regions.entry(region).or_default();
        for id in local_ids {
            r.asked.entry(id).or_insert(now);
        }
    }

    pub fn moved(&mut self, region: RegionHandle, local_ids: impl IntoIterator<Item = u32>) {
        let r = self.regions.entry(region).or_default();
        for id in local_ids {
            if !r.known.contains(&id) {
                r.moves_unknown.insert(id);
            }
        }
    }

    pub fn killed(&mut self, region: RegionHandle, local_ids: impl IntoIterator<Item = u32>, now: Instant) {
        let r = self.regions.entry(region).or_default();
        for id in local_ids {
            r.known.remove(&id);
            r.asked.remove(&id);
            r.moves_unknown.remove(&id);
            if let Some(uuid) = r.worn.remove(&id)
                && let Some(receipt) = self.receipts.get_mut(&uuid)
                && (receipt.region, receipt.local_id) == (region, id)
            {
                receipt.killed = Some(now);
            }
        }
    }

    pub fn camera(&mut self, c: &AgentControls, far: f32, now: Instant) {
        self.camera = Some(CameraSent {
            center: c.camera_center,
            at: c.camera_at,
            far,
            when: now,
        });
    }

    pub fn camera_sent(&self) -> Option<CameraSent> {
        self.camera
    }

    /// The region's circuit closed: it sends everything again next time.
    pub fn region_gone(&mut self, region: RegionHandle) {
        self.regions.remove(&region);
        self.receipts.retain(|_, r| r.region != region);
    }

    pub fn receipt(&self, id: &Uuid) -> Option<Receipt> {
        self.receipts.get(id).copied()
    }

    pub fn counts(&self, region: RegionHandle, now: Instant) -> Counts {
        self.regions.get(&region).map_or(Counts::default(), |r| Counts {
            known: r.known.len(),
            unanswered: r.asked.values().filter(|t| now.saturating_duration_since(**t) >= ANSWER).count(),
            moves_unknown: r.moves_unknown.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worn(id: u128, local_id: u32) -> ObjectUpdate {
        ObjectUpdate {
            local_id,
            full_id: Uuid::from_u128(id),
            parent_id: 10,
            pcode: 9,
            state: 0x20,
            crc: 0,
            material: 0,
            click_action: 0,
            scale: Vec3::ONE,
            position: Vec3::ZERO,
            rotation: glam::Quat::IDENTITY,
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            update_flags: 0,
            owner_id: Uuid::nil(),
            volume: Default::default(),
            texture_entry: None,
            extra: Default::default(),
            name_values: String::new(),
            text: String::new(),
            text_color: [0; 4],
            media_url: String::new(),
            tree_species: None,
            texture_anim: None,
            foot_plane: None,
            particles: Default::default(),
            sound: Default::default(),
        }
    }

    #[test]
    fn a_worn_object_is_followed_from_its_message_to_its_kill() {
        let (mut t, now) = (WornTrace::default(), Instant::now());
        let id = Uuid::from_u128(7);
        assert_eq!(t.receipt(&id), None, "never received");
        t.read(1, Form::Compressed, &[worn(7, 20)], now);
        let r = t.receipt(&id).expect("received");
        assert_eq!((r.form, r.read, r.parent_id, r.killed), (Form::Compressed, 1, 10, None));
        t.killed(1, [20], now);
        assert_eq!(t.receipt(&id).expect("received").killed, Some(now));
        t.read(1, Form::Full, &[worn(7, 21)], now);
        // the kill of the local id it no longer has
        t.killed(1, [20], now);
        let r = t.receipt(&id).expect("received");
        assert_eq!((r.killed, r.read, r.local_id), (None, 2, 21));
        t.region_gone(1);
        assert_eq!(t.receipt(&id), None);
    }

    #[test]
    fn what_hangs_from_nothing_or_on_no_point_is_not_followed() {
        let (mut t, now) = (WornTrace::default(), Instant::now());
        let (mut rezzed, mut child) = (worn(7, 20), worn(8, 21));
        rezzed.parent_id = 0;
        child.state = 0;
        t.read(1, Form::Full, &[rezzed, child], now);
        assert_eq!((t.receipt(&Uuid::from_u128(7)), t.receipt(&Uuid::from_u128(8))), (None, None));
        assert_eq!(t.counts(1, now).known, 2);
    }

    #[test]
    fn requests_without_an_answer_and_moves_of_the_unknown_are_counted() {
        let (mut t, now) = (WornTrace::default(), Instant::now());
        t.asked(1, [20, 21], now);
        t.moved(1, [22, 23]);
        assert_eq!(t.counts(1, now).unanswered, 0, "still time to answer");
        t.read(1, Form::Full, &[worn(7, 20), worn(8, 22)], now);
        let c = t.counts(1, now + ANSWER);
        assert_eq!((c.unanswered, c.moves_unknown, c.known), (1, 1, 2));
        t.unread(1, Form::Compressed, Uuid::from_u128(9), 24, now);
        let r = t.receipt(&Uuid::from_u128(9)).expect("came");
        assert_eq!((r.read, r.unread), (0, 1));
    }
}
