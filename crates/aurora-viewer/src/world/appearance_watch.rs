// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llvoavatar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! A look that never came, or came broken (no visual parameters, or no head,
//! upper or lower bake), is asked for again, and our own is baked again.
//!
//! The reference viewers ask again every 2 minutes while another avatar is a
//! cloud (LLVOAvatar::updateRuthTimer, indra/newview/llvoavatar.cpp). Aurora's
//! own: the three earlier asks, the watch over our own look and its repair.
//!
//! Only regions that bake on the server are watched: where the viewer bakes,
//! nothing here was tried.
//!
//! This module only decides what is due; time and the world come from outside.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use aurora_net::AvatarAppearance;
use uuid::Uuid;

use crate::scene::avatar::IMG_DEFAULT_AVATAR;

/// The texture entry slots of the head, upper and lower bakes, which every
/// avatar has, and those of the eyes and the hair.
const BODY_BAKES: [usize; 3] = [8, 9, 10];
const KEPT_BAKES: [usize; 5] = [8, 9, 10, 11, 20];

/// From a look first seen missing to the first ask.
const FIRST_ASK: Duration = Duration::from_secs(15);
/// The pace of the reference viewers, and the one after `SLOW_AFTER` asks.
const PACE: Duration = Duration::from_secs(120);
const SLOW_PACE: Duration = Duration::from_secs(600);
const SLOW_AFTER: u32 = 10;
/// Between two asks for anybody, so that a crowd is not asked for at once.
const SPACING: Duration = Duration::from_secs(2);
/// A resident not seen for this long starts over.
const FORGET: Duration = Duration::from_secs(600);
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// Our own look: from a broken one to the ask, from silence to the ask, and
/// from the ask to the repair.
const OWN_BROKEN: Duration = Duration::from_secs(3);
const OWN_SILENT: Duration = Duration::from_secs(30);
const OWN_ANSWER: Duration = Duration::from_secs(8);
/// Repairs within an hour, and the wait after the first and the second.
const REPAIRS: usize = 3;
const REPAIR_GAPS: [Duration; 2] = [Duration::from_secs(30), Duration::from_secs(120)];
const HOUR: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// "avatartexturesrequest": the simulator sends the appearance again.
    Ask(Uuid),
    /// A new server bake of our own outfit.
    RepairOwn,
}

/// What may be done now.
#[derive(Debug, Clone, Copy, Default)]
pub struct Gate {
    /// In a region that bakes, not under way to another.
    pub ask: bool,
    /// And the outfit is at rest and the region can step its version.
    pub repair: bool,
    /// A version step waits for its answer, a rebake of the user's too.
    pub stepping: bool,
}

struct Other {
    since: Instant,
    seen: Instant,
    next: Instant,
    asked: u32,
}

#[derive(Default)]
struct Own {
    healthy: bool,
    /// When the next ask or repair is due.
    due: Option<Instant>,
    asked: bool,
    repairing: bool,
    repairs: Vec<Instant>,
}

#[derive(Default)]
pub struct AppearanceWatch {
    others: HashMap<Uuid, Other>,
    /// Residents whose last appearance came broken, whatever we still draw.
    broken: HashSet<Uuid>,
    own: Own,
    last_ask: Option<Instant>,
    next_look: Option<Instant>,
    dropped: HashMap<Uuid, (u32, Option<AvatarAppearance>)>,
}

fn defined(texture: Uuid) -> bool {
    !texture.is_nil() && texture != IMG_DEFAULT_AVATAR && texture != aurora_prim::te::IMG_DEFAULT
}

/// Visual parameters, and the three body bakes when it names textures.
pub fn healthy(a: &AvatarAppearance) -> bool {
    a.visual_params.len() > 1
        && a.texture_entry.as_ref().is_none_or(|te| {
            BODY_BAKES
                .iter()
                .all(|slot| te.faces.get(*slot).is_some_and(|f| defined(f.texture)))
        })
}

/// No textures at all, or unreadable ones: those held stay, and the look is
/// judged with them.
pub fn keep_textures(new: &mut AvatarAppearance, old: &AvatarAppearance) {
    if new.texture_entry.is_none() {
        new.texture_entry.clone_from(&old.texture_entry);
    }
}

/// A bake the new appearance leaves undefined stays the one before
/// (LLVOAvatar::applyParsedAppearanceMessage, indra/newview/llvoavatar.cpp:
/// the skirt, left arm, left leg and aux channels may go away).
pub fn keep_bakes(new: &mut AvatarAppearance, old: &AvatarAppearance) {
    let (Some(new), Some(old)) = (new.texture_entry.as_mut(), old.texture_entry.as_ref()) else {
        return;
    };
    for slot in KEPT_BAKES {
        let Some(before) = old.faces.get(slot).map(|f| f.texture).filter(|t| defined(*t)) else {
            continue;
        };
        if new.faces.get(slot).is_some_and(|f| !defined(f.texture)) {
            std::sync::Arc::make_mut(new).faces[slot].texture = before;
        }
    }
}

impl AppearanceWatch {
    /// An appearance of `id` came, applied or not.
    pub fn came(&mut self, id: Uuid, own: bool, a: &AvatarAppearance, now: Instant) {
        let good = healthy(a);
        if !good {
            log::info!(
                "appearance: {id} came broken (params {}, COF version {}, {} worn objects listed)",
                a.visual_params.len(),
                a.cof_version,
                a.attachments.len()
            );
        }
        if own {
            if good {
                if self.own.repairing {
                    log::info!("appearance: own look healthy again");
                }
                let repairs = std::mem::take(&mut self.own.repairs);
                self.own = Own {
                    healthy: true,
                    repairs,
                    ..Own::default()
                };
            } else {
                // a broken answer to a repair never shortens its wait
                let soon = now + OWN_BROKEN;
                self.own.due = Some(match self.own.due {
                    Some(due) if !self.own.healthy && !self.own.repairs.is_empty() => due,
                    Some(due) if !self.own.healthy => due.min(soon),
                    _ => soon,
                });
                self.own.healthy = false;
            }
        } else if !good {
            self.broken.insert(id);
        } else {
            self.broken.remove(&id);
            if let Some(other) = self.others.remove(&id)
                && other.asked > 0
            {
                log::info!(
                    "appearance: {id} healthy after {} ask(s), {} s after it was missed",
                    other.asked,
                    now.saturating_duration_since(other.since).as_secs()
                );
            }
        }
    }

    /// Another resident's last appearance came broken: an older one we hold
    /// does not make up for it.
    pub fn came_broken(&self, id: &Uuid) -> bool {
        self.broken.contains(id)
    }

    /// The new region starts counting again; what is known of our own look
    /// stays.
    pub fn region_changed(&mut self) {
        // (`broken` stays: it is about the looks held, which stay too)
        self.others.clear();
        let repairs = std::mem::take(&mut self.own.repairs);
        // (the wait after a repair goes on in the new region)
        let due = self.own.due.filter(|_| !repairs.is_empty());
        self.own = Own {
            healthy: self.own.healthy,
            repairs,
            due,
            ..Own::default()
        };
    }

    /// Our own look is being baked again: its answer is taken whatever its
    /// version.
    pub fn repairing(&self) -> bool {
        self.own.repairing
    }

    /// Whether the last appearance of our own avatar came whole.
    pub fn own_healthy(&self) -> bool {
        self.own.healthy
    }

    /// Whether it is time to look again (once a second is enough).
    pub fn wants_look(&mut self, now: Instant) -> bool {
        if self.next_look.is_some_and(|at| now < at) {
            return false;
        }
        self.next_look = Some(now + LOOK_EVERY);
        true
    }

    /// What is due. `missing`: the other residents around without a healthy
    /// look, each with its distance from us (m).
    pub fn tick(&mut self, now: Instant, own_id: Uuid, gate: Gate, missing: &[(Uuid, f32)]) -> Vec<Step> {
        let mut steps = Vec::new();
        if !gate.ask {
            return steps;
        }
        self.tick_own(now, own_id, gate, &mut steps);
        for (id, _) in missing {
            self.others
                .entry(*id)
                .or_insert(Other {
                    since: now,
                    seen: now,
                    next: now + FIRST_ASK,
                    asked: 0,
                })
                .seen = now;
        }
        self.others.retain(|_, o| now.saturating_duration_since(o.seen) < FORGET);
        if self.last_ask.is_some_and(|at| now.saturating_duration_since(at) < SPACING) {
            return steps;
        }
        let nearest = missing
            .iter()
            .filter(|(id, _)| self.others.get(id).is_some_and(|o| now >= o.next))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((id, _)) = nearest
            && let Some(other) = self.others.get_mut(id)
        {
            other.asked += 1;
            // 15, 45 and 105 s after it was missed, then the viewers' pace
            other.next = now
                + match other.asked {
                    1 => PACE / 4,
                    2 => PACE / 2,
                    n if n < SLOW_AFTER => PACE,
                    _ => SLOW_PACE,
                };
            self.last_ask = Some(now);
            log::info!(
                "appearance: asking again for {id} (ask {}, missed for {} s)",
                other.asked,
                now.saturating_duration_since(other.since).as_secs()
            );
            steps.push(Step::Ask(*id));
        }
        steps
    }

    fn tick_own(&mut self, now: Instant, own_id: Uuid, gate: Gate, steps: &mut Vec<Step>) {
        let own = &mut self.own;
        if own.healthy {
            return;
        }
        let Some(due) = own.due else {
            own.due = Some(now + OWN_SILENT);
            return;
        };
        // its bake request follows the step: give that one time to answer
        if gate.stepping {
            own.due = Some(due.max(now + OWN_ANSWER));
            return;
        }
        if now < due {
            return;
        }
        if !own.asked {
            own.asked = true;
            own.due = Some(now + OWN_ANSWER);
            log::info!("appearance: asking again for our own look");
            steps.push(Step::Ask(own_id));
            return;
        }
        if !gate.repair {
            return;
        }
        own.repairs.retain(|at| now.saturating_duration_since(*at) < HOUR);
        if own.repairs.len() >= REPAIRS {
            // the next try once the first of them is an hour old
            own.due = own.repairs.first().map(|at| *at + HOUR);
            own.repairing = false;
            log::warn!("appearance: our own look is still broken after {REPAIRS} repairs, waiting");
            return;
        }
        own.due = Some(now + REPAIR_GAPS[own.repairs.len().min(REPAIR_GAPS.len() - 1)]);
        own.repairs.push(now);
        own.repairing = true;
        own.asked = false;
        log::info!("appearance: repairing our own look (attempt {})", own.repairs.len());
        steps.push(Step::RepairOwn);
    }

    /// `AURORA_DEBUG_DROP_APPEARANCE=<n>` takes the parameters
    /// out of the first n appearances of every avatar, to try the watch.
    /// Returns whether it took them out of this one.
    pub fn debug_drop(&mut self, a: &mut AvatarAppearance) -> bool {
        static DROPS: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
            std::env::var("AURORA_DEBUG_DROP_APPEARANCE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        });
        self.drop_first(*DROPS, a)
    }

    pub fn drop_first(&mut self, drops: u32, a: &mut AvatarAppearance) -> bool {
        if drops == 0 {
            return false;
        }
        let entry = self.dropped.entry(a.avatar_id).or_default();
        if entry.0 >= drops {
            return false;
        }
        entry.0 += 1;
        entry.1 = Some(a.clone());
        a.visual_params.clear();
        log::warn!("debug: dropped appearance {} of {}", entry.0, a.avatar_id);
        true
    }

    /// Whether the switch took an appearance of `id`: until one is applied,
    /// the bakes its object update carries are held back with it, as for a
    /// resident whose bakes came nowhere.
    pub fn debug_took(&self, id: &Uuid) -> bool {
        self.dropped.contains_key(id)
    }

    /// The appearance the switch kept back, for the demo to answer an ask.
    pub fn take_dropped(&mut self, id: &Uuid) -> Option<AvatarAppearance> {
        self.dropped.get_mut(id).and_then(|entry| entry.1.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const ME: Uuid = Uuid::from_u128(1);
    const THEM: Uuid = Uuid::from_u128(2);
    const OPEN: Gate = Gate {
        ask: true,
        repair: true,
        stepping: false,
    };

    fn look(params: usize, bake: Uuid) -> AvatarAppearance {
        let mut te = aurora_prim::TextureEntry::default();
        te.faces.resize(45, Default::default());
        for face in &mut te.faces {
            face.texture = bake;
        }
        AvatarAppearance {
            avatar_id: THEM,
            texture_entry: Some(Arc::new(te)),
            visual_params: vec![0; params],
            cof_version: 5,
            appearance_version: 1,
            hover_height: 0.0,
            attachments: Vec::new(),
        }
    }

    /// The seconds at which `tick` gave a step, over `secs` seconds.
    fn run(watch: &mut AppearanceWatch, t0: Instant, secs: u64, gate: Gate, missing: &[(Uuid, f32)]) -> Vec<(u64, Step)> {
        (0..=secs)
            .flat_map(|s| {
                watch
                    .tick(t0 + Duration::from_secs(s), ME, gate, missing)
                    .into_iter()
                    .map(move |step| (s, step))
            })
            .collect()
    }

    fn own_is_healthy() -> AppearanceWatch {
        let mut watch = AppearanceWatch::default();
        watch.came(ME, true, &look(200, Uuid::from_u128(9)), Instant::now());
        watch
    }

    #[test]
    fn a_missing_look_is_asked_for_at_the_schedule() {
        let mut watch = own_is_healthy();
        let asks = run(&mut watch, Instant::now(), 360, OPEN, &[(THEM, 3.0)]);
        let at: Vec<u64> = asks.iter().map(|a| a.0).collect();
        assert_eq!(at, [15, 45, 105, 225, 345]);
    }

    #[test]
    fn a_healthy_look_ends_the_asks() {
        let mut watch = own_is_healthy();
        let t0 = Instant::now();
        assert_eq!(run(&mut watch, t0, 20, OPEN, &[(THEM, 3.0)]).len(), 1);
        watch.came(THEM, false, &look(200, Uuid::from_u128(9)), t0 + Duration::from_secs(21));
        assert!(watch.others.is_empty());
    }

    #[test]
    fn a_crowd_is_asked_for_one_at_a_time_nearest_first() {
        let mut watch = own_is_healthy();
        let far = Uuid::from_u128(3);
        let asks = run(&mut watch, Instant::now(), 18, OPEN, &[(far, 30.0), (THEM, 3.0)]);
        assert_eq!(asks, [(15, Step::Ask(THEM)), (17, Step::Ask(far))]);
    }

    #[test]
    fn our_broken_look_is_asked_for_then_baked_at_most_three_times() {
        let mut watch = AppearanceWatch::default();
        let t0 = Instant::now();
        watch.came(ME, true, &look(0, Uuid::from_u128(9)), t0);
        let steps = run(&mut watch, t0, 1000, OPEN, &[]);
        assert_eq!(&steps[..2], [(3, Step::Ask(ME)), (11, Step::RepairOwn)]);
        assert_eq!(steps.iter().filter(|s| s.1 == Step::RepairOwn).count(), 3);
        assert!(!watch.repairing(), "given up for now");
        let later = run(&mut watch, t0 + HOUR, 20, OPEN, &[]);
        assert!(later.iter().any(|s| s.1 == Step::RepairOwn), "again an hour later");
        assert!(watch.repairing());
        watch.came(ME, true, &look(200, Uuid::from_u128(9)), t0);
        assert!(!watch.repairing());
    }

    #[test]
    fn a_broken_answer_to_a_repair_does_not_bring_the_next_one_forward() {
        let mut watch = AppearanceWatch::default();
        let t0 = Instant::now();
        watch.came(ME, true, &look(0, Uuid::from_u128(9)), t0);
        assert_eq!(run(&mut watch, t0, 11, OPEN, &[]).len(), 2);
        watch.came(ME, true, &look(0, Uuid::from_u128(9)), t0 + Duration::from_secs(12));
        assert!(watch.tick(t0 + Duration::from_secs(20), ME, OPEN, &[]).is_empty());
        assert_eq!(watch.tick(t0 + Duration::from_secs(41), ME, OPEN, &[]), [Step::Ask(ME)]);
    }

    #[test]
    fn a_rebake_under_way_puts_the_repair_off() {
        let mut watch = AppearanceWatch::default();
        let t0 = Instant::now();
        watch.came(ME, true, &look(0, Uuid::from_u128(9)), t0);
        assert_eq!(run(&mut watch, t0, 4, OPEN, &[]).len(), 1, "asked");
        let stepping = Gate {
            repair: false,
            stepping: true,
            ..OPEN
        };
        assert!(watch.tick(t0 + Duration::from_secs(10), ME, stepping, &[]).is_empty());
        assert!(watch.tick(t0 + Duration::from_secs(12), ME, OPEN, &[]).is_empty());
        assert_eq!(watch.tick(t0 + Duration::from_secs(19), ME, OPEN, &[]), [Step::RepairOwn]);
    }

    #[test]
    fn silence_alone_is_asked_about_after_half_a_minute() {
        let mut watch = AppearanceWatch::default();
        let steps = run(&mut watch, Instant::now(), 39, OPEN, &[]);
        assert_eq!(steps, [(30, Step::Ask(ME)), (38, Step::RepairOwn)]);
    }

    #[test]
    fn nothing_is_baked_while_the_outfit_is_busy_and_nothing_asked_in_transit() {
        let mut watch = AppearanceWatch::default();
        let busy = Gate {
            ask: true,
            repair: false,
            stepping: false,
        };
        let steps = run(&mut watch, Instant::now(), 100, busy, &[]);
        assert_eq!(steps, [(30, Step::Ask(ME))]);
        assert!(run(&mut watch, Instant::now(), 100, Gate::default(), &[(THEM, 1.0)]).is_empty());
    }

    #[test]
    fn health_needs_parameters_and_the_body_bakes() {
        assert!(healthy(&look(200, Uuid::from_u128(9))));
        assert!(!healthy(&look(1, Uuid::from_u128(9))));
        assert!(!healthy(&look(200, Uuid::nil())));
        assert!(!healthy(&look(200, IMG_DEFAULT_AVATAR)));
    }

    #[test]
    fn a_broken_look_after_a_healthy_one_is_remembered_until_a_healthy_one() {
        let mut watch = own_is_healthy();
        let now = Instant::now();
        watch.came(THEM, false, &look(200, Uuid::from_u128(9)), now);
        assert!(!watch.came_broken(&THEM));
        watch.came(THEM, false, &look(0, Uuid::from_u128(9)), now);
        assert!(watch.came_broken(&THEM));
        watch.region_changed();
        assert!(watch.came_broken(&THEM), "the old look is still the one held");
        watch.came(THEM, false, &look(200, Uuid::from_u128(9)), now);
        assert!(!watch.came_broken(&THEM));
    }

    #[test]
    fn a_look_without_textures_keeps_those_before() {
        let old = look(200, Uuid::from_u128(9));
        let mut new = look(200, Uuid::nil());
        new.texture_entry = None;
        keep_textures(&mut new, &old);
        assert_eq!(new.texture_entry.expect("textures").faces[8].texture, Uuid::from_u128(9));
    }

    #[test]
    fn an_undefined_bake_keeps_the_one_before_except_the_skirt() {
        let old = look(200, Uuid::from_u128(9));
        let mut new = look(200, Uuid::nil());
        keep_bakes(&mut new, &old);
        let faces = &new.texture_entry.as_ref().expect("textures").faces;
        assert_eq!(faces[8].texture, Uuid::from_u128(9));
        assert_eq!(faces[19].texture, Uuid::nil(), "the skirt may go");
    }
}
