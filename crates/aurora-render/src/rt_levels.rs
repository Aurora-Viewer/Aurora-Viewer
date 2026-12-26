//! The ray tracer's acceleration structures when video memory refuses them.
//!
//! On a full card wgpu does not refuse `create_blas`: it hands back an
//! invalid level. Placed in a top level and built with the others, that
//! one level voided the build of all of them, and the top levels went on
//! placing levels that were never built: wgpu then rejected every frame's
//! submit ("Blas … is used before it is built (in Tlas …)", 586 times in
//! 10 s), a rejected submit drops the whole frame, and the window kept its
//! last image for good while the viewer ran on (#4845's 27,557 submit
//! errors; a grid session of 2026-11-28, about 3.6 GB of a 12 GB card held
//! by other programs). Three rules keep the frames drawing, ray tracing
//! degraded:
//!
//! - a level the memory refused is never placed nor built ([`Making`]): the
//!   faces it was for are not traced until a later try makes it (a
//!   skeleton's are posed again for it, [`lose_skeleton`]);
//! - after a refusal nothing new is made until a wait is over (2 s, then
//!   longer while the memory stays full, [`crate::gpu_alloc::Backoff`]):
//!   a try per frame would cost a refused allocation per frame;
//! - a frame that built none of what was booked as built starts the levels
//!   afresh ([`Making::reset_due`]): one wgpu rejects for a level never
//!   built or invalid, whatever left it so (a build whose scratch memory was
//!   refused, say; [`note_gpu_error`]), and one the renderer saw rejected
//!   for another reason, or never submitted ([`Making::frame_lost`]). Lost
//!   again within a second of that or of a wait's end, with levels made in
//!   between, they are waited for like a refusal.
//!
//! Aurora's own: the Legacy Viewer has no ray tracing.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::gpu_alloc::{Backoff, LogThrottle};

/// A frame lost this soon after the last one counts as a refusal
/// ([`Making::reset_due`]): frames lost one after another would otherwise
/// have the levels made at each, and each batch is held until a later frame
/// is built without it and, for the skeletons' (100 MB or more each), until
/// the card is done with that frame (`Retired` in rt_shadows.rs). It counts
/// from the end of a wait too, where the next batch is made.
const LOST_AGAIN: Duration = Duration::from_secs(1);

/// Submits wgpu rejected for an acceleration structure never built, since
/// the start: the device's error handler counts them (main_thread.rs), the
/// render thread starts its levels afresh on a new one.
static REJECTED: AtomicU64 = AtomicU64::new(0);

/// Called with the text of every error that reaches the device's handler.
pub(crate) fn note_gpu_error(text: &str) {
    if unbuilt_level(text) {
        REJECTED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Whether wgpu rejected a frame for a level a top level holds that was
/// never built, or built after the top level (wgpu-core 30
/// `ValidateAsActionsError`), or for an invalid level ("Blas with '…'
/// label is invalid", what a level the memory refused is called once
/// used): the frames that follow are rejected the same way until the
/// levels are made again.
fn unbuilt_level(text: &str) -> bool {
    text.contains("is used before it is built")
        || (text.contains("Blas ") && text.contains("is newer than the containing Tlas"))
        || text
            .lines()
            .any(|l| (l.contains("Blas with ") || l.contains("Tlas with ")) && l.trim_end().ends_with("label is invalid"))
}

/// The skeletons whose levels the render thread let go of before they were
/// built, for the main thread to pose again: it otherwise takes a
/// skeleton it chose for a build as built, and poses it again only once it
/// moves (`choose_rebuilds`). `all` after a fresh start.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Lost {
    pub(crate) all: bool,
    pub(crate) keys: Vec<u32>,
}

static LOST: Mutex<Lost> = Mutex::new(Lost {
    all: false,
    keys: Vec::new(),
});

/// The level of the skeleton of this key was not made, or not built.
pub(crate) fn lose_skeleton(key: u32) {
    if let Ok(mut lost) = LOST.lock()
        && !lost.all
        && !lost.keys.contains(&key)
    {
        lost.keys.push(key);
    }
}

/// No skeleton's level stands any more.
pub(crate) fn lose_skeletons() {
    if let Ok(mut lost) = LOST.lock() {
        *lost = Lost {
            all: true,
            keys: Vec::new(),
        };
    }
}

/// The skeletons to pose again, taken once.
pub(crate) fn take_lost() -> Lost {
    LOST.lock().map(|mut lost| std::mem::take(&mut *lost)).unwrap_or_default()
}

/// The making of the ray tracer's acceleration structures, which a full
/// video memory refuses: the wait after a refusal, and the log of them.
pub(crate) struct Making {
    wait: Backoff,
    log: LogThrottle,
    /// [`REJECTED`] when last looked at.
    rejected: u64,
    /// A frame was rejected or never submitted since ([`Making::frame_lost`]).
    frame_lost: bool,
    /// When the levels were last due afresh for a lost frame.
    lost_at: Option<Instant>,
    /// When the last wait ends, or ended.
    wait_end: Option<Instant>,
    /// Something was made since the last loss and the last refusal.
    made_since: bool,
}

impl Making {
    pub(crate) fn new() -> Self {
        Self {
            wait: Backoff::default(),
            log: LogThrottle::new(Duration::from_secs(10)),
            rejected: REJECTED.load(Ordering::Relaxed),
            frame_lost: false,
            lost_at: None,
            wait_end: None,
            made_since: false,
        }
    }

    /// The frame last encoded was rejected, for whatever reason, or never
    /// submitted: what it booked as built is not.
    pub(crate) fn frame_lost(&mut self) {
        self.frame_lost = true;
    }

    /// The start of a frame. Whether a frame was rejected since the last
    /// one, for a level never built or as [`Self::frame_lost`] tells: the
    /// levels are then all made again, the faces traced as they come back.
    /// At once for one lost frame; for one lost less than [`LOST_AGAIN`]
    /// after the last or after the end of a wait, with levels made between,
    /// only after the wait of a refusal ([`Self::waiting`]). With none lost,
    /// and no wait under way, the next wait starts from the shortest again: a
    /// lost frame does not count as one that went through, or the builds
    /// refused at each batch would have two made every 2 s for good.
    pub(crate) fn reset_due(&mut self) -> bool {
        let due = self.rejected_since(REJECTED.load(Ordering::Relaxed), Instant::now());
        if due
            && let Some(line) = self.log.note(
                "ray tracing: a frame was rejected or not submitted, the levels are made again",
                Instant::now(),
            )
        {
            log::warn!("{line}");
        }
        due
    }

    /// [`Self::reset_due`] with [`REJECTED`] at `count`, at `now`. Both
    /// causes are taken at once: one frame's two give one fresh start.
    fn rejected_since(&mut self, count: u64, now: Instant) -> bool {
        let lost = std::mem::take(&mut self.frame_lost);
        let due = std::mem::replace(&mut self.rejected, count) != count || lost;
        if !due {
            self.wait.settle();
            return false;
        }
        // (zero for a wait still under way)
        let again = [self.lost_at.replace(now), self.wait_end]
            .into_iter()
            .flatten()
            .any(|at| now.saturating_duration_since(at) < LOST_AGAIN);
        // (with nothing made there is no batch to hold back: what else loses
        // frames during a wait does not lengthen it)
        if std::mem::take(&mut self.made_since) && again {
            // (a wait under way keeps its end)
            self.wait.failed_try(now);
            self.wait_end = self.wait.next_try();
        }
        true
    }

    /// A bottom level, unless the memory refuses it or a refusal is being
    /// waited out. An `updated` one is made to be built again in place:
    /// wgpu then updates it where it stands whenever it is built from the
    /// geometry of its last build, the vertices alone having moved, at a
    /// fraction of what a build costs ([`blas_update`]).
    pub(crate) fn blas(
        &mut self,
        device: &wgpu::Device,
        label: &'static str,
        flags: wgpu::AccelerationStructureFlags,
        updated: bool,
        sizes: wgpu::BlasGeometrySizeDescriptors,
    ) -> Option<wgpu::Blas> {
        let (flags, update_mode) = blas_update(flags, updated);
        let desc = wgpu::CreateBlasDescriptor {
            label: Some(label),
            flags,
            update_mode,
        };
        self.make(label, Instant::now(), || crate::gpu_alloc::try_blas(device, &desc, sizes))
    }

    /// A top level, on the same terms as [`Self::blas`].
    pub(crate) fn tlas(&mut self, device: &wgpu::Device, label: &'static str, max_instances: u32) -> Option<wgpu::Tlas> {
        let desc = wgpu::CreateTlasDescriptor {
            label: Some(label),
            max_instances,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        };
        self.make(label, Instant::now(), || crate::gpu_alloc::try_tlas(device, &desc))
    }

    /// Whether a refusal is being waited out at `now`: nothing is made
    /// until it is over.
    pub(crate) fn waiting(&self, now: Instant) -> bool {
        !self.wait.ready(now)
    }

    /// `make`'s object, unless it fails or a failure is being waited out
    /// (`make` is then not called).
    fn make<T>(&mut self, label: &str, now: Instant, make: impl FnOnce() -> Result<T, String>) -> Option<T> {
        if !self.wait.ready(now) {
            return None;
        }
        match make() {
            Ok(made) => {
                // (a refusal later in the frame lengthens the wait)
                self.wait.made();
                self.made_since = true;
                Some(made)
            }
            Err(why) => {
                self.wait.failed(now);
                self.wait_end = self.wait.next_try();
                self.made_since = false;
                let message = format!("ray tracing: {label} refused ({why}): what it holds is not traced until it is made");
                if let Some(line) = self.log.note(&message, now) {
                    log::warn!("{line}");
                }
                None
            }
        }
    }
}

/// The video memory a bottom level of these geometries takes, and the
/// scratch memory a full build and an update in place of it ask for
/// (wgpu-core 30 allocates it afresh at each `build_acceleration_structures`,
/// from the sizes the level was made with), in bytes; Vulkan only, for the
/// profile's log.
#[cfg(not(target_os = "macos"))]
pub(crate) fn level_bytes(
    device: &wgpu::Device,
    flags: wgpu::AccelerationStructureFlags,
    sizes: &[wgpu::BlasTriangleGeometrySizeDescriptor],
) -> Option<(u64, u64, u64)> {
    use wgpu::hal::Device as _;
    // SAFETY: the hal device is only borrowed for this size query, which
    // reads the descriptors and touches no GPU memory.
    let hal = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let entries = wgpu::hal::AccelerationStructureEntries::Triangles(
        sizes
            .iter()
            .map(|s| wgpu::hal::AccelerationStructureTriangles {
                vertex_buffer: None,
                vertex_format: s.vertex_format,
                first_vertex: 0,
                vertex_count: s.vertex_count,
                vertex_stride: s.vertex_format.size(),
                indices: None,
                transform: None,
                flags: s.flags,
            })
            .collect(),
    );
    // SAFETY: a query of the driver's sizes; no buffer is read (none is
    // given) and `flags` has no USE_TRANSFORM, which would read one.
    let got = unsafe {
        hal.get_acceleration_structure_build_sizes(&wgpu::hal::GetAccelerationStructureBuildSizesDescriptor {
            entries: &entries,
            flags: flags - wgpu::AccelerationStructureFlags::USE_TRANSFORM,
        })
    };
    Some((got.acceleration_structure_size, got.build_scratch_size, got.update_scratch_size))
}

/// [`level_bytes`]: Metal's sizes are not asked (no Vulkan on macOS).
#[cfg(target_os = "macos")]
pub(crate) fn level_bytes(
    _device: &wgpu::Device,
    _flags: wgpu::AccelerationStructureFlags,
    _sizes: &[wgpu::BlasTriangleGeometrySizeDescriptor],
) -> Option<(u64, u64, u64)> {
    None
}

/// The flags and the update mode of a bottom level made with `flags`,
/// `updated` in place or built from scratch each time. wgpu updates a level
/// only when it has both `ALLOW_UPDATE` and `PreferUpdate` and is built
/// from the geometry of its last build (the same counts, formats and flags
/// of its geometries): its first build, and one from other geometry, are
/// full builds. An update keeps the tree of the last full build and moves
/// its boxes, which is why it costs a fraction of a build.
pub(crate) fn blas_update(
    flags: wgpu::AccelerationStructureFlags,
    updated: bool,
) -> (wgpu::AccelerationStructureFlags, wgpu::AccelerationStructureUpdateMode) {
    if updated {
        (
            flags | wgpu::AccelerationStructureFlags::ALLOW_UPDATE,
            wgpu::AccelerationStructureUpdateMode::PreferUpdate,
        )
    } else {
        (flags, wgpu::AccelerationStructureUpdateMode::Build)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A level is updated in place only with both the flag and the mode
    /// (wgpu-core `can_update`), and one that is not keeps its flags as
    /// they were given.
    #[test]
    fn an_updated_level_has_the_flag_and_the_mode() {
        use wgpu::AccelerationStructureFlags as F;
        use wgpu::AccelerationStructureUpdateMode as M;
        let (flags, mode) = blas_update(F::PREFER_FAST_BUILD, true);
        assert_eq!(flags, F::PREFER_FAST_BUILD | F::ALLOW_UPDATE);
        assert_eq!(mode, M::PreferUpdate);
        let (flags, mode) = blas_update(F::PREFER_FAST_TRACE, false);
        assert_eq!(flags, F::PREFER_FAST_TRACE);
        assert_eq!(mode, M::Build);
    }

    #[test]
    fn a_refusal_is_waited_out_before_the_next_try() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut m = Making::new();
        assert_eq!(m.make("level", t0, || Ok::<_, String>(1)), Some(1));
        assert_eq!(m.make("level", t0, || Err::<u32, _>("out of memory".into())), None);
        // nothing is tried while the wait lasts, the rest of the frame
        // included
        let mut tried = false;
        assert_eq!(
            m.make("level", t0, || {
                tried = true;
                Ok::<_, String>(2)
            }),
            None
        );
        assert!(!m.rejected_since(m.rejected, t0));
        assert_eq!(
            m.make("level", t0 + s(1), || {
                tried = true;
                Ok::<_, String>(2)
            }),
            None
        );
        assert!(!tried, "no try during the wait");
        assert!(m.waiting(t0 + s(1)));
        assert!(!m.waiting(t0 + s(2)));
        // the memory back: made again
        assert_eq!(m.make("level", t0 + s(2), || Ok::<_, String>(3)), Some(3));
        assert!(!m.waiting(t0 + s(2)));
    }

    #[test]
    fn the_wait_grows_while_the_memory_stays_full_and_ends_with_a_whole_frame() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut m = Making::new();
        let refuse = || Err::<u32, String>("out of memory".into());
        let seen = m.rejected;
        assert_eq!(m.make("level", t0, refuse), None);
        assert!(!m.rejected_since(seen, t0));
        // after 2 s, one made then one refused in the same frame: 4 s
        let t1 = t0 + s(2);
        assert_eq!(m.make("level", t1, || Ok::<_, String>(1)), Some(1));
        assert_eq!(m.make("level", t1, refuse), None);
        assert!(!m.rejected_since(seen, t1));
        assert_eq!(m.make("level", t1 + s(3), || Ok::<_, String>(2)), None);
        let t2 = t1 + s(4);
        assert_eq!(m.make("level", t2, || Ok::<_, String>(2)), Some(2));
        // a frame that went through: the next refusal waits 2 s again
        assert!(!m.rejected_since(seen, t2));
        assert_eq!(m.make("level", t2, refuse), None);
        assert_eq!(m.make("level", t2 + s(2), || Ok::<_, String>(3)), Some(3));
    }

    #[test]
    fn a_rejected_submit_starts_the_levels_afresh_once() {
        let mut m = Making::new();
        let seen = m.rejected;
        let t0 = Instant::now();
        assert!(!m.rejected_since(seen, t0));
        assert!(m.rejected_since(seen + 1, t0));
        assert!(!m.rejected_since(seen + 1, t0), "once per rejection");
        assert!(m.rejected_since(seen + 3, t0));
    }

    #[test]
    fn a_lost_frame_starts_the_levels_afresh_once() {
        let mut m = Making::new();
        let seen = m.rejected;
        let t0 = Instant::now();
        m.frame_lost();
        assert!(m.rejected_since(seen, t0));
        assert!(!m.rejected_since(seen, t0), "once per lost frame");
        // lost and counted for a level: still once
        m.frame_lost();
        assert!(m.rejected_since(seen + 1, t0 + Duration::from_secs(5)));
        assert!(!m.rejected_since(seen + 1, t0 + Duration::from_secs(5)));
        assert!(!m.waiting(t0 + Duration::from_secs(5)), "one frame, one loss");
    }

    #[test]
    fn frames_lost_one_after_another_are_waited_out() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut m = Making::new();
        let seen = m.rejected;
        m.frame_lost();
        assert!(m.rejected_since(seen, t0));
        assert!(!m.waiting(t0), "one lost frame starts afresh at once");
        assert_eq!(m.make("level", t0, || Ok::<_, String>(1)), Some(1));
        assert!(!m.rejected_since(seen, t0));
        // the next one lost too, by either cause
        let t1 = t0 + ms(500);
        assert!(m.rejected_since(seen + 1, t1));
        assert!(m.waiting(t1));
        let tried = std::cell::Cell::new(false);
        let try_at = |m: &mut Making, now| {
            m.make("level", now, || {
                tried.set(true);
                Ok::<_, String>(2)
            })
        };
        assert_eq!(try_at(&mut m, t1), None);
        // another during the wait keeps its end
        m.frame_lost();
        assert!(m.rejected_since(seen + 1, t1 + ms(16)));
        assert_eq!(try_at(&mut m, t1 + ms(1999)), None);
        assert!(!tried.get(), "no try during the wait");
        assert_eq!(try_at(&mut m, t1 + ms(2000)), Some(2));
    }

    #[test]
    fn frames_lost_far_apart_are_not_waited_out() {
        let t0 = Instant::now();
        let mut m = Making::new();
        let seen = m.rejected;
        for n in 0..3 {
            let now = t0 + Duration::from_secs(5 * n);
            m.frame_lost();
            assert!(m.rejected_since(seen, now));
            assert!(!m.waiting(now));
            assert_eq!(m.make("level", now, || Ok::<_, String>(1)), Some(1));
            assert!(!m.rejected_since(seen, now));
        }
    }

    /// Frames lost at each batch, their own builds refused: the wait grows,
    /// also where the loss follows a wait's end by less than a second.
    #[test]
    fn a_batch_lost_after_a_wait_waits_longer() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut m = Making::new();
        let seen = m.rejected;
        let batch = |m: &mut Making, now| m.make("level", now, || Ok::<_, String>(1));
        assert_eq!(batch(&mut m, t0), Some(1));
        // one lost frame: made again at once
        m.frame_lost();
        assert!(m.rejected_since(seen, t0 + ms(16)));
        assert_eq!(batch(&mut m, t0 + ms(16)), Some(1));
        // lost again: 2 s
        m.frame_lost();
        let t1 = t0 + ms(32);
        assert!(m.rejected_since(seen, t1));
        assert_eq!(batch(&mut m, t1 + ms(1999)), None);
        let t2 = t1 + ms(2000);
        assert!(!m.rejected_since(seen, t2 - ms(16)));
        assert_eq!(batch(&mut m, t2), Some(1));
        // the batch made at the wait's end lost: 4 s, no second one at once
        m.frame_lost();
        let t3 = t2 + ms(16);
        assert!(m.rejected_since(seen, t3));
        assert_eq!(batch(&mut m, t3), None);
        assert_eq!(batch(&mut m, t3 + ms(3999)), None);
        assert_eq!(batch(&mut m, t3 + ms(4000)), Some(1));
    }

    /// Frames lost for another reason while nothing can be made leave the
    /// wait as it is.
    #[test]
    fn frames_lost_during_a_wait_do_not_lengthen_it() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        // a wait after a refusal, then one after two lost batches
        for refused in [true, false] {
            let mut m = Making::new();
            let seen = m.rejected;
            let batch = |m: &mut Making, now| m.make("level", now, || Ok::<_, String>(1));
            assert_eq!(batch(&mut m, t0), Some(1));
            if refused {
                assert_eq!(m.make("level", t0, || Err::<u32, _>("out of memory".into())), None);
            } else {
                m.frame_lost();
                assert!(m.rejected_since(seen, t0));
                assert_eq!(batch(&mut m, t0), Some(1));
                m.frame_lost();
                assert!(m.rejected_since(seen, t0));
            }
            for frame in 1..=125 {
                let now = t0 + ms(16 * frame);
                m.frame_lost();
                assert!(m.rejected_since(seen, now));
                // (the wait ends when it did: at the first frame 2 s on)
                assert_eq!(batch(&mut m, now), (frame == 125).then_some(1), "frame {frame}");
            }
        }
    }

    /// The texts of wgpu-core 30's `ValidateAsActionsError`, as the device's
    /// handler gets them, and other errors that are not about the levels.
    #[test]
    fn the_rejections_for_a_level_never_built_are_told_apart() {
        let unbuilt = "Validation Error\n\nCaused by:\n  In Queue::submit\n    Blas ResourceErrorIdent { r#type: \"Blas\", label: \"rt shadows skeleton\" } is used before it is built (in Tlas ResourceErrorIdent { r#type: \"Tlas\", label: \"rt shadows skeletons\" })\n";
        assert!(unbuilt_level(unbuilt));
        assert!(unbuilt_level(
            "Tlas ResourceErrorIdent { label: \"rt shadows scene\" } is used before it is built"
        ));
        assert!(unbuilt_level(
            "Blas ResourceErrorIdent { label: \"rt shadows face\" } is newer than the containing Tlas ResourceErrorIdent { label: \"rt shadows scene\" }"
        ));
        // a level the memory refused, once a build or a top level uses it
        // (`AURORA_GPU_OOM_BLAS` before the fix)
        assert!(unbuilt_level(
            "Validation Error\n\nCaused by:\n  In Queue::submit\n    Blas with 'Only one of 'index_count' and 'index_format' was provided (either provide both or none)' label is invalid\n"
        ));
        assert!(!unbuilt_level(
            "Validation Error\n\nCaused by:\n  In Queue::write_buffer\n    Buffer with 'vertex arena' label is invalid"
        ));
        assert!(!unbuilt_level(
            "Out of Memory\n\nCaused by:\n  In Device::create_blas, label = 'rt shadows skeleton'"
        ));
    }

    #[test]
    fn the_skeletons_lost_are_taken_once() {
        // (the one test of the shared list: the others would race it)
        let _ = take_lost();
        lose_skeleton(7);
        lose_skeleton(7);
        lose_skeleton(9);
        assert_eq!(
            take_lost(),
            Lost {
                all: false,
                keys: vec![7, 9]
            }
        );
        assert_eq!(take_lost(), Lost::default());
        lose_skeletons();
        lose_skeleton(3);
        assert_eq!(
            take_lost(),
            Lost {
                all: true,
                keys: Vec::new()
            }
        );
    }
}
