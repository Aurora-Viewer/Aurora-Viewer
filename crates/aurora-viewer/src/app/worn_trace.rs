//! AURORA_WORN_TRACE=1: where what the avatars wear is lost (issue #1858).
//!
//! Every [`LOOK`], each avatar whose listed worn objects are not all in the
//! scene is timed; the log says, every [`REPORT`] while some are incomplete,
//! how many objects never came in a packet, came and could not be read, came
//! and were killed, or came and were lost by the viewer, and how the
//! incomplete avatars stand to the camera (in view or not, beyond the draw
//! distance or not). One more line per avatar once it is complete, with how
//! long it took. J2 writes the same at once. Nothing is asked of the region.
use super::worn_complete::Around;
use super::*;
use crate::world::worn_listed::Fate;
use aurora_net::worn_trace;
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

const LOOK: Duration = Duration::from_secs(1);
const REPORT: Duration = Duration::from_secs(15);
/// An avatar incomplete for less than this is still arriving.
const LATE: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct WornTraceLog {
    looked: Option<Instant>,
    reported: Option<Instant>,
    /// Around avatars: since when, what they missed then.
    since: HashMap<uuid::Uuid, (Instant, usize)>,
    /// Those the region listed nothing for, since when.
    empty: HashMap<uuid::Uuid, Instant>,
}

/// Whether `pos` is in the camera's view.
fn in_view(cam: &crate::build::geom::Cam, pos: glam::Vec3) -> bool {
    let to = pos - cam.eye;
    let distance = to.length();
    let aspect = cam.width / cam.height.max(1.0);
    let half = ((cam.fov_y * 0.5).tan() * (1.0 + aspect * aspect).sqrt()).atan();
    distance.is_finite() && to.dot(cam.at.normalize_or_zero()) >= distance * half.min(1.5).cos()
}

impl App {
    /// Of the avatars around, those that miss something; and the number
    /// of those whose list came.
    fn incomplete_avatars(&self, now: Instant) -> (usize, Vec<Around>) {
        let mut around = self.avatars_around(now);
        let listed = around.iter().filter(|a| a.listed > 0).count();
        around.retain(|a| !a.missing.is_empty());
        (listed, around)
    }

    /// AURORA_DEMO_WORN_TRACE=1: Violet Wolf's list names its two objects
    /// and four that are missing, one per way of being lost
    /// (docs/TESTING.md).
    fn demo_worn_trace(&mut self) {
        if !self.demo || self.frame_count != 300 || std::env::var_os("AURORA_DEMO_WORN_TRACE").is_none() {
            return;
        }
        let Some(NetEvent::Appearance(mut look)) = crate::demo::classic_events(&self.world.avatar_lib.shape_params).into_iter().nth(1)
        else {
            return;
        };
        let wolf = crate::demo::wolf_attachments(false);
        look.attachments = wolf.iter().map(|o| (o.full_id, o.state.rotate_left(4))).collect();
        let missing: Vec<aurora_net::objects::ObjectUpdate> = (0u32..4)
            .filter_map(|n| {
                let mut o = wolf.first()?.clone();
                o.full_id = uuid::Uuid::from_u128(0xD0D0_7AACE + u128::from(n));
                o.local_id = 9500 + n;
                Some(o)
            })
            .collect();
        look.attachments.extend(missing.iter().map(|o| (o.full_id, 5)));
        let region = self.world.main_region.unwrap_or_default();
        let now = Instant::now();
        {
            use worn_trace::Form;
            let mut trace = self.net.stats.worn.lock();
            // (the first one never comes)
            if let [_, unread, killed, lost] = missing.as_slice() {
                trace.unread(region, Form::Compressed, unread.full_id, unread.local_id, now);
                trace.read(region, Form::Compressed, &[killed.clone(), lost.clone()], now);
                trace.killed(region, [killed.local_id], now);
            }
        }
        log::info!("demo worn trace: four of Violet Wolf's objects are missing");
        let _ = self.world.apply(NetEvent::Appearance(look));
    }

    pub(super) fn worn_trace_frame(&mut self) {
        if !worn_trace::enabled() {
            return;
        }
        self.demo_worn_trace();
        let covered = matches!(self.screen, Screen::Loading { .. }) || self.tp_overlay.as_ref().is_some_and(|o| o.end.is_none());
        if !self.in_world() || covered {
            self.worn_trace = Default::default();
            return;
        }
        let now = Instant::now();
        if self.worn_trace.looked.is_some_and(|t| now.saturating_duration_since(t) < LOOK) {
            return;
        }
        self.worn_trace.looked = Some(now);
        let around = self.avatars_around(now);
        // (a list that comes after an empty one: the avatar showed undressed)
        for a in &around {
            if a.listed == 0 {
                self.worn_trace.empty.entry(a.id).or_insert(now);
            } else if let Some(t) = self.worn_trace.empty.remove(&a.id) {
                log::info!(
                    "worn trace: avatar {} listed with nothing, then with {} objects {:.0} s later, {} missing",
                    a.id,
                    a.listed,
                    now.saturating_duration_since(t).as_secs_f32(),
                    a.missing.len()
                );
            }
        }
        self.worn_trace.empty.retain(|id, _| around.iter().any(|a| a.id == *id));
        let incomplete: Vec<Around> = around.into_iter().filter(|a| !a.missing.is_empty()).collect();
        let cost = now.elapsed();
        let here: HashMap<uuid::Uuid, usize> = incomplete.iter().map(|a| (a.id, a.missing.len())).collect();
        self.worn_trace.since.retain(|id, (since, missed)| {
            if here.contains_key(id) {
                return true;
            }
            let waited = now.saturating_duration_since(*since);
            if waited >= LATE {
                let gone = self.world.objects.index_of_uuid(id).is_none();
                log::info!(
                    "worn trace: avatar {id} {} after {:.0} s, {missed} objects were missing at first",
                    if gone { "left incomplete" } else { "complete" },
                    waited.as_secs_f32()
                );
            }
            false
        });
        for (id, missing) in here {
            self.worn_trace.since.entry(id).or_insert((now, missing));
        }
        let late = self
            .worn_trace
            .since
            .values()
            .any(|(since, _)| now.saturating_duration_since(*since) >= LATE);
        if late && self.worn_trace.reported.is_none_or(|t| now.saturating_duration_since(t) >= REPORT) {
            self.worn_trace.reported = Some(now);
            log::info!("worn trace: avatars looked at in {:.2} ms", cost.as_secs_f64() * 1e3);
            self.log_worn_trace(now, false);
        }
    }

    /// The report; `all`: the avatars still arriving too (J2).
    pub(super) fn log_worn_trace(&self, now: Instant, all: bool) {
        let net = self.net.stats.snapshot();
        let trace = self.net.stats.worn.lock();
        if !worn_trace::enabled() {
            log::info!(
                "worn trace: off (AURORA_WORN_TRACE=1), {} local ids taken",
                self.world.objects.displaced()
            );
            return;
        }
        let (avatars, incomplete) = self.incomplete_avatars(now);
        let waited = |id: &uuid::Uuid| {
            self.worn_trace
                .since
                .get(id)
                .map_or(Duration::ZERO, |(t, _)| now.saturating_duration_since(*t))
        };
        let mut late: Vec<&Around> = incomplete.iter().filter(|a| all || waited(&a.id) >= LATE).collect();
        late.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        let mut fates: BTreeMap<Fate, usize> = BTreeMap::new();
        for (id, _) in late.iter().flat_map(|a| &a.missing) {
            *fates.entry(self.world.worn_fate(id, &trace)).or_default() += 1;
        }
        let cam = self.build.cam;
        let counted = |f: &dyn Fn(&Around) -> bool| late.iter().filter(|a| f(a)).count();
        log::info!(
            "worn trace: {avatars} avatars with a list, {} incomplete ({} in view within the draw distance, {} out of view within it, {} beyond), missing objects {fates:?}",
            late.len(),
            counted(&|a| in_view(&cam, a.pos) && !a.beyond),
            counted(&|a| !in_view(&cam, a.pos) && !a.beyond),
            counted(&|a| a.beyond),
        );
        for handle in self.world.regions.keys() {
            let c = trace.counts(*handle, now);
            log::info!(
                "worn trace: region {handle:x}{}: {} objects received, {} asked for and never received, moves of {} objects never received",
                if Some(*handle) == self.world.main_region { " (ours)" } else { "" },
                c.known,
                c.unanswered,
                c.moves_unknown
            );
        }
        log::info!(
            "worn trace: {} blocks not read, {} packets lost, {} late, {} given up, {} undecodable, {} off circuit; {} local ids taken; interest list {}{}",
            net.objects_unread,
            net.packets_lost,
            net.seq_late,
            net.dropped_reliable,
            self.net.stats.decode_errors.load(std::sync::atomic::Ordering::Relaxed),
            self.net.stats.off_circuit.load(std::sync::atomic::Ordering::Relaxed),
            self.world.objects.displaced(),
            if self.interest_list.everything() {
                "360"
            } else if self.worn_complete.regions().is_empty() {
                "default"
            } else {
                "360 for the incomplete avatars"
            },
            if trace.full { "; too many objects to follow" } else { "" }
        );
        let unlisted = self
            .world
            .objects
            .avatars()
            .filter(|(idx, _)| self.world.worn_vs_listed(*idx).is_some_and(|w| !w.appearance))
            .count();
        log::info!("worn trace: {unlisted} avatars without an appearance (what they wear is not known)");
        if let Some(c) = trace.camera_sent() {
            log::info!(
                "worn trace: camera told to the region {:.1} s ago: {:.1} m from ours, {:.1}° from its direction, Far {:.0} m for a draw distance of {:.0} m",
                now.saturating_duration_since(c.when).as_secs_f32(),
                c.center.distance(cam.eye),
                c.at.normalize_or_zero().angle_between(cam.at.normalize_or_zero()).to_degrees(),
                c.far,
                self.settings.draw_distance
            );
        }
        for a in late.iter().take(40) {
            let mut fates: BTreeMap<Fate, usize> = BTreeMap::new();
            for (id, _) in &a.missing {
                *fates.entry(self.world.worn_fate(id, &trace)).or_default() += 1;
            }
            log::info!(
                "worn trace: avatar {} {:.0} m away, {}{}, incomplete for {:.0} s: {} of {} missing {fates:?}",
                a.id,
                a.distance,
                if in_view(&cam, a.pos) { "in view" } else { "out of view" },
                if a.beyond { ", beyond the draw distance" } else { "" },
                waited(&a.id).as_secs_f32(),
                a.missing.len(),
                a.listed
            );
            // (what the region never sent has nothing more to say)
            let told: Vec<(uuid::Uuid, u8)> = a
                .missing
                .iter()
                .filter(|(id, _)| self.world.worn_fate(id, &trace) != Fate::NeverReceived)
                .copied()
                .collect();
            for line in self.world.worn_fates(&told, &trace, now) {
                log::info!("worn trace:   {line}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_is_the_cameras() {
        let cam = crate::build::geom::Cam {
            width: 1920.0,
            height: 1080.0,
            ..Default::default()
        };
        assert!(in_view(&cam, glam::Vec3::new(20.0, 5.0, 0.0)));
        assert!(!in_view(&cam, glam::Vec3::new(-20.0, 0.0, 0.0)));
        assert!(!in_view(&cam, glam::Vec3::new(0.0, 20.0, 0.0)));
        assert!(!in_view(&cam, glam::Vec3::NAN));
    }
}
