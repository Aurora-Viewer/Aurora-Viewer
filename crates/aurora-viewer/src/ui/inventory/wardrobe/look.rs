//! The picture of a worn item drawn from the user's own avatar as it looks
//! now, framed on the part the item covers (`world::wardrobe::look`).
//! Aurora's own; the Legacy Viewer has no Wardrobe. The app builds the
//! avatar's framings off the frame thread (`app/wardrobe.rs`,
//! `wardrobe_look_tick`) while a worn card is on screen; the cards draw them
//! through the GPU preview pass, without a readback. Every card of one
//! framing and size shares one drawing.
//!
//! The look is also kept: once a look has stayed the same for a moment,
//! each worn item's framing is drawn once more offscreen, read back without
//! waiting for the GPU (`aurora_render::preview::capture`) and saved as the
//! item's picture (`Binding::auto_picture`), in the account's picture
//! folder like the pictures the user chooses. Nothing is uploaded. The item
//! shows it once it is taken off.

use super::pictures;
use crate::world::wardrobe::{self, categories::Tag, look::Shot};
use aurora_render::preview::{Captured, Model, View};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The avatar's framings, built together from one look.
pub type Looks = HashMap<Shot, Arc<Model>>;

/// A look is kept once it has not changed for this long: the bakes and
/// textures of a fresh outfit arrive over a few seconds.
const SETTLE: Duration = Duration::from_secs(4);

#[derive(Default)]
pub struct Live {
    /// The framings of the look built last, the key of that look and when
    /// it arrived.
    pub looks: Option<Arc<Looks>>,
    key: u64,
    since: Option<Instant>,
    /// When the app last found the look built still matching the avatar.
    confirmed: Option<Instant>,
    /// What was worn at the last call of `keep`, and when that was: a
    /// change of what is worn, or the Wardrobe opened again, waits for the
    /// look to settle anew.
    worn_hash: u64,
    last_keep: Option<Instant>,
    fresh_from: Option<Instant>,
    /// The setting (`Preferences::look`), copied each frame.
    pub enabled: bool,
    /// A worn card asked for a picture this frame: the app keeps the look
    /// up to date while it does.
    wanted: Cell<bool>,
    /// The look each item's picture was kept from, this session, and its
    /// framing: a new category can frame it elsewhere.
    kept: HashMap<Uuid, (u64, Shot)>,
    /// The items whose picture could not be drawn or saved: tried again.
    failed: HashMap<Uuid, Failed>,
    keeping: Option<(Subject, Keeping)>,
}

/// What a picture being kept is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Subject {
    item: Uuid,
    key: u64,
    shot: Shot,
}

/// A frame can be skipped or refused, a disk busy: a few tries, further and
/// further apart, before the look is given up.
#[derive(Clone, Copy)]
struct Failed {
    of: Subject,
    tries: u32,
    next: Instant,
}

const TRIES: u32 = 4;
const TRY_AGAIN: Duration = Duration::from_secs(5);

/// The picture of one item on its way to its file.
enum Keeping {
    Drawing(std::sync::mpsc::Receiver<Option<Captured>>),
    Saving(pictures::SaveJob),
}

impl Live {
    fn done(&mut self, of: Subject) {
        self.kept.insert(of.item, (of.key, of.shot));
        self.failed.remove(&of.item);
    }

    /// `of` was not drawn or not saved: tried again later.
    fn missed(&mut self, of: Subject, now: Instant) {
        let tries = self
            .failed
            .get(&of.item)
            .filter(|failed| failed.of == of)
            .map_or(0, |failed| failed.tries)
            + 1;
        self.failed.insert(
            of.item,
            Failed {
                of,
                tries,
                next: now + TRY_AGAIN * tries,
            },
        );
    }

    /// The picture of `of` is still to be kept, and may be tried now.
    fn due(&self, of: Subject, now: Instant) -> bool {
        self.kept.get(&of.item) != Some(&(of.key, of.shot))
            && self
                .failed
                .get(&of.item)
                .is_none_or(|failed| failed.of != of || (failed.tries < TRIES && now >= failed.next))
    }

    /// Read and cleared by the app once a frame.
    pub fn take_wanted(&self) -> bool {
        self.wanted.replace(false)
    }

    /// A new look was built: returns the one it replaces.
    pub fn arrived(&mut self, looks: Looks, key: u64) -> Option<Arc<Looks>> {
        self.key = key;
        self.since = Some(Instant::now());
        self.confirmed = self.since;
        self.looks.replace(Arc::new(looks))
    }

    /// The app checked the avatar: the look built is still its look.
    pub fn confirm(&mut self) {
        self.confirmed = Some(Instant::now());
    }

    /// Once a frame while the Wardrobe shows: keeps the look of the worn
    /// items whose picture was not kept from it yet, one at a time.
    pub fn keep(&mut self, ctx: &egui::Context, p: &crate::theme::Palette, worn: &[(Uuid, Option<Tag>)]) {
        // the look stays up to date while something worn is listed, in
        // sight or not
        if self.enabled && !worn.is_empty() {
            self.wanted.set(true);
        }
        let now = Instant::now();
        let worn_hash = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&worn.iter().map(|(item, _)| item).collect::<Vec<_>>(), &mut hasher);
            std::hash::Hasher::finish(&hasher)
        };
        let reopened = self.last_keep.is_none_or(|at| now.duration_since(at) > Duration::from_secs(2));
        if reopened || worn_hash != self.worn_hash {
            self.fresh_from = Some(now);
        }
        self.worn_hash = worn_hash;
        self.last_keep = Some(now);
        match self.keeping.take() {
            Some((of, Keeping::Drawing(answer))) => match answer.try_recv() {
                Ok(captured) => {
                    match captured.and_then(|c| image::RgbaImage::from_raw(c.size[0], c.size[1], c.rgba)) {
                        Some(image) => self.keeping = Some((of, Keeping::Saving(pictures::save_kept(ctx, image)))),
                        // not drawn (a skipped or refused frame, a lost device…)
                        None => self.missed(of, now),
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.missed(of, now),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.keeping = Some((of, Keeping::Drawing(answer)));
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
            },
            Some((of, Keeping::Saving(job))) => match job.try_recv() {
                Ok(Ok(name)) => {
                    self.done(of);
                    log::info!(
                        "Wardrobe: kept the look of a worn item ({} items kept this session)",
                        self.kept.len()
                    );
                    set_kept(of.item, name);
                }
                Ok(Err(error)) => {
                    log::warn!("Cannot keep the look of a Wardrobe item: {error}");
                    self.missed(of, now);
                }
                Err(crossbeam_channel::TryRecvError::Empty) => self.keeping = Some((of, Keeping::Saving(job))),
                Err(crossbeam_channel::TryRecvError::Disconnected) => self.missed(of, now),
            },
            None => {}
        }
        if self.keeping.is_some() || !self.enabled {
            return;
        }
        let (Some(looks), Some(since)) = (&self.looks, self.since) else {
            return;
        };
        // the look has stayed the same since it arrived, since what is worn
        // last changed and since the Wardrobe opened, and the app found it
        // current after that: a hair just put on has rezzed by then
        let settled_from = self.fresh_from.map_or(since, |fresh| fresh.max(since));
        let wait = SETTLE.saturating_sub(now.saturating_duration_since(settled_from));
        if !wait.is_zero() || self.confirmed.is_none_or(|at| at < settled_from + SETTLE) {
            // frames keep coming while it waits: a gap of frames reads as
            // the Wardrobe opened again
            ctx.request_repaint_after(Duration::from_millis(250));
            return;
        }
        let key = self.key;
        let next = worn.iter().find_map(|(item, tag)| {
            let of = Subject {
                item: *item,
                key,
                shot: Shot::of(tag.as_ref())?,
            };
            self.due(of, now).then_some(of)
        });
        let Some(of) = next else {
            return;
        };
        let Some(model) = looks.get(&of.shot).cloned() else {
            self.done(of);
            return;
        };
        let answer = aurora_render::preview::capture(model, view(of.shot, p), pictures::SIDE);
        self.keeping = Some((of, Keeping::Drawing(answer)));
        ctx.request_repaint();
    }
}

/// How a framing is seen, on the screen and in a kept picture.
fn view(shot: Shot, p: &crate::theme::Palette) -> View {
    let aim = shot.aim();
    View {
        yaw: aim.yaw,
        pitch: 0.05,
        distance: aim.distance,
        background: p.raised.to_normalized_gamma_f32(),
        ambient: [0.42; 3],
        ..Default::default()
    }
}

/// The item's kept look is the new file; the one it replaces is deleted
/// when no item shows it any more and no undo can bring it back. An item
/// taken out of the Wardrobe while its look was being kept stays out.
fn set_kept(item: Uuid, name: String) {
    let discard = wardrobe::with(|shared| {
        let Some(entry) = shared.wardrobe.entry(item) else {
            return (!shared.wardrobe.picture_in_use(&name)).then_some(name);
        };
        // the same look as last time: nothing to save
        if entry.binding.auto_picture.as_deref() == Some(name.as_str()) {
            return None;
        }
        let old = shared.wardrobe.change(false, |txn| txn.binding(item).auto_picture.replace(name));
        old.filter(|old| !shared.wardrobe.picture_in_use(old))
    });
    if let Some(name) = discard {
        pictures::discard(pictures::Kind::Item, &name);
    }
}

/// Draws the look of a worn item in `rect`. Returns false when there is
/// nothing to draw yet (the look is being built, or the item is a HUD).
pub fn paint(ui: &egui::Ui, p: &crate::theme::Palette, rect: egui::Rect, tag: Option<&Tag>, live: &Live) -> bool {
    if !live.enabled {
        return false;
    }
    let Some(shot) = Shot::of(tag) else {
        return false;
    };
    live.wanted.set(true);
    let Some(model) = live.looks.as_ref().and_then(|looks| looks.get(&shot)).cloned() else {
        return false;
    };
    // one drawing per framing and size in pixels, as the target is sized:
    // the cards of a grid share it, and a card between two sizes (a
    // selection settling) never resizes the others' target
    let ppp = ui.ctx().pixels_per_point();
    let size = ((rect.width() * ppp).ceil() as i32, (rect.height() * ppp).ceil() as i32);
    let id = egui::Id::unique(("wardrobe-look", shot, size));
    aurora_render::preview::paint_in(ui.painter(), rect, id, model, view(shot, p));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_that_failed_is_tried_again_and_a_new_framing_is_kept_too() {
        let mut live = Live::default();
        let now = Instant::now();
        let shots = crate::world::wardrobe::look::SHOTS;
        let of = Subject {
            item: Uuid::from_u128(1),
            key: 7,
            shot: shots[0],
        };
        assert!(live.due(of, now));
        // a skipped frame: not now, but soon
        live.missed(of, now);
        assert!(!live.due(of, now) && live.due(of, now + TRY_AGAIN));
        for _ in 1..TRIES {
            live.missed(of, now);
        }
        assert!(!live.due(of, now + Duration::from_secs(3600)), "given up in the end");
        // another look starts afresh
        assert!(live.due(Subject { key: 8, ..of }, now));
        live.done(of);
        assert!(!live.due(of, now));
        // a new category frames the same look elsewhere
        assert!(live.due(Subject { shot: shots[1], ..of }, now));
    }
}
