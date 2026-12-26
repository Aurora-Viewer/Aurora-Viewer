//! Aurora's temporary limit on texture *requests*. The permanent size setting
//! and the memory budget still decide which resident levels to keep.
//! Firestorm and Alchemy have a maximum resolution. Here we also give the
//! first pixels of many different objects a head start over refinements.

use super::{FastSet, Scene};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Same thresholds as graphics_presets::Preset::for_machine. Apple's unified
/// memory alone is not evidence that the machine needs the lighter path.
pub fn modest_hardware(integrated: bool, vram_mb: Option<u64>, system_mb: Option<u64>) -> bool {
    integrated || vram_mb.is_some_and(|mb| mb < 2048) || system_mb.is_some_and(|mb| mb < 8192)
}

pub fn enabled(mode: u8, modest: bool, max_resolution: u32) -> bool {
    match mode {
        1 => true,
        2 => false,
        _ => modest || max_resolution <= 1024,
    }
}

const BURST: usize = 64;
const WINDOW: Duration = Duration::from_millis(500);
const ARRIVAL: Duration = Duration::from_secs(3);
const BUSY: Duration = Duration::from_millis(1500);
const COAST: Duration = Duration::from_millis(500);
const STEP: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Adaptive {
    /// Also used by the foreground memory budget between arrival bursts.
    pub enabled: bool,
    /// New asset identities, not the queue of outstanding refinements.
    /// Counting the latter would keep the viewer blurry indefinitely.
    arrivals: VecDeque<Instant>,
    coarse_until: Option<Instant>,
    moving_until: Option<Instant>,
    limit: Option<u32>,
    pub focus: FastSet<Uuid>,
}

impl Adaptive {
    pub fn arrive(&mut self, now: Instant) {
        self.coarse_until = Some(now + ARRIVAL);
    }

    /// Measure at insertion time, even across a long frame. Keep at most
    /// one burst of timestamps so a burst spanning two ticks still counts.
    pub fn note_new_asset(&mut self, now: Instant) {
        self.arrivals.push_back(now);
        if self.arrivals.len() == BURST {
            let first = self.arrivals.pop_front().unwrap();
            if now.saturating_duration_since(first) < WINDOW {
                self.coarse_until = Some(self.coarse_until.unwrap_or(now).max(now + BUSY));
                self.arrivals.clear();
            }
        }
    }

    pub fn limit_for(&self, id: &Uuid) -> Option<u32> {
        self.limit.filter(|_| !self.focus.contains(id))
    }

    pub fn tick(&mut self, now: Instant, enabled: bool, fast: bool) {
        if !enabled {
            *self = Self::default();
            return;
        }
        self.enabled = true;
        if fast {
            self.moving_until = Some(now + COAST);
        }
        let coarse = self.coarse_until;
        let moving = self.moving_until;
        let next = if coarse.is_some_and(|end| now < end) {
            Some(256)
        } else if coarse.is_some_and(|end| now < end + STEP) || moving.is_some_and(|end| now < end) {
            Some(512)
        } else if coarse.is_some_and(|end| now < end + STEP * 2) || moving.is_some_and(|end| now < end + STEP) {
            Some(1024)
        } else {
            None
        };
        if next != self.limit {
            log::debug!("adaptive texture loading: request limit {next:?}");
            self.limit = next;
        }
    }
}

impl Scene {
    /// Called after building new objects, before the usage pass and first
    /// cache reads. An explicitly focused object's maps can refine straight
    /// away, still within the user's resolution and memory constraints.
    pub fn prepare_texture_loading(&mut self, enabled: bool, fast: bool, focus: Option<usize>) {
        let adaptive = &mut self.textures.adaptive;
        adaptive.tick(Instant::now(), enabled && !self.textures.full_resolution, fast);
        adaptive.focus.clear();
        if adaptive.limit.is_some()
            && let Some(object) = focus.and_then(|idx| self.gpu.get(idx))
        {
            for face in &object.faces {
                adaptive.focus.insert(face.tex_id);
                adaptive.focus.extend(face.aux_tex.iter().copied().filter(|id| !id.is_nil()));
                if !face.bump_height_source.is_nil() {
                    adaptive.focus.insert(face.bump_height_source);
                }
            }
            self.textures.refine_focus();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_texture_loading_detects_small_machines_and_respects_the_switch() {
        assert!(modest_hardware(true, None, Some(16384)));
        assert!(modest_hardware(false, Some(2047), None));
        assert!(modest_hardware(false, None, Some(8191)));
        assert!(!modest_hardware(false, None, None));
        assert!(!modest_hardware(false, Some(2048), Some(8192)));
        assert!(enabled(0, true, 2048));
        assert!(enabled(0, false, 1024));
        assert!(!enabled(0, false, 2048));
        assert!(enabled(1, false, 2048));
        assert!(!enabled(2, true, 512));
    }

    #[test]
    fn adaptive_texture_loading_restarts_at_arrival_and_recovers_in_steps() {
        let mut a = Adaptive::default();
        let now = Instant::now();
        a.arrive(now);
        a.tick(now, true, true);
        assert_eq!(a.limit, Some(256));
        let end = now + ARRIVAL;
        a.tick(end, true, false);
        assert_eq!(a.limit, Some(512));
        a.tick(end + STEP, true, false);
        assert_eq!(a.limit, Some(1024));
        a.tick(end + STEP * 2, true, false);
        assert_eq!(a.limit, None);
        a.arrive(end + STEP * 3);
        a.tick(end + STEP * 3, true, false);
        assert_eq!(a.limit, Some(256));
        a.tick(end + STEP * 3, false, false);
        assert_eq!(a.limit, None);
    }

    #[test]
    fn adaptive_texture_loading_counts_new_assets_and_coasts_after_motion() {
        let mut a = Adaptive::default();
        let now = Instant::now();
        for _ in 1..BURST {
            a.note_new_asset(now);
        }
        a.tick(now, true, false);
        assert_eq!(a.limit, None);
        a.note_new_asset(now);
        a.tick(now, true, false);
        assert_eq!(a.limit, Some(256));
        let later = now + BUSY + STEP * 3;
        a.tick(later, true, true);
        a.tick(later + COAST / 2, true, false);
        assert_eq!(a.limit, Some(512));
        let id = Uuid::from_u128(1);
        a.focus.insert(id);
        assert_eq!(a.limit_for(&id), None);
        assert_eq!(a.limit_for(&Uuid::from_u128(2)), Some(512));
        a.tick(later + COAST + STEP, true, false);
        assert_eq!(a.limit, None);
    }

    #[test]
    fn a_long_frame_cannot_complete_an_expired_texture_burst() {
        let mut a = Adaptive::default();
        let start = Instant::now();
        for _ in 1..BURST {
            a.note_new_asset(start);
        }
        a.tick(start, true, false);
        let later = start + WINDOW + Duration::from_millis(1);
        a.note_new_asset(later);
        a.tick(later, true, false);
        assert_eq!(a.limit, None);
        for _ in 1..BURST {
            a.note_new_asset(later + WINDOW / 2);
        }
        a.tick(later + WINDOW / 2, true, false);
        assert_eq!(a.limit, Some(256));
    }
}
