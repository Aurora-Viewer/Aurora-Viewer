//! Interface images first shown from the coarse levels of a progressive
//! download stay blurred: taken once, their texture is no longer asked for.
//! Each is followed while one of its handles (`ui_images`,
//! `avatar_pic_images`) is coarser than its UI size: it keeps loading toward
//! that size, and each finer copy replaces the pixels of the egui texture in
//! place (every clone of the handle follows: name plates, lists, profiles,
//! the navigation bar).
//!
//! A copy can come before the texture's header (a coarse BC7 preview of the
//! disk cache is taken while the size is unknown): it is followed until the
//! size is known. One that stops getting finer for `UI_FOLLOWED` is given up
//! once nothing shows it any more, and retried slowly while something does
//! (#5453: our own picture stayed blurred until its preview was opened).

use super::ui_image_cache::UiImageCache;
use crate::scene::jobs::Jobs;
use crate::scene::textures::TextureStreamer;
use crate::world::rlva::effects::AlphaMask;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

pub(super) fn ui_copy_needs_refine(have: [usize; 2], target_w: u32, target_h: u32) -> bool {
    have[0] < target_w as usize || have[1] < target_h as usize
}

/// (not bounded by the target: an odd-sized texture's upload copy can be
/// larger than its halved UI size, and is still the finer one)
pub(super) fn ui_copy_can_improve(have: [usize; 2], next: [usize; 2], target_w: u32, target_h: u32) -> bool {
    ui_copy_needs_refine(have, target_w, target_h) && (next[0] > have[0] || next[1] > have[1])
}

/// How long an interface image is followed at every frame without any of
/// its handles getting finer.
pub(super) const UI_FOLLOWED: Duration = Duration::from_secs(300);

/// Past `UI_FOLLOWED`, an image still shown is decoded again this often (a
/// coarse cache copy that its JPEG 2000 file cannot better is not read every
/// second for ever); its interest and UI size are renewed at every frame,
/// and a finer level uploaded meanwhile is taken at once.
pub(super) const UI_SLOW_RETRY: Duration = Duration::from_secs(30);

/// An interface image followed toward its UI size: the sizes of its
/// handles (`ui_images`, `avatar_pic_images`), when it stops being followed
/// at every frame, and past that the next slow retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UiFollow {
    pub sizes: [Option<[usize; 2]>; 2],
    pub until: Instant,
    pub slow: Option<Instant>,
}

/// The follow of an image after a look at its handles: its deadline moves
/// on when one of them grew (or appeared). Past it, an image still `shown`
/// goes on with slow retries; one no longer shown is given up (None).
pub(super) fn ui_follow_step(follow: Option<UiFollow>, sizes: [Option<[usize; 2]>; 2], now: Instant, shown: bool) -> Option<UiFollow> {
    let grew = follow.is_none_or(|f| {
        f.sizes.iter().zip(&sizes).any(|(before, after)| match (before, after) {
            (Some(b), Some(a)) => a[0] > b[0] || a[1] > b[1],
            (None, Some(_)) => true,
            _ => false,
        })
    });
    if grew {
        return Some(UiFollow {
            sizes,
            until: now + UI_FOLLOWED,
            slow: None,
        });
    }
    let follow = follow?;
    if now < follow.until {
        return Some(UiFollow { sizes, ..follow });
    }
    shown.then_some(UiFollow {
        sizes,
        // (the frames before the deadline just tried)
        slow: Some(follow.slow.unwrap_or(now + UI_SLOW_RETRY)),
        ..follow
    })
}

const GIVEN_UP: &str = "no finer copy for 300 s, no longer shown: given up";

fn log_follow(image: &Uuid, what: &str, sizes: [Option<[usize; 2]>; 2], target: Option<(u32, u32)>) {
    log::info!(
        "ui image {image}: {what} (image copy {:?}, picture copy {:?}, UI size {})",
        sizes[0],
        sizes[1],
        target.map_or_else(|| "not known yet".to_owned(), |(w, h)| format!("{w}x{h}")),
    );
}

/// A decoded copy taken for an image, after its handles took it or not.
pub(super) struct UiCopy {
    pub image: Uuid,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// The profile picture's handle took it (its banner, our login portrait).
    pub picture: bool,
    /// Either handle took it.
    pub improved: bool,
}

/// The interface images' handles and their follows (fields of `App`,
/// borrowed apart).
pub(super) struct UiCopies<'a> {
    pub textures: &'a mut TextureStreamer,
    pub jobs: &'a Jobs,
    pub pics: &'a mut HashMap<Uuid, egui::TextureHandle>,
    pub images: &'a mut HashMap<Uuid, egui::TextureHandle>,
    pub masks: &'a mut HashMap<Uuid, AlphaMask>,
    pub cache: &'a mut UiImageCache,
    pub coarse: &'a mut HashMap<Uuid, UiFollow>,
}

fn sizes_of(
    images: &HashMap<Uuid, egui::TextureHandle>,
    pics: &HashMap<Uuid, egui::TextureHandle>,
    image: &Uuid,
) -> [Option<[usize; 2]>; 2] {
    [
        images.get(image).map(egui::TextureHandle::size),
        pics.get(image).map(egui::TextureHandle::size),
    ]
}

impl UiCopies<'_> {
    /// Follow `image` while either handle is coarser than its UI size, or
    /// while that size is not known yet and the texture streams (its header
    /// tells it; a demo or built-in image never has one). An image the
    /// cache does not hold (a local import, the demo's own) has nothing
    /// finer to come.
    pub fn note(&mut self, image: Uuid, now: Instant) {
        if !self.cache.holds(&image) {
            self.coarse.remove(&image);
            return;
        }
        let sizes = sizes_of(self.images, self.pics, &image);
        let target = self.textures.ui_image_size(&image);
        let coarse = match target {
            Some((w, h)) => sizes.iter().flatten().any(|size| ui_copy_needs_refine(*size, w, h)),
            None => sizes.iter().any(Option::is_some) && self.textures.is_wanted(&image),
        };
        if !coarse || self.textures.is_unavailable(&image) {
            self.coarse.remove(&image);
            return;
        }
        let shown = self.cache.in_use(&image, now);
        match ui_follow_step(self.coarse.get(&image).copied(), sizes, now, shown) {
            Some(follow) => {
                self.coarse.insert(image, follow);
            }
            None => {
                if self.coarse.remove(&image).is_some() {
                    log_follow(&image, GIVEN_UP, sizes, target);
                }
            }
        }
    }

    /// A decoded copy of `image`, whoever took it: each handle still
    /// coarser than the UI size takes it in place (the other keeps its
    /// own), then the image is followed again or no more.
    pub fn apply(&mut self, image: Uuid, width: u32, height: u32, rgba: Vec<u8>, now: Instant) -> UiCopy {
        let size = [width as usize, height as usize];
        let (mut picture, mut improved) = (false, false);
        if let Some((target_w, target_h)) = self.textures.ui_image_size(&image)
            && rgba.len() == width as usize * height as usize * 4
        {
            let improves = |t: &egui::TextureHandle| ui_copy_can_improve(t.size(), size, target_w, target_h);
            let ci = || egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            if let Some(t) = self.images.get_mut(&image)
                && improves(t)
            {
                t.set(ci(), egui::TextureOptions::LINEAR);
                self.cache.note(image, t.id(), width, height, now);
                if let Some(mask) = AlphaMask::from_rgba(width, height, &rgba) {
                    self.masks.insert(image, mask);
                }
                improved = true;
            }
            if let Some(t) = self.pics.get_mut(&image)
                && improves(t)
            {
                t.set(ci(), egui::TextureOptions::LINEAR);
                self.cache.note(image, t.id(), width, height, now);
                (picture, improved) = (true, true);
            }
        }
        self.note(image, now);
        UiCopy {
            image,
            width,
            height,
            rgba,
            picture,
            improved,
        }
    }

    /// Once a frame: the followed images take their finer copies, or ask
    /// for them (every frame until `UI_FOLLOWED`, then every
    /// `UI_SLOW_RETRY` while still shown). Returns the copies taken.
    pub fn refine(&mut self, now: Instant) -> Vec<UiCopy> {
        let (pics, images, textures, cache) = (&*self.pics, &*self.images, &*self.textures, &*self.cache);
        self.coarse.retain(|id, follow| {
            // (dropped meanwhile: its next copy is the one its loader takes)
            if !(pics.contains_key(id) || images.contains_key(id)) {
                return false;
            }
            let sizes = sizes_of(images, pics, id);
            if textures.is_unavailable(id) {
                log_follow(
                    id,
                    "no longer followed, the texture is unavailable",
                    sizes,
                    textures.ui_image_size(id),
                );
                return false;
            }
            match ui_follow_step(Some(*follow), sizes, now, cache.in_use(id, now)) {
                Some(next) => {
                    if next.slow.is_some() && follow.slow.is_none() {
                        let what = "no finer copy for 300 s, still shown: retried every 30 s";
                        log_follow(id, what, sizes, textures.ui_image_size(id));
                    }
                    *follow = next;
                    true
                }
                None => {
                    log_follow(id, GIVEN_UP, sizes, textures.ui_image_size(id));
                    false
                }
            }
        });
        let mut taken = Vec::new();
        let followed: Vec<Uuid> = self.coarse.keys().copied().collect();
        for image in followed {
            let target = self.textures.ui_image_size(&image);
            // the coarsest handle still short of the UI size (any, while
            // that size is not known)
            let have = sizes_of(self.images, self.pics, &image)
                .into_iter()
                .flatten()
                .filter(|size| target.is_none_or(|(w, h)| ui_copy_needs_refine(*size, w, h)))
                .min_by_key(|size| size[0].saturating_mul(size[1]));
            let Some(have) = have else {
                self.coarse.remove(&image);
                continue;
            };
            // (a copy that comes before the size waits for it in the
            // streamer, which keeps the finest)
            if target.is_some()
                && let Some((width, height, rgba)) = self.textures.take_ui_image(&image)
            {
                let copy = self.apply(image, width, height, rgba, now);
                let improved = copy.improved;
                taken.push(copy);
                if improved {
                    continue;
                }
            }
            let Some(follow) = self.coarse.get_mut(&image) else {
                continue;
            };
            match follow.slow {
                // (cheap: the interest and the UI size, which the streamer
                // would let decay)
                Some(next) if now < next => {
                    self.textures.renew_ui_image(&image);
                }
                slow => {
                    if slow.is_some() {
                        follow.slow = Some(now + UI_SLOW_RETRY);
                    }
                    self.textures
                        .refine_ui_image_size(image, (have[0] as u32, have[1] as u32), self.jobs);
                }
            }
        }
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// A followed interface image is followed at every frame for 300 s
    /// after its handles last grew, and each growth (or a new handle) gives
    /// it another 300 s. Past that, one still shown goes on with slow
    /// retries, one no longer shown is given up (#5453).
    #[test]
    fn a_followed_interface_image_slows_down_once_it_stops_growing_and_goes_once_unseen() {
        let t0 = Instant::now();
        let first = ui_follow_step(None, [Some([64, 64]), None], t0, true).unwrap();
        assert_eq!((first.until, first.slow), (t0 + UI_FOLLOWED, None));
        // no growth: followed at every frame until the deadline
        let still = ui_follow_step(Some(first), [Some([64, 64]), None], t0 + UI_FOLLOWED - SECOND, false);
        assert_eq!(still.map(|f| (f.until, f.slow)), Some((t0 + UI_FOLLOWED, None)));
        // past it: no longer shown, given up; still shown, slow retries
        let deadline = t0 + UI_FOLLOWED;
        assert!(ui_follow_step(Some(first), [Some([64, 64]), None], deadline, false).is_none());
        let slow = ui_follow_step(Some(first), [Some([64, 64]), None], deadline, true).unwrap();
        assert_eq!(slow.slow, Some(deadline + UI_SLOW_RETRY));
        let later = ui_follow_step(Some(slow), [Some([64, 64]), None], deadline + 10 * UI_SLOW_RETRY, true).unwrap();
        assert_eq!(later.slow, slow.slow, "its retries are paced by refine, not reset here");
        assert!(ui_follow_step(Some(later), [Some([64, 64]), None], deadline + 11 * UI_SLOW_RETRY, false).is_none());
        // a handle grew: followed at every frame again, the deadline starts over
        let grown = ui_follow_step(Some(slow), [Some([128, 128]), None], deadline + SECOND, false).unwrap();
        assert_eq!((grown.until, grown.slow), (deadline + SECOND + UI_FOLLOWED, None));
        // a second handle appearing counts as growth too
        let picture = ui_follow_step(Some(grown), [Some([128, 128]), Some([32, 32])], deadline + 2 * SECOND, false).unwrap();
        assert_eq!(picture.until, deadline + 2 * SECOND + UI_FOLLOWED);
    }

    struct Harness {
        ctx: egui::Context,
        textures: TextureStreamer,
        jobs: (Jobs, crossbeam_channel::Receiver<crate::scene::jobs::JobResult>),
        pics: HashMap<Uuid, egui::TextureHandle>,
        images: HashMap<Uuid, egui::TextureHandle>,
        masks: HashMap<Uuid, AlphaMask>,
        cache: UiImageCache,
        coarse: HashMap<Uuid, UiFollow>,
    }

    impl Harness {
        fn new() -> Self {
            Self {
                ctx: egui::Context::default(),
                textures: TextureStreamer::new(std::path::PathBuf::new()),
                jobs: Jobs::new(),
                pics: HashMap::new(),
                images: HashMap::new(),
                masks: HashMap::new(),
                cache: UiImageCache::default(),
                coarse: HashMap::new(),
            }
        }

        fn copies(&mut self) -> UiCopies<'_> {
            UiCopies {
                textures: &mut self.textures,
                jobs: &self.jobs.0,
                pics: &mut self.pics,
                images: &mut self.images,
                masks: &mut self.masks,
                cache: &mut self.cache,
                coarse: &mut self.coarse,
            }
        }

        /// A handle made from a first copy, as `update_avatar_pics` makes it.
        fn handle(&mut self, image: Uuid, side: usize, picture: bool, now: Instant) -> egui::TextureHandle {
            let ci = egui::ColorImage::from_rgba_unmultiplied([side, side], &vec![90; side * side * 4]);
            let t = self.ctx.load_texture(format!("test-{image}"), ci, egui::TextureOptions::LINEAR);
            self.cache.note(image, t.id(), side as u32, side as u32, now);
            if picture {
                self.pics.insert(image, t.clone());
            } else {
                self.images.insert(image, t.clone());
            }
            self.copies().note(image, now);
            t
        }

        fn refine(&mut self, now: Instant) -> Vec<UiCopy> {
            self.copies().refine(now)
        }
    }

    /// A coarse disk-cache copy shown before the texture's header: followed
    /// while the size is unknown, then the finer copy improves the handle
    /// shown (and its clones) with no click on anything (#5453).
    #[test]
    fn a_copy_shown_before_the_size_is_known_gets_finer_once_it_is() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let mut h = Harness::new();
        let now = Instant::now();
        let image = Uuid::from_u128(0x5453_0001);
        h.textures.test_ui_image(image, None);
        let shown = h.handle(image, 32, true, now);
        let clone = shown.clone();
        assert!(h.coarse.contains_key(&image), "followed while its size is unknown");
        // a copy arriving before the size waits in the streamer
        h.textures.test_ui_copy(image, 64, 64);
        assert!(h.refine(now).is_empty());
        assert_eq!(clone.size(), [32, 32]);
        let (fixed, held) = h.textures.test_ui_demand(&image);
        assert!(fixed >= 256.0 && held, "kept loading toward its UI size meanwhile");
        // the header: 512 px, its UI size 256
        h.textures.test_ui_header(image, 512, 512);
        let taken = h.refine(now + SECOND);
        assert!(taken.len() == 1 && taken[0].picture);
        assert_eq!(clone.size(), [64, 64], "every clone of the handle shows the finer copy");
        assert!(h.coarse.contains_key(&image), "64 px of 256: still followed");
        h.textures.test_ui_copy(image, 256, 256);
        h.refine(now + 2 * SECOND);
        assert_eq!(clone.size(), [256, 256]);
        assert!(!h.coarse.contains_key(&image), "at its UI size: no longer followed");
    }

    /// The two handles of an image (a profile picture and the same asset as
    /// a `ui_images` image) of unequal sizes each take a copy finer than
    /// their own, and the finer one keeps its pixels.
    #[test]
    fn both_handles_of_unequal_sizes_take_only_a_finer_copy() {
        let mut h = Harness::new();
        let now = Instant::now();
        let image = Uuid::from_u128(0x5453_0002);
        h.textures.test_ui_image(image, Some((256, 256)));
        let picture = h.handle(image, 32, true, now);
        let other = h.handle(image, 128, false, now);
        let copy = h.copies().apply(image, 64, 64, vec![200; 64 * 64 * 4], now);
        assert!(copy.picture);
        assert_eq!((picture.size(), other.size()), ([64, 64], [128, 128]));
        let copy = h.copies().apply(image, 256, 256, vec![200; 256 * 256 * 4], now);
        assert!(copy.picture);
        assert_eq!((picture.size(), other.size()), ([256, 256], [256, 256]));
        assert!(h.masks.contains_key(&image), "the image's mask follows its pixels");
        assert!(!h.coarse.contains_key(&image));
        // a wrong length improves nothing
        let mut h = Harness::new();
        h.textures.test_ui_image(image, Some((256, 256)));
        let picture = h.handle(image, 32, true, now);
        assert!(!h.copies().apply(image, 64, 64, vec![0; 3], now).picture);
        assert_eq!(picture.size(), [32, 32]);
        // a local import's handle (never noted in the cache): not followed
        let local = Uuid::from_u128(0x5453_0006);
        h.textures.test_ui_image(local, None);
        let ci = egui::ColorImage::from_rgba_unmultiplied([8, 8], &[90; 8 * 8 * 4]);
        h.images
            .insert(local, h.ctx.load_texture("local", ci, egui::TextureOptions::LINEAR));
        h.copies().note(local, now);
        assert!(!h.coarse.contains_key(&local));
    }

    /// The login portrait's path takes a copy the refine loop would have
    /// taken: given to `apply`, it improves the picture shown before the
    /// file is saved from it (`follow_login_portrait`).
    #[test]
    fn a_copy_taken_for_the_login_portrait_improves_the_picture_shown() {
        let mut h = Harness::new();
        let now = Instant::now();
        let image = Uuid::from_u128(0x5453_0003);
        h.textures.test_ui_image(image, Some((256, 256)));
        let picture = h.handle(image, 32, true, now);
        // not followed (given up earlier), the portrait path takes the copy
        h.coarse.remove(&image);
        h.textures.test_ui_copy(image, 256, 256);
        let (width, height, rgba) = h.textures.take_ui_image(&image).unwrap();
        let copy = h.copies().apply(image, width, height, rgba, now);
        assert!(copy.picture && copy.rgba.len() == 256 * 256 * 4, "its pixels go on to the file");
        assert_eq!(picture.size(), [256, 256]);
    }

    /// Our picture still shown and still coarse past 300 s is retried, its
    /// decodes paced (the interest and the UI size renewed meanwhile), and
    /// improved the moment a finer copy comes; a picture no longer shown is
    /// let go.
    #[test]
    fn a_coarse_picture_still_shown_is_retried_slowly_and_one_unseen_is_released() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let mut h = Harness::new();
        let t0 = Instant::now();
        let (ours, gone) = (Uuid::from_u128(0x5453_0004), Uuid::from_u128(0x5453_0005));
        for image in [ours, gone] {
            h.textures.test_ui_image(image, Some((256, 256)));
        }
        let picture = h.handle(ours, 32, true, t0);
        let _unseen = h.handle(gone, 32, true, t0);
        let deadline = t0 + UI_FOLLOWED;
        // ours is drawn every frame (marked used), the other one not since t0
        h.cache.used(&ours, deadline);
        h.refine(deadline);
        assert_eq!(h.coarse[&ours].slow, Some(deadline + UI_SLOW_RETRY), "still shown: slow retries");
        assert!(!h.coarse.contains_key(&gone), "no longer shown: let go");
        // between two retries the UI size is renewed (the streamer halves it)
        h.textures.recompute_wants();
        h.textures.recompute_wants();
        h.cache.used(&ours, deadline + SECOND);
        h.refine(deadline + SECOND);
        assert_eq!(h.textures.test_ui_demand(&ours).0, 256.0);
        assert_eq!(h.coarse[&ours].slow, Some(deadline + UI_SLOW_RETRY), "no decode asked yet");
        // the retry is due: asked, and the next one paced
        let due = deadline + UI_SLOW_RETRY;
        h.cache.used(&ours, due);
        h.refine(due);
        assert_eq!(h.coarse[&ours].slow, Some(due + UI_SLOW_RETRY));
        // much later, a finer copy: taken at once, the follow fast again
        let late = t0 + 20 * UI_FOLLOWED;
        h.cache.used(&ours, late);
        h.textures.test_ui_copy(ours, 128, 128);
        let taken = h.refine(late);
        assert!(taken.len() == 1 && taken[0].picture);
        assert_eq!(picture.size(), [128, 128]);
        assert_eq!(h.coarse[&ours].slow, None);
        assert_eq!(h.coarse[&ours].until, late + UI_FOLLOWED);
    }
}
