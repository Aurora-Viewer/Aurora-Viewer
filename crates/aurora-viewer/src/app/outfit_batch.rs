//! The outfits' batch portraits on the app's side (Fider #447): the window
//! is `ui::appearance::batch`, the photo the auto portrait's
//! (`app::outfit_portrait`, a session without its window).
//!
//! Started by a click, the batch takes the outfits ticked one by one: it
//! wears the outfit the way the gallery's Replace does (the same outfit
//! write, nothing more), waits until it has really loaded (the write done,
//! the Current Outfit linking it, every item worn, a new appearance, our
//! avatar shown in its new look, all of it for a moment), frames it, takes
//! the photo and saves it as the outfit's free picture, then moves to the
//! next. An outfit that does not load in time is skipped, or photographed
//! as it is once our avatar is drawn in it, and the window says how many
//! items were missing. Two outfit changes are always at least `MIN_GAP`
//! apart, as a person clicking would be. Pause holds the next outfit and
//! the next photo; Stop, the window's X or the end put the starting outfit
//! back. Outfits RLVa locks are not offered and skipped if locked since.
//!
//! The paid HD pictures, when ticked: the total for the outfits chosen
//! (count × the texture upload price) is confirmed once at Start against
//! the balance, like the auto portrait's single picture; each photo taken
//! then goes the auto portrait's way (`outfit_hd`), paid as it is sent, so
//! an outfit skipped costs nothing.

use super::App;
use crate::snapshot::portrait::{self, HdOffer, PortraitSettings};
use crate::ui::appearance::batch as window;
use crate::world::appearance as model;
use std::collections::HashSet;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The least time between two outfit changes.
const MIN_GAP: Duration = Duration::from_secs(5);
/// How long the outfit must look loaded before its photo (a texture or a
/// layer arriving late resets it).
const SETTLE: Duration = Duration::from_secs(2);
/// After this long, an outfit worn and drawn is photographed as it is, one
/// that is not is skipped.
pub(super) const LOAD_LIMIT: Duration = Duration::from_secs(60);
/// The camera's framing (`outfit_portrait::REFRAME`) and a moment to hold
/// still before the photo.
const FRAME_WAIT: Duration = Duration::from_millis(2000);
/// A photo that never came back.
const SHOT_LIMIT: Duration = Duration::from_secs(20);
/// Putting the starting outfit back.
const RESTORE_LIMIT: Duration = Duration::from_secs(60);
/// The loading's signals are read this often (our avatar's prims and
/// textures are walked for them).
const CHECK_EVERY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq)]
enum State {
    Waiting,
    Loading {
        since: Instant,
        /// The outfit write is sent (or none was needed: `wore` false).
        sent: bool,
        wore: bool,
        /// The adjustment interval has finished and the outfit is settling again.
        adjusted: bool,
        /// Our appearance's COF version before the change.
        cof: i32,
        ready_since: Option<Instant>,
        /// One-time skeleton cleanup for this entry already done.
        skeleton_reset: bool,
        /// After a timeout-path skeleton reset, do not Shoot before this.
        shoot_after: Option<Instant>,
        worn: usize,
        total: usize,
    },
    Framing {
        until: Instant,
        missing: usize,
    },
    Adjusting {
        until: Instant,
        missing: usize,
        wore: bool,
        cof: i32,
        /// Carried from Loading so the post-adjustment pass never resets again.
        skeleton_reset: bool,
    },
    Shooting {
        since: Instant,
        missing: usize,
    },
    Saving {
        missing: usize,
    },
    Done {
        missing: usize,
    },
    NotDone,
    Skipped(window::Skip),
    Failed(String),
}

impl State {
    fn finished(&self) -> bool {
        matches!(self, State::Done { .. } | State::NotDone | State::Skipped(_) | State::Failed(_))
    }

    /// What is worn is compared with what was framed now: just before the
    /// photo is asked for, then every frame until it is taken, since what
    /// comes on and off again in between may be in it. (While the camera is
    /// framed nothing is taken yet: only how it ends counts.)
    fn look_read(&self, now: Instant, paused: bool) -> bool {
        match self {
            State::Framing { until, .. } => now >= *until && !paused,
            State::Shooting { .. } => true,
            _ => false,
        }
    }
}

struct Entry {
    outfit: Uuid,
    chosen: bool,
    had_picture: bool,
    locked: bool,
    empty: bool,
    state: State,
    /// The photo taken.
    picture: Option<egui::TextureHandle>,
}

impl Entry {
    /// RLVa locks and empty outfits are never ticked.
    fn selectable(&self) -> bool {
        !self.locked && !self.empty
    }
}

/// Where putting the starting outfit back stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restore {
    /// The outfit to wear again.
    Outfit,
    /// The outfit sent.
    OutfitSent,
    /// The body parts worn at the start sent too: an outfit without one
    /// keeps those of the last outfit photographed (the gallery's Replace
    /// swaps body parts only for those it holds).
    PartsSent,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Setup,
    Running { paused: bool },
    Restoring { since: Instant, step: Restore },
    Finished { restored: bool },
}

pub(super) struct Batch {
    entries: Vec<Entry>,
    phase: Phase,
    settings: PortraitSettings,
    /// The folder of My Outfits the showcase was filtered to.
    folder: Option<Uuid>,
    /// The outfit worn at the start, put back at the end, and its body
    /// parts.
    start: Option<Uuid>,
    start_parts: Vec<Uuid>,
    last_wear: Option<Instant>,
    /// An old-style outfit has no base link to tell it is worn: the Current
    /// Outfit's link targets as its own wear left them (`old_style_worn`).
    old_style_worn: Option<(Uuid, Vec<Uuid>)>,
    /// The batch's last wear, followed through the answers of outfit
    /// changes (`outfit_batch_answered`): only its own answer, with no other
    /// outfit change answered after it, may record `old_style_worn`.
    wear: OwnWear,
    /// The old-style outfit already worn again once after another change
    /// superseded its wear: a second time (a script that answers every
    /// outfit change with its own, say) it is left to `LOAD_LIMIT`.
    rewore: Option<Uuid>,
    /// What was worn as the outfit's wear was sent: what it keeps on (locked
    /// items, a body part it has none of) comes from there, anything else
    /// that is not the outfit's came on since (`came_on`).
    before: HashSet<Uuid>,
    /// What was worn as the framing began (`look_changed`).
    framed: HashSet<Uuid>,
    /// The loading's signals last read.
    checked: Option<Instant>,
    open: bool,
    /// Start waits for the HD pictures' total to be confirmed.
    hd_confirm: Option<i32>,
    /// The HD pictures confirmed at the start: their side and the price of
    /// each.
    hd: Option<(u32, i32)>,
}

/// What tells that an outfit has loaded.
#[derive(Debug, Clone, Copy, Default)]
struct Signals {
    /// The outfit write is still under way.
    pending: bool,
    /// The Current Outfit links this outfit.
    worn_base: bool,
    /// The outfit's body parts, clothes and objects worn, of `total`.
    worn: usize,
    total: usize,
    /// Something that is not the outfit's came on since its wear.
    extra: bool,
    /// Our avatar is drawn in its new look (`Scene::own_look_complete`).
    look_complete: bool,
    /// The simulator sent the appearance of the new outfit (or we bake it
    /// ourselves, or no change was needed).
    appearance_new: bool,
}

impl Signals {
    fn loaded(&self) -> bool {
        !self.pending && self.worn_base && self.worn >= self.total && !self.extra && self.look_complete && self.appearance_new
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Load {
    Wait,
    /// Photographed, with this many items not worn.
    Shoot(usize),
    TooLong,
}

/// The outfit's loading, `waited` after its change, loaded for `settled`.
fn load_step(s: &Signals, waited: Duration, settled: Option<Duration>) -> Load {
    if s.loaded() {
        return if settled.is_some_and(|d| d >= SETTLE) {
            Load::Shoot(0)
        } else {
            Load::Wait
        };
    }
    if waited < LOAD_LIMIT {
        return Load::Wait;
    }
    if !s.pending && s.worn_base && !s.extra && s.look_complete {
        Load::Shoot(s.total.saturating_sub(s.worn))
    } else {
        Load::TooLong
    }
}

/// The Current Outfit's link targets, sorted.
fn cof_targets(inv: &crate::world::inventory::Inventory) -> Vec<Uuid> {
    let mut targets: Vec<Uuid> = model::cof(inv)
        .map(|cof| {
            model::folder_links(inv, cof)
                .into_iter()
                .filter(|l| !l.folder)
                .map(|l| l.target)
                .collect()
        })
        .unwrap_or_default();
    targets.sort_unstable();
    targets.dedup();
    targets
}

/// Whether `outfit` is the one worn, followed from its own wear (`done`:
/// `OwnWear::done`, no attachment link still under way). An outfit folder
/// has its base link; an old-style outfit gets none (updateCOF links the
/// base outfit for an outfit folder only): it is worn while the Current
/// Outfit is as its own answered wear left it (`old_style_worn`). For the
/// batch portraits and the auto portrait's window.
pub(super) fn wear_shows(
    inv: &crate::world::inventory::Inventory,
    record: &mut Option<(Uuid, Vec<Uuid>)>,
    outfit: Uuid,
    done: bool,
) -> bool {
    model::base(inv) == Some(outfit)
        || (crate::world::outfit_folders::old_style_outfit(inv, outfit)
            && old_style_worn(record, outfit, &wearables(inv, outfit), cof_targets(inv), done))
}

/// Whether the old-style `outfit` is still worn as its own wear left it,
/// once that wear is `done` (its own answer without an error, and no other
/// outfit change answered since: `OwnWear::done`). The first answer
/// that links its items records the Current Outfit's `targets`; a later
/// change of them (another outfit worn meanwhile) means its portrait would
/// show something else. Links added to the outfit's own items are its wear
/// still arriving (an attachment is linked once it is worn,
/// `defer_attachment_links`): they join the record. A link that is not the
/// outfit's (something it kept on) may go, and leaves the record: nothing of
/// the outfit changed, and it coming back is a change like any other.
fn old_style_worn(record: &mut Option<(Uuid, Vec<Uuid>)>, outfit: Uuid, wearables: &[Uuid], targets: Vec<Uuid>, done: bool) -> bool {
    if !done {
        return false;
    }
    match record {
        Some((id, recorded)) if *id == outfit => {
            let same = recorded.iter().all(|t| targets.binary_search(t).is_ok() || !wearables.contains(t))
                && targets.iter().all(|t| recorded.binary_search(t).is_ok() || wearables.contains(t));
            if same {
                *recorded = targets;
            }
            same
        }
        _ if wearables.iter().any(|w| targets.binary_search(w).is_ok()) => {
            *record = Some((outfit, targets));
            true
        }
        _ => false,
    }
}

/// The own wear of the batch, or of the auto portrait's window, as the
/// answers of outfit changes come back. Every
/// change of the Current Outfit made through the Appearance window, the
/// inventory or RLVa is one request answered by `NetEvent::OutfitUpdated`,
/// one at a time (`AppearanceUi::pending`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct OwnWear {
    /// The request of the batch's last wear; none before it is sent, or
    /// when the demo answered it at once.
    request: Option<Uuid>,
    /// Its own answer came back without an error.
    answered: bool,
    /// Another outfit change was answered after it: the Current Outfit is no
    /// longer as the batch's wear left it, so an old-style outfit, which has
    /// no base link to tell, is worn again rather than recorded from the
    /// other change (it can share a wearable, and the portrait would show
    /// that other look).
    superseded: bool,
}

impl OwnWear {
    /// The wear sent as `request`; none and not `refused` when the demo
    /// answered it before `pending` was read.
    pub(super) fn sent(request: Option<Uuid>, refused: bool) -> Self {
        Self {
            request,
            answered: request.is_none() && !refused,
            superseded: false,
        }
    }

    /// An outfit change's answer, `ok` without an error.
    pub(super) fn answer(&mut self, request: Uuid, ok: bool) {
        if self.request == Some(request) {
            self.answered = ok;
        } else if self.request.is_some() || self.answered {
            *self = Self {
                superseded: true,
                ..Self::default()
            };
        }
    }

    /// The Current Outfit is as the batch's own wear left it (its attachment
    /// links aside, which `old_style_worn`'s caller waits for).
    pub(super) fn done(&self) -> bool {
        self.answered && !self.superseded
    }
}

/// A portrait under way whose look may no longer be the outfit's: what is
/// worn `changed` since the framing (`look_changed`), or, for an old-style
/// outfit, which has no base link to tell, another outfit change was
/// answered after its wear (`OwnWear::superseded`). It is worn again
/// (`Some(true)`), once; the second time it is skipped (`Some(false)`), as
/// `LOAD_LIMIT` would in Loading.
fn portrait_superseded(old_style: bool, superseded: bool, changed: bool, rewore: bool) -> Option<bool> {
    (changed || (old_style && superseded)).then_some(!rewore)
}

/// Something worn is neither the outfit's nor was worn `before`: it came on
/// since, by hand or by a script.
fn came_on(worn: &HashSet<Uuid>, items: &[Uuid], before: &HashSet<Uuid>) -> bool {
    worn.iter().any(|id| !before.contains(id) && !items.contains(id))
}

/// What is worn is no longer what was `framed`: something that is not the
/// outfit's came on, or an item of the outfit came off. An item of the
/// outfit arriving late, or one of the last outfit still coming off, brings
/// the look closer to the outfit: neither counts.
fn look_changed(worn: &HashSet<Uuid>, items: &[Uuid], framed: &HashSet<Uuid>) -> bool {
    came_on(worn, items, framed) || items.iter().any(|id| framed.contains(id) && !worn.contains(id))
}

/// What our avatar wears that shows: the Current Outfit's links hold
/// gestures too, which an outfit's `wearables` leave out. An attachment
/// whose item the inventory does not know (a temporary one) counts.
fn worn_shown(world: &crate::world::World) -> HashSet<Uuid> {
    let mut worn = crate::ui::appearance::items::worn_items(world);
    worn.retain(|id| world.inventory.items.get(id).is_none_or(|it| matches!(it.asset_type, 5 | 6 | 13)));
    worn
}

/// Why the batch does not wear `outfit`, if it does not (`allowed`: RLVa
/// lets the folder be worn). Read as its turn comes, and again until its
/// wear is sent, which can be a while later (another change under way, its
/// items still loading): it may have been deleted, or left with too few
/// items to be an old-style outfit, and the starting outfit is not taken off
/// for a folder the batch could not save a picture in. The Appearance
/// window's own Wear keeps its wider rule.
fn wear_refusal(inv: &crate::world::inventory::Inventory, outfit: Uuid, allowed: bool) -> Option<window::Skip> {
    if !crate::world::outfit_folders::takes_picture(inv, outfit) {
        Some(window::Skip::Gone)
    } else if !allowed {
        Some(window::Skip::Locked)
    } else if model::complete(inv, outfit) && wearables(inv, outfit).is_empty() {
        Some(window::Skip::Empty)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WearStep {
    Send,
    Wait,
    Skip(window::Skip),
}

/// The wear of an outfit whose turn came `waited` ago: sent once `ready`,
/// never once it is refused (`wear_refusal`).
fn wear_step(refusal: Option<window::Skip>, ready: bool, waited: Duration) -> WearStep {
    match refusal {
        Some(skip) => WearStep::Skip(skip),
        None if ready => WearStep::Send,
        None if waited >= LOAD_LIMIT => WearStep::Skip(window::Skip::Slow(LOAD_LIMIT.as_secs())),
        None => WearStep::Wait,
    }
}

/// Stop: what is left of the outfits chosen is not done. A picture on its
/// way keeps its row until it is saved or refused (`picture_ended`).
fn stop_entries(entries: &mut [Entry]) {
    for e in entries.iter_mut().filter(|e| e.chosen) {
        if !e.state.finished() && !matches!(e.state, State::Saving { .. }) {
            e.state = State::NotDone;
        }
    }
}

/// The outfit's picture on its way is saved, or was not (`error`): only one
/// is at a time (`ImageJobs::outfit`).
fn picture_ended(entries: &mut [Entry], error: Option<&str>) {
    for e in entries {
        if let State::Saving { missing } = e.state {
            log::info!("outfit batch: picture of {}: {}", e.outfit, error.unwrap_or("saved"));
            e.state = match error {
                None => State::Done { missing },
                Some(error) => State::Failed(error.to_owned()),
            };
        }
    }
}

/// Whether the one-time skeleton cleanup runs for this outfit entry.
///
/// `trigger` is true the first time the look reports loaded, or when a
/// timeout portrait is about to be accepted. `wore` must be true too: an
/// already-worn outfit (`AlreadyWorn`, `wore` false) never changed the look,
/// so clearing the held pose would leave restore with nothing to put back.
/// Once `skeleton_reset` is true, never again: a readiness flicker
/// (`loaded` dropping then rising) and the post-adjustment pass must not
/// clear the pose a second time.
///
/// Timing (not at wear-send):
/// - A refused wear never triggers, so the pose is left alone.
/// - An already-worn outfit never triggers: no wear was sent.
/// - By the time the look is ready, the outgoing outfit's attachments are
///   gone and their deformer animations have stopped; resetting at send
///   time let those still-running deformers write offsets back onto the
///   cleared skeleton before detach.
/// - The incoming outfit's deformers are still playing: `reset_skeleton`
///   with animations kept on clears the held pose only, and they re-apply
///   during SETTLE before the shot.
/// - A timeout portrait (attachments never arrived, `load_step` still
///   accepts a Shoot) needs the same one-time cleanup, then SETTLE via
///   `shoot_after`, so leftover outgoing deformer offsets are not saved.
fn should_reset_skeleton_once(skeleton_reset: bool, adjusted: bool, wore: bool, trigger: bool) -> bool {
    !skeleton_reset && !adjusted && wore && trigger
}

/// Whether a timeout Shoot must wait for `shoot_after` after the one-time
/// skeleton cleanup before the portrait is framed.
fn should_wait_for_timeout_settle(shoot_after: Option<Instant>, now: Instant) -> bool {
    shoot_after.is_some_and(|t| now < t)
}

/// Whether the skeleton is reset when the batch puts the user's starting
/// outfit back successfully. Same idea as the batch path: only once the
/// original base (and body parts) are worn again, so the last batch
/// outfit's deformers are gone and the restored outfit's still-running ones
/// re-apply on a clean skeleton.
///
/// Clear stopped-deformer shape offsets once restore finishes with the
/// starting outfit and body parts back after a restore wear was sent.
///
/// Runs on both success (`restored: true`) and a late finish where the look
/// never became ready (`restored: false` past `RESTORE_LIMIT`): either way
/// the avatar is wearing the start again and outgoing deformers must leave
/// a clean skeleton. Skipped when restore is still running, the start is not
/// back, body parts are incomplete, or nothing was restored with a wear
/// (a refused batch wear, or a run that never left the starting outfit).
fn should_reset_skeleton_after_restore(finished: bool, back: bool, parts_back: bool, restore_wear_sent: bool) -> bool {
    finished && back && parts_back && restore_wear_sent
}

/// Whether restore may finish and clear the skeleton: the outfit write is
/// idle, attachment links are done, and our avatar is drawn in the restored
/// look. Finishing earlier left outgoing batch deformers still writing.
fn restore_look_ready(pending: bool, linking: bool, look_complete: bool) -> bool {
    !pending && !linking && look_complete
}

/// Next restore phase from the settled flags.
///
/// When the starting outfit and body parts are back but the drawn look is
/// not ready yet, `late` must win over waiting: otherwise restore past
/// `RESTORE_LIMIT` never leaves `Phase::Restoring` and Stop/Close cannot
/// cancel. Success (`look_ready`) still wins over the deadline.
fn restore_phase_decision(
    has_start: bool,
    back: bool,
    parts_back: bool,
    look_ready: bool,
    pending: bool,
    late: bool,
    step: Restore,
    due: bool,
    since: Instant,
) -> Option<Phase> {
    match step {
        _ if !has_start => Some(Phase::Finished { restored: false }),
        _ if back && parts_back && look_ready => Some(Phase::Finished { restored: true }),
        // Past RESTORE_LIMIT: finish without the look so Stop/Close can leave
        // Phase::Restoring. Must run before the wait arm below.
        _ if late => Some(Phase::Finished { restored: false }),
        // Still on the starting outfit (or restore wear answered) but
        // attachments / the drawn look are not settled yet: wait.
        _ if back && parts_back && !pending => None,
        // Already wearing the start outfit with nothing to send: do not
        // wear it again while waiting on look_ready above.
        Restore::Outfit if back && parts_back => None,
        Restore::Outfit => due.then_some(Phase::Restoring {
            since,
            step: Restore::OutfitSent,
        }),
        Restore::OutfitSent if pending => None,
        Restore::OutfitSent if !back => Some(Phase::Finished { restored: false }),
        Restore::OutfitSent => due.then_some(Phase::Restoring {
            since,
            step: Restore::PartsSent,
        }),
        Restore::PartsSent if pending => None,
        // (a body part RLVa holds, or gone since)
        Restore::PartsSent => Some(Phase::Finished { restored: false }),
    }
}

/// An outfit change may be sent.
fn wear_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= MIN_GAP)
}

enum LoadedNext {
    Wait,
    Frame,
    Adjust { until: Instant },
}

/// The next state after an outfit has settled, before the studio starts.
fn loaded_next(wait: Duration, now: Instant, paused: bool, photo_busy: bool) -> LoadedNext {
    if paused || photo_busy {
        LoadedNext::Wait
    } else if wait.is_zero() {
        LoadedNext::Frame
    } else {
        LoadedNext::Adjust { until: now + wait }
    }
}

/// The adjustment may finish only while the batch is running and no photo
/// job is already under way.
fn adjustment_done(until: Instant, now: Instant, paused: bool, photo_busy: bool) -> bool {
    now >= until && !paused && !photo_busy
}

/// The outfits in the showcase's order, the one worn first (no change for
/// it), each once.
fn order(outfits: &[Uuid], start: Option<Uuid>) -> Vec<Uuid> {
    let mut seen = HashSet::new();
    start
        .filter(|id| outfits.contains(id))
        .into_iter()
        .chain(outfits.iter().copied())
        .filter(|id| seen.insert(*id))
        .collect()
}

/// Whether the opening choice ticks this outfit: no picture yet, and one
/// the batch can wear.
fn chosen_by_default(e: &Entry) -> bool {
    !e.had_picture && e.selectable()
}

/// "All outfits": every outfit the batch can wear ticked, or none.
fn set_all(entries: &mut [Entry], on: bool) {
    for e in entries.iter_mut().filter(|e| e.selectable()) {
        e.chosen = on;
    }
}

/// "Without picture": back to the opening choice.
fn select_missing(entries: &mut [Entry]) {
    for e in entries.iter_mut() {
        e.chosen = chosen_by_default(e);
    }
}

fn at_default(entries: &[Entry]) -> bool {
    entries.iter().all(|e| e.chosen == chosen_by_default(e))
}

/// The next outfit to photograph.
fn next(entries: &[Entry]) -> Option<usize> {
    entries.iter().position(|e| e.chosen && !e.state.finished())
}

/// The body parts the Current Outfit links, in order.
fn body_parts(inv: &crate::world::inventory::Inventory) -> Vec<Uuid> {
    let mut parts: Vec<Uuid> = model::cof(inv)
        .map(|cof| model::folder_links(inv, cof))
        .unwrap_or_default()
        .into_iter()
        .filter(|l| !l.folder && inv.items.get(&l.target).is_some_and(|it| it.asset_type == 13))
        .map(|l| l.target)
        .collect();
    parts.sort_unstable();
    parts.dedup();
    parts
}

/// The items an outfit puts on: its body parts, clothes and objects.
fn wearables(inv: &crate::world::inventory::Inventory, outfit: Uuid) -> Vec<Uuid> {
    model::usable_links(inv, outfit)
        .into_iter()
        .filter(|l| !l.folder && inv.items.get(&l.target).is_some_and(|it| matches!(it.asset_type, 5 | 6 | 13)))
        .map(|l| l.target)
        .collect()
}

impl App {
    /// The batch portraits' window over these outfits (ours, in the
    /// showcase's order), chosen from `folder` when the showcase was
    /// filtered to one; the one running is brought back.
    pub(super) fn open_outfit_batch(&mut self, outfits: Vec<Uuid>, folder: Option<Uuid>) {
        if let Some(b) = &mut self.outfit_batch
            && matches!(b.phase, Phase::Running { .. } | Phase::Restoring { .. })
        {
            b.open = true;
            crate::ui::widgets::open_floater(&self.egui_ctx, window::WINDOW, &mut true);
            return;
        }
        let inv = &self.world.inventory;
        let locks = self.world.rlva_wear_locks();
        let start = model::base(inv);
        let mut entries: Vec<Entry> = order(&outfits, start)
            .into_iter()
            .filter(|id| inv.folders.contains_key(id))
            .map(|outfit| {
                let had_picture = !model::outfit_image(inv, outfit).is_nil();
                let locked = !locks.folder_allows(outfit, true);
                let empty = wearables(inv, outfit).is_empty() && model::complete(inv, outfit);
                Entry {
                    outfit,
                    chosen: false,
                    had_picture,
                    locked,
                    empty,
                    state: State::Waiting,
                    picture: None,
                }
            })
            .collect();
        select_missing(&mut entries);
        let folder = folder.filter(|id| crate::world::outfit_folders::is_group(inv, *id));
        log::info!(
            "outfit batch: opened over {} outfits{}, {} without a picture",
            entries.len(),
            folder.map(|id| format!(" of the folder {id}")).unwrap_or_default(),
            entries.iter().filter(|e| e.chosen).count()
        );
        self.outfit_batch = Some(Batch {
            entries,
            phase: Phase::Setup,
            settings: PortraitSettings::opening(&self.settings.outfit_portrait),
            folder,
            start,
            start_parts: Vec::new(),
            last_wear: None,
            old_style_worn: None,
            wear: OwnWear::default(),
            rewore: None,
            before: HashSet::new(),
            framed: HashSet::new(),
            checked: None,
            open: true,
            hd_confirm: None,
            hd: None,
        });
        crate::ui::widgets::open_floater(&self.egui_ctx, window::WINDOW, &mut true);
    }

    /// Why Start is not offered now.
    fn outfit_batch_blocked(&self) -> Option<window::Blocked> {
        let inv = &self.world.inventory;
        if model::base(inv).is_none() {
            Some(window::Blocked::NoStart)
        } else if model::dirty(inv) {
            Some(window::Blocked::Unsaved)
        } else {
            None
        }
    }

    /// The HD pictures for the outfits ticked: (the side, the price of
    /// each, the total's offer against the balance).
    fn outfit_batch_hd_offer(&self) -> Option<(u32, Option<i32>, HdOffer)> {
        let b = self.outfit_batch.as_ref()?;
        let side = b.settings.hd_side.side();
        let each = self.outfit_hd_price(side);
        let count = b.entries.iter().filter(|e| e.chosen).count();
        Some((side, each, portrait::hd_offer(portrait::hd_total(each, count), self.world.balance)))
    }

    /// Start: with the HD pictures ticked and payable, their total is
    /// confirmed first (`confirmed`: the total agreed to); a total that
    /// cannot be paid leaves them out, as their greyed box says.
    fn outfit_batch_start_paid(&mut self, confirmed: Option<i32>) {
        if self.outfit_batch_blocked().is_some() {
            return;
        }
        let hd = match self.outfit_batch_hd_offer() {
            Some((side, Some(each), HdOffer::Ready(total))) if self.outfit_batch.as_ref().is_some_and(|b| b.settings.hd) => {
                Some((side, each, total))
            }
            _ => None,
        };
        let Some(b) = &mut self.outfit_batch else {
            return;
        };
        if let Some((_, _, total)) = hd.filter(|(_, _, total)| *total > 0 && confirmed != Some(*total)) {
            b.hd_confirm = Some(total);
            return;
        }
        b.hd_confirm = None;
        b.hd = hd.map(|(side, each, _)| (side, each));
        if let Some((side, each, total)) = hd {
            log::info!("outfit batch: HD pictures {side} x {side} at L$ {each} each, L$ {total} confirmed");
        }
        self.inventory_images.hd.batch = Default::default();
        self.outfit_batch_start();
    }

    fn outfit_batch_start(&mut self) {
        if self.outfit_batch_blocked().is_some() {
            return;
        }
        let start = model::base(&self.world.inventory);
        let parts = body_parts(&self.world.inventory);
        // the auto portrait's window or the square photo mode give way
        if self.outfit_portrait.is_some() {
            self.close_outfit_portrait();
        }
        let Some(b) = &mut self.outfit_batch else {
            return;
        };
        b.start = start;
        b.start_parts = parts;
        b.rewore = None;
        b.phase = Phase::Running { paused: false };
        self.picture_order.batch_begun();
        self.ray_tracing_aside.batch_begun();
        log::info!(
            "outfit batch: started on {} outfits, {start:?} put back at the end",
            b.entries.iter().filter(|e| e.chosen).count()
        );
    }

    /// The end, or Stop: the session over, what is left not done, the
    /// starting outfit back on.
    fn outfit_batch_stop(&mut self) {
        self.close_outfit_portrait_batch();
        let Some(b) = &mut self.outfit_batch else {
            return;
        };
        stop_entries(&mut b.entries);
        b.phase = Phase::Restoring {
            since: Instant::now(),
            step: Restore::Outfit,
        };
        log::info!("outfit batch: stopping, the starting outfit back");
    }

    /// The outfit picture under way is saved, or refused with this `error`:
    /// its row says so, whatever the batch does since (stopped, putting the
    /// starting outfit back, or finished).
    pub(super) fn outfit_batch_picture_ended(&mut self, error: Option<&str>) {
        if let Some(b) = &mut self.outfit_batch {
            picture_ended(&mut b.entries, error);
        }
    }

    /// The answer of an outfit change, `ok` without an error: the batch's
    /// own wear answered, or superseded by another change (`OwnWear`), so
    /// that an old-style outfit's record (`old_style_worn`) is only ever
    /// taken from the Current Outfit its own wear left.
    pub(super) fn outfit_batch_answered(&mut self, request: Uuid, ok: bool) {
        if let Some(b) = &mut self.outfit_batch {
            b.wear.answer(request, ok);
        }
    }

    /// Every frame, before the auto portrait's: the batch's next step.
    pub(super) fn outfit_batch_frame(&mut self) {
        let Some(b) = &self.outfit_batch else {
            return;
        };
        match b.phase {
            Phase::Setup | Phase::Finished { .. } => {}
            Phase::Running { paused } => self.outfit_batch_run(paused),
            Phase::Restoring { since, step } => self.outfit_batch_restore(since, step),
        }
    }

    fn outfit_batch_run(&mut self, paused: bool) {
        let now = Instant::now();
        let Some(b) = &self.outfit_batch else {
            return;
        };
        let Some(i) = next(&b.entries) else {
            log::info!("outfit batch: every outfit done");
            self.outfit_batch_stop();
            return;
        };
        let outfit = b.entries[i].outfit;
        let settings = b.settings;
        let state = b.entries[i].state.clone();
        let last_wear = b.last_wear;
        let check_due = b.checked.is_none_or(|t| now.saturating_duration_since(t) >= CHECK_EVERY);
        let portrait_again = if matches!(state, State::Framing { .. } | State::Shooting { .. }) {
            let read = state.look_read(now, paused);
            let inv = &self.world.inventory;
            portrait_superseded(
                crate::world::outfit_folders::old_style_outfit(inv, outfit),
                b.wear.superseded,
                read && look_changed(&worn_shown(&self.world), &wearables(inv, outfit), &b.framed),
                b.rewore == Some(outfit),
            )
        } else {
            None
        };
        // the photo mode opened over the batch closes its session: the
        // batch waits for it
        if matches!(state, State::Adjusting { .. } | State::Framing { .. } | State::Shooting { .. })
            && !self.outfit_portrait_batch_open()
            && self.panels.snapshot
        {
            self.outfit_batch_set_paused(true);
            return;
        }
        let new = match state {
            State::Waiting => {
                let inv = &self.world.inventory;
                if let Some(skip) = wear_refusal(inv, outfit, self.world.rlva_wear_locks().folder_allows(outfit, true)) {
                    Some(State::Skipped(skip))
                } else if paused {
                    None
                } else {
                    Some(State::Loading {
                        since: now,
                        sent: false,
                        wore: false,
                        adjusted: false,
                        cof: -1,
                        ready_since: None,
                        skeleton_reset: false,
                        shoot_after: None,
                        worn: 0,
                        total: 0,
                    })
                }
            }
            State::Loading { sent: false, since, .. } => self.outfit_batch_wear(outfit, since, paused, last_wear, now),
            State::Loading { .. } if !check_due => None,
            // another outfit change answered after the batch's own wear: an
            // old-style outfit cannot tell its own look from that one
            // (`OwnWear::superseded`), so it is worn again, once; so is any
            // outfit something else came on over (`came_on`)
            State::Loading { since, .. }
                if self.outfit_batch.as_ref().is_some_and(|b| {
                    let inv = &self.world.inventory;
                    b.rewore != Some(outfit)
                        && ((b.wear.superseded && crate::world::outfit_folders::old_style_outfit(inv, outfit))
                            || came_on(&worn_shown(&self.world), &wearables(inv, outfit), &b.before))
                }) =>
            {
                log::info!("outfit batch: another change came after {outfit}'s wear: wearing it again");
                if let Some(b) = &mut self.outfit_batch {
                    b.old_style_worn = None;
                    b.wear = OwnWear::default();
                    b.rewore = Some(outfit);
                }
                Some(State::Loading {
                    since,
                    sent: false,
                    wore: false,
                    adjusted: false,
                    cof: -1,
                    ready_since: None,
                    skeleton_reset: false,
                    shoot_after: None,
                    worn: 0,
                    total: 0,
                })
            }
            State::Loading {
                since,
                wore,
                cof,
                ready_since,
                adjusted,
                skeleton_reset,
                shoot_after,
                ..
            } => {
                if let Some(b) = &mut self.outfit_batch {
                    b.checked = Some(now);
                }
                let inv = &self.world.inventory;
                let items = wearables(inv, outfit);
                let on = worn_shown(&self.world);
                let linking = self.world.attachment_inventory.linking();
                let worn_base = self.outfit_batch.as_mut().is_some_and(|b| {
                    let done = wore && b.wear.done() && !linking;
                    wear_shows(inv, &mut b.old_style_worn, outfit, done)
                });
                let signals = Signals {
                    pending: self.appearance_ui.pending.is_some(),
                    worn_base,
                    worn: items.iter().filter(|id| on.contains(id)).count(),
                    total: items.len(),
                    extra: self.outfit_batch.as_ref().is_some_and(|b| came_on(&on, &items, &b.before)),
                    look_complete: self.scene.own_look_complete(&self.world),
                    appearance_new: !wore
                        || self.demo
                        || self.world.bakes_locally()
                        || self.world.appearance_cof_version(&self.world.agent_id) > cof,
                };
                let now_loaded = signals.loaded();
                let mut skeleton_reset = skeleton_reset;
                if should_reset_skeleton_once(skeleton_reset, adjusted, wore, now_loaded) {
                    self.reset_skeleton(self.world.agent_id, false);
                    skeleton_reset = true;
                }
                let ready_since = if now_loaded { ready_since.or(Some(now)) } else { None };
                let loading = |ready_since, skeleton_reset, shoot_after| State::Loading {
                    since,
                    sent: true,
                    wore,
                    adjusted,
                    cof,
                    ready_since,
                    skeleton_reset,
                    shoot_after,
                    worn: signals.worn,
                    total: signals.total,
                };
                let failed = !signals.pending && !worn_base && !self.appearance_ui.message.is_empty();
                match load_step(&signals, now.saturating_duration_since(since), ready_since.map(|t| now - t)) {
                    _ if failed => Some(State::Failed(self.appearance_ui.message.clone())),
                    Load::Wait => Some(loading(ready_since, skeleton_reset, shoot_after)),
                    Load::Shoot(_) if should_reset_skeleton_once(skeleton_reset, adjusted, wore, true) => {
                        // Timeout portrait: attachments never made loaded(),
                        // but the look is still accepted. One-time cleanup,
                        // then SETTLE before capture.
                        self.reset_skeleton(self.world.agent_id, false);
                        Some(loading(ready_since, true, Some(now + SETTLE)))
                    }
                    Load::Shoot(_) if should_wait_for_timeout_settle(shoot_after, now) => {
                        Some(loading(ready_since, skeleton_reset, shoot_after))
                    }
                    Load::Shoot(missing) => {
                        log::info!(
                            "outfit batch: {outfit} loaded in {:.1} s, {missing} items missing",
                            now.saturating_duration_since(since).as_secs_f32()
                        );
                        Some(
                            match (adjusted, loaded_next(settings.wait(), now, paused, self.outfit_photo_busy())) {
                                (_, LoadedNext::Wait) => loading(ready_since, skeleton_reset, None),
                                (false, LoadedNext::Adjust { until }) => {
                                    self.close_outfit_portrait_batch();
                                    State::Adjusting {
                                        until,
                                        missing,
                                        wore,
                                        cof,
                                        skeleton_reset,
                                    }
                                }
                                (_, LoadedNext::Frame) | (true, LoadedNext::Adjust { .. }) => {
                                    self.outfit_portrait_batch(outfit, settings);
                                    if let Some(b) = &mut self.outfit_batch {
                                        b.framed = on;
                                    }
                                    State::Framing {
                                        until: now + FRAME_WAIT,
                                        missing,
                                    }
                                }
                            },
                        )
                    }
                    Load::TooLong => {
                        log::warn!("outfit batch: {outfit} still loading after {} s: skipped", LOAD_LIMIT.as_secs());
                        Some(State::Skipped(window::Skip::Slow(LOAD_LIMIT.as_secs())))
                    }
                }
            }
            // another change while the portrait is framed or shot: what the
            // camera sees may no longer be this outfit
            State::Framing { .. } | State::Shooting { .. } if portrait_again.is_some() => {
                self.close_outfit_portrait_batch();
                let again = portrait_again == Some(true);
                if again {
                    log::info!("outfit batch: another change came before {outfit}'s portrait: wearing it again");
                    if let Some(b) = &mut self.outfit_batch {
                        b.old_style_worn = None;
                        b.wear = OwnWear::default();
                        b.rewore = Some(outfit);
                    }
                    // (a paused batch waits there)
                    Some(State::Waiting)
                } else {
                    log::warn!("outfit batch: another change came again before {outfit}'s portrait: skipped");
                    Some(State::Skipped(window::Skip::Slow(LOAD_LIMIT.as_secs())))
                }
            }
            State::Framing { until, missing } => {
                if !self.outfit_portrait_batch_open() {
                    // (closed by the photo mode, since closed again)
                    self.outfit_portrait_batch(outfit, settings);
                    Some(State::Framing {
                        until: now + FRAME_WAIT,
                        missing,
                    })
                } else if now >= until && !paused && !self.outfit_photo_busy() {
                    self.outfit_portrait_shoot();
                    Some(State::Shooting { since: now, missing })
                } else {
                    None
                }
            }
            State::Adjusting {
                until,
                wore,
                cof,
                skeleton_reset,
                ..
            } => {
                if adjustment_done(until, now, paused, self.outfit_photo_busy()) {
                    if let Some(b) = &mut self.outfit_batch {
                        b.checked = None;
                    }
                    Some(State::Loading {
                        since: now,
                        sent: true,
                        wore,
                        adjusted: true,
                        cof,
                        ready_since: None,
                        skeleton_reset,
                        shoot_after: None,
                        worn: 0,
                        total: 0,
                    })
                } else {
                    None
                }
            }
            State::Shooting { since, missing } => {
                if let Some(shot) = self.outfit_portrait_batch_shot() {
                    let texture = shot.texture.clone();
                    if let Some(b) = &mut self.outfit_batch {
                        b.entries[i].picture = Some(texture);
                    }
                    let hd = self.outfit_batch.as_ref().and_then(|b| b.hd);
                    let hd_pixels = hd.map(|_| shot.pixels.clone());
                    if self.outfit_photo_pixels(outfit, shot.size, shot.pixels) {
                        log::info!("outfit batch: photo of {outfit} saving");
                        if let (Some((side, each)), Some(pixels)) = (hd, hd_pixels) {
                            self.outfit_hd_start(outfit, shot.size, pixels, side, each, true);
                        }
                        Some(State::Saving { missing })
                    } else {
                        Some(State::Failed(self.appearance_ui.message.clone()))
                    }
                } else if !self.outfit_portrait_batch_open() {
                    Some(State::Framing {
                        until: now + FRAME_WAIT,
                        missing,
                    })
                } else if now.saturating_duration_since(since) >= SHOT_LIMIT {
                    Some(State::Failed(self.snapshots.late_shot_message()))
                } else {
                    None
                }
            }
            // (a picture saving: its end says how, `outfit_batch_picture_ended`)
            _ => None,
        };
        if let Some(new) = new
            && let Some(b) = &mut self.outfit_batch
        {
            b.entries[i].state = new;
        }
    }

    /// The outfit put on, once nothing else is under way and the last
    /// change is `MIN_GAP` behind; none when it is already worn.
    fn outfit_batch_wear(&mut self, outfit: Uuid, since: Instant, paused: bool, last: Option<Instant>, now: Instant) -> Option<State> {
        let inv = &self.world.inventory;
        let loading = |sent, wore, cof| State::Loading {
            since: now,
            sent,
            wore,
            adjusted: false,
            cof,
            ready_since: None,
            skeleton_reset: false,
            shoot_after: None,
            worn: 0,
            total: 0,
        };
        // worn again: what came on over it may have no link yet to make the
        // Current Outfit differ, and is still not one the outfit keeps
        let again = self.outfit_batch.as_ref().is_some_and(|b| b.rewore == Some(outfit));
        if model::base(inv) == Some(outfit) && !model::dirty(inv) && !again {
            let before = worn_shown(&self.world);
            if let Some(b) = &mut self.outfit_batch {
                b.before = before;
            }
            return Some(loading(true, false, -1));
        }
        let ready = !paused && self.appearance_ui.pending.is_none() && wear_due(last, now) && model::complete(inv, outfit);
        let refusal = wear_refusal(inv, outfit, self.world.rlva_wear_locks().folder_allows(outfit, true));
        match wear_step(refusal, ready, now.saturating_duration_since(since)) {
            WearStep::Send => {}
            WearStep::Wait => return None,
            WearStep::Skip(skip) => return Some(State::Skipped(skip)),
        }
        let cof = self.world.appearance_cof_version(&self.world.agent_id);
        log::info!("outfit batch: wearing {outfit}");
        let before = (!again).then(|| worn_shown(&self.world));
        if let Some(b) = &mut self.outfit_batch {
            b.old_style_worn = None;
            b.wear = OwnWear::default();
            if let Some(before) = before {
                b.before = before;
            }
        }
        // Skeleton reset waits until the look is ready (see
        // `should_reset_skeleton_once`): a refuse here must not clear the
        // pose, and outgoing deformers must finish detaching.
        let wear = self.outfit_wear_followed(outfit);
        if let Some(b) = &mut self.outfit_batch {
            b.last_wear = Some(now);
            b.wear = wear;
        }
        // the demo answers a wear at once: an old-style outfit, which gets
        // no base link, is worn when its items are linked without an error
        let inv = &self.world.inventory;
        let linking = self.world.attachment_inventory.linking();
        let worn = self.outfit_batch.as_mut().is_some_and(|b| {
            let done = b.wear.done() && !linking;
            wear_shows(inv, &mut b.old_style_worn, outfit, done)
        });
        if worn || self.appearance_ui.pending.is_some() {
            return Some(loading(true, true, cof));
        }
        // refused before anything was sent: no skeleton reset
        Some(if self.appearance_ui.message.is_empty() {
            State::Skipped(window::Skip::Refused)
        } else {
            State::Failed(self.appearance_ui.message.clone())
        })
    }

    /// `outfit` worn, its request followed for its answer; only while no
    /// other outfit change is pending.
    pub(super) fn outfit_wear_followed(&mut self, outfit: Uuid) -> OwnWear {
        self.appearance_ui.message.clear();
        self.appearance_ui.rlva_refused = false;
        self.apply_appearance_action(model::Action::Wear(outfit, false));
        let request = self.appearance_ui.pending.map(|(id, _)| id);
        // RLVa refuses with no message; the demo answers at once with none,
        // before `pending` is read
        let refused = request.is_none() && (!self.appearance_ui.message.is_empty() || self.appearance_ui.rlva_refused);
        OwnWear::sent(request, refused)
    }

    fn outfit_batch_restore(&mut self, since: Instant, step: Restore) {
        let now = Instant::now();
        let inv = &self.world.inventory;
        let Some(b) = &mut self.outfit_batch else {
            return;
        };
        let pending = self.appearance_ui.pending.is_some();
        let back = b.start.is_some_and(|start| model::base(inv) == Some(start));
        let parts_back = b.start_parts.is_empty() || body_parts(inv) == b.start_parts;
        let due = !pending && wear_due(b.last_wear, now);
        let late = now.saturating_duration_since(since) >= RESTORE_LIMIT;
        // Look-complete walks our avatar: only when the starting outfit and
        // body parts are back with no pending write, where restore can finish
        // or wait on the drawn look.
        let look_ready = if back && parts_back && !pending {
            let linking = self.world.attachment_inventory.linking();
            let look_complete = self.scene.own_look_complete(&self.world);
            restore_look_ready(pending, linking, look_complete)
        } else {
            false
        };
        // A restore wear was sent only once we left Restore::Outfit.
        let restore_wear_sent = matches!(step, Restore::OutfitSent | Restore::PartsSent);
        let phase = restore_phase_decision(b.start.is_some(), back, parts_back, look_ready, pending, late, step, due, since);
        let Some(phase) = phase else {
            return;
        };
        let start = b.start;
        let parts = b.start_parts.clone();
        let reset_skeleton =
            should_reset_skeleton_after_restore(matches!(phase, Phase::Finished { .. }), back, parts_back, restore_wear_sent);
        b.phase = phase;
        match phase {
            Phase::Restoring {
                step: Restore::OutfitSent, ..
            } => {
                if let Some(start) = start {
                    log::info!("outfit batch: putting {start} back");
                    b.last_wear = Some(now);
                    // Skeleton reset waits until restore finishes with the
                    // start back (see `should_reset_skeleton_after_restore`):
                    // a refuse, or a batch that never left the starting
                    // outfit, must not clear the pose; outgoing deformers
                    // must finish detaching before cleanup.
                    self.apply_appearance_action(model::Action::Wear(start, false));
                }
            }
            Phase::Restoring {
                step: Restore::PartsSent, ..
            } => {
                log::info!("outfit batch: putting the {} starting body parts back", parts.len());
                b.last_wear = Some(now);
                self.apply_appearance_action(model::Action::WearItems {
                    items: parts,
                    replace: true,
                    point: 0,
                });
            }
            Phase::Finished { restored } => log::info!("outfit batch: finished, starting outfit back: {restored}"),
            _ => {}
        }
        if reset_skeleton {
            self.reset_skeleton(self.world.agent_id, false);
        }
    }

    fn outfit_batch_set_paused(&mut self, paused: bool) {
        if let Some(b) = &mut self.outfit_batch
            && let Phase::Running { paused: was } = &mut b.phase
            && *was != paused
        {
            *was = paused;
            log::info!("outfit batch: {}", if paused { "paused" } else { "resumed" });
        }
    }

    fn outfit_batch_action(&mut self, action: window::Action) {
        let Some(b) = &mut self.outfit_batch else {
            return;
        };
        match action {
            window::Action::Toggle(i) => {
                if b.phase == Phase::Setup
                    && let Some(e) = b.entries.get_mut(i)
                    && !e.locked
                    && !e.empty
                {
                    e.chosen = !e.chosen;
                }
            }
            // (the HD total to confirm changes with the outfits ticked)
            window::Action::SetAll(on) if b.phase == Phase::Setup => {
                set_all(&mut b.entries, on);
                b.hd_confirm = None;
            }
            window::Action::SelectMissing if b.phase == Phase::Setup => {
                select_missing(&mut b.entries);
                b.hd_confirm = None;
            }
            window::Action::SetAll(_) | window::Action::SelectMissing => {}
            window::Action::Start => self.outfit_batch_start_paid(None),
            window::Action::ConfirmHd => {
                let total = b.hd_confirm;
                self.outfit_batch_start_paid(total);
            }
            window::Action::CancelHd => b.hd_confirm = None,
            window::Action::Pause => self.outfit_batch_set_paused(true),
            window::Action::Resume => self.outfit_batch_set_paused(false),
            window::Action::Stop => {
                if matches!(b.phase, Phase::Running { .. }) {
                    self.outfit_batch_stop();
                }
            }
            window::Action::Close => match b.phase {
                Phase::Running { .. } => self.outfit_batch_stop(),
                Phase::Restoring { .. } => {}
                Phase::Setup | Phase::Finished { .. } => {
                    // the choices made before the start kept, as the auto
                    // portrait keeps them
                    if b.phase == Phase::Setup && !self.demo && self.settings.outfit_portrait != b.settings {
                        self.settings.outfit_portrait = b.settings;
                        self.settings.save();
                    }
                    crate::ui::widgets::closed_by_user(&self.egui_ctx, window::WINDOW);
                    self.outfit_batch = None;
                }
            },
        }
    }

    fn outfit_batch_view(&self) -> Option<window::View<'_>> {
        let b = self.outfit_batch.as_ref()?;
        let inv = &self.world.inventory;
        let setup = b.phase == Phase::Setup;
        let current = matches!(b.phase, Phase::Running { .. }).then(|| next(&b.entries)).flatten();
        let preview = self.outfit_portrait_batch_preview();
        let rows = b
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| setup || e.chosen)
            .map(|(i, e)| {
                let image = model::outfit_image(inv, e.outfit);
                let picture =
                    if current == Some(i) && matches!(e.state, State::Adjusting { .. } | State::Framing { .. } | State::Shooting { .. }) {
                        preview
                    } else {
                        e.picture.as_ref()
                    };
                let state = match &e.state {
                    _ if setup && e.locked => window::RowState::Locked,
                    _ if setup && e.empty => window::RowState::Empty,
                    _ if setup => window::RowState::Choose {
                        chosen: e.chosen,
                        had_picture: e.had_picture,
                    },
                    State::Waiting => window::RowState::Waiting,
                    State::Loading { sent: false, .. } => window::RowState::Wearing,
                    State::Loading { worn, total, .. } if worn < total => window::RowState::Loading {
                        worn: *worn,
                        total: *total,
                    },
                    State::Loading { .. } => window::RowState::LoadingLook,
                    State::Adjusting { .. } => window::RowState::Adjusting,
                    State::Framing { .. } => window::RowState::Framing,
                    State::Shooting { .. } => window::RowState::Shooting,
                    State::Saving { .. } => window::RowState::Saving,
                    State::Done { missing } => window::RowState::Done { missing: *missing },
                    State::NotDone => window::RowState::NotDone,
                    State::Skipped(skip) => window::RowState::Skipped(*skip),
                    State::Failed(reason) => window::RowState::Failed(reason),
                };
                window::Row {
                    name: inv.folders.get(&e.outfit).map_or("", |f| f.info.name.as_str()),
                    picture: picture.or_else(|| self.ui_images.get(&image).filter(|_| !image.is_nil())),
                    redo: !setup && e.had_picture,
                    current: current == Some(i),
                    state,
                }
            })
            .collect();
        let chosen = b.entries.iter().filter(|e| e.chosen).count();
        let finished = b.entries.iter().filter(|e| e.chosen && e.state.finished()).count();
        let phase = match b.phase {
            Phase::Setup => window::Phase::Setup(self.outfit_batch_blocked()),
            Phase::Running { paused } => window::Phase::Running {
                index: (finished + 1).min(chosen),
                count: chosen,
                done: finished,
                paused,
            },
            Phase::Restoring { .. } => window::Phase::Restoring,
            Phase::Finished { restored } => window::Phase::Finished {
                done: b.entries.iter().filter(|e| matches!(e.state, State::Done { .. })).count(),
                skipped: b
                    .entries
                    .iter()
                    .filter(|e| matches!(e.state, State::Skipped(_) | State::Failed(_)))
                    .count(),
                restored,
            },
        };
        let tally = &self.inventory_images.hd.batch;
        let hd = window::HdTotal {
            offer: self.outfit_batch_hd_offer().map(|(_, _, offer)| offer),
            each: self.outfit_batch_hd_offer().and_then(|(_, each, _)| each),
            count: chosen,
            balance: self.world.balance,
            confirm: b.hd_confirm,
            used: b.hd.is_some(),
            saved: tally.saved,
            paid: tally.paid,
            pending: self.inventory_images.hd.batch_pending(),
            failed: tally.failed,
            error: tally.error.as_deref(),
        };
        let folder = b
            .folder
            .filter(|id| crate::world::outfit_folders::is_group(inv, *id))
            .map(|id| crate::world::outfit_folders::path(inv, id));
        Some(window::View {
            phase,
            rows,
            hd,
            folder,
            at_default: at_default(&b.entries),
        })
    }

    /// The batch portraits' window.
    pub(super) fn outfit_batch_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let Some(b) = &self.outfit_batch else {
            return;
        };
        let mut settings = b.settings;
        let mut open = b.open;
        let actions = match self.outfit_batch_view() {
            Some(view) => window::window(ctx, p, &mut settings, &view, &mut open),
            None => return,
        };
        if let Some(b) = &mut self.outfit_batch {
            b.settings = settings;
        }
        if !open {
            self.outfit_batch_action(window::Action::Close);
        }
        for action in actions {
            self.outfit_batch_action(action);
        }
    }
}

/// `AURORA_DEMO_APPEARANCE=batch|batch-run|batch-run-wait|batch-hd|batch-hd-poor|batch-folder`.
fn demo_mode() -> Option<&'static str> {
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MODE.get_or_init(|| std::env::var("AURORA_DEMO_APPEARANCE").ok().filter(|m| m.starts_with("batch")))
        .as_deref()
}

impl App {
    /// The demo's steps (`AURORA_DEMO_APPEARANCE`): over the showcase, at
    /// frame 600 the batch portraits' window over the demo's outfits
    /// (`batch`); `batch-run` saves the current outfit's changes at frame
    /// 640 and starts it at frame 700. `batch-hd`: the HD pictures ticked
    /// at 1024 with a fictional L$ 500 balance (the demo's price is L$ 10
    /// each), the changes saved at 640, Start left to the user;
    /// `batch-hd-poor`: a L$ 15 balance, short of the total. `batch-folder`:
    /// the window over the demo's "Beach" folder only, one of its outfits
    /// unticked (the All box's dash).
    pub(super) fn outfit_batch_demo(&mut self) {
        if !self.demo {
            return;
        }
        let Some(mode) = demo_mode() else {
            return;
        };
        match self.frame_count {
            600 => {
                let inv = &self.world.inventory;
                let mut outfits: Vec<Uuid> = inv
                    .folders
                    .values()
                    .filter(|f| !f.library && f.info.type_default == model::FT_OUTFIT)
                    .map(|f| f.info.id)
                    .collect();
                outfits.sort_by_key(|id| inv.folders.get(id).map(|f| f.info.name.to_lowercase()));
                log::info!("demo: outfit batch ({mode})");
                if mode == "batch-folder" {
                    // the demo's "Beach" group (`outfit_folders::seed_demo`),
                    // its "Night" subgroup's outfit included, as the banner
                    // hands them over with the showcase filtered to it
                    let beach = Uuid::from_u128(741);
                    let within = |id: &Uuid| *id != beach && crate::world::inventory::actions::under(inv, *id, beach);
                    let outfits = outfits.into_iter().filter(within).collect();
                    self.open_outfit_batch(outfits, Some(beach));
                    // one outfit unticked: the All box shows its dash
                    if let Some(b) = &mut self.outfit_batch
                        && let Some(e) = b.entries.iter_mut().find(|e| e.chosen)
                    {
                        e.chosen = false;
                    }
                    return;
                }
                self.open_outfit_batch(outfits, None);
                if mode == "batch-run-wait"
                    && let Some(b) = &mut self.outfit_batch
                {
                    b.settings.wait_seconds = 6.0;
                }
                if mode == "batch-settings" {
                    self.panels.appearance = false;
                    window::demo_settings(&self.egui_ctx);
                }
                if mode.starts_with("batch-hd") {
                    if let Some(b) = &mut self.outfit_batch {
                        b.settings.hd = true;
                        b.settings.hd_side = portrait::HdSide::Side1024;
                    }
                    self.world.balance = Some(if mode == "batch-hd-poor" { 15 } else { 500 });
                }
            }
            // (the demo's current outfit has unsaved changes: saved first,
            // as Start asks)
            640 if (mode.starts_with("batch-run") || mode.starts_with("batch-hd")) && model::dirty(&self.world.inventory) => {
                self.apply_appearance_action(model::Action::Save(None));
            }
            700 if mode.starts_with("batch-run") => self.outfit_batch_start(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skeleton_resets_once_per_entry_on_load_or_timeout_not_on_flicker_or_adjust() {
        // Refused / not yet ready: leave the pose alone.
        assert!(!should_reset_skeleton_once(false, false, true, false));
        // First time the look is ready after a wear (loaded, or a timeout Shoot).
        assert!(should_reset_skeleton_once(false, false, true, true));
        // Already cleaned up for this entry: a readiness flicker that makes
        // loaded() true again must not reset a second time.
        assert!(!should_reset_skeleton_once(true, false, true, true));
        // After the camera adjustment pass: deformers may have stopped.
        assert!(!should_reset_skeleton_once(false, true, true, true));
        assert!(!should_reset_skeleton_once(true, true, true, true));
    }

    #[test]
    fn already_worn_outfit_does_not_reset_skeleton_on_load_or_timeout() {
        // AlreadyWorn path: Loading with wore false. Loaded and timeout
        // triggers must leave the held pose alone; only an actual wear resets.
        assert!(
            !should_reset_skeleton_once(false, false, false, true),
            "loaded path with AlreadyWorn must not clear the pose"
        );
        assert!(
            !should_reset_skeleton_once(false, false, false, true),
            "timeout path with AlreadyWorn must not clear the pose"
        );
        assert!(
            should_reset_skeleton_once(false, false, true, true),
            "an actual wear still resets once on load or timeout"
        );
        assert!(
            !should_reset_skeleton_once(true, false, true, true),
            "one-time guard still holds after an actual wear"
        );
    }

    #[test]
    fn a_timeout_portrait_settles_after_skeleton_cleanup_before_capture() {
        let now = Instant::now();
        assert!(!should_wait_for_timeout_settle(None, now));
        assert!(should_wait_for_timeout_settle(Some(now + SETTLE), now));
        assert!(!should_wait_for_timeout_settle(Some(now), now));
        assert!(!should_wait_for_timeout_settle(Some(now - Duration::from_millis(1)), now));
        // The adjusted pass must not schedule another cleanup settle.
        assert!(!should_reset_skeleton_once(true, true, true, true));
    }

    #[test]
    fn the_skeleton_resets_only_when_a_restore_wear_brought_the_start_back() {
        // Finished with the start and body parts back after a restore wear
        // (success or late incomplete look: both pass the same flags here).
        assert!(should_reset_skeleton_after_restore(true, true, true, true));
        assert!(
            !should_reset_skeleton_after_restore(true, true, true, false),
            "refused wear / never left the starting outfit: no restore wear sent"
        );
        assert!(!should_reset_skeleton_after_restore(false, true, true, true), "still restoring");
        assert!(
            !should_reset_skeleton_after_restore(true, false, true, true),
            "start outfit not back"
        );
        assert!(!should_reset_skeleton_after_restore(true, true, false, true), "body parts not back");
        assert!(!should_reset_skeleton_after_restore(false, false, false, false));
    }

    #[test]
    fn restore_waits_for_attachments_and_the_drawn_look() {
        assert!(restore_look_ready(false, false, true));
        assert!(!restore_look_ready(true, false, true), "outfit write still pending");
        assert!(!restore_look_ready(false, true, true), "attachments still linking");
        assert!(!restore_look_ready(false, false, false), "look not drawn yet");
    }

    #[test]
    fn restore_past_the_deadline_finishes_when_the_look_stays_incomplete() {
        let since = Instant::now();
        // Starting outfit and body parts back, no pending write, look not
        // ready, past RESTORE_LIMIT: finish without restoring success so
        // Stop/Close can leave Phase::Restoring. Must not wait forever.
        let phase = restore_phase_decision(true, true, true, false, false, true, Restore::OutfitSent, false, since);
        assert_eq!(phase, Some(Phase::Finished { restored: false }));
        // The start is back after a restore wear: clear deformer offsets even
        // though the drawn look never became ready.
        assert!(should_reset_skeleton_after_restore(
            matches!(phase, Some(Phase::Finished { .. })),
            true,
            true,
            true
        ));
        // Before the deadline, the same incomplete look still waits, and the
        // skeleton is not cleared while restore is still running.
        assert_eq!(
            restore_phase_decision(true, true, true, false, false, false, Restore::OutfitSent, false, since),
            None
        );
        assert!(!should_reset_skeleton_after_restore(false, true, true, true));
        // look_ready still wins over late, and success cleans the skeleton.
        let ready = restore_phase_decision(true, true, true, true, false, true, Restore::OutfitSent, false, since);
        assert_eq!(ready, Some(Phase::Finished { restored: true }));
        assert!(should_reset_skeleton_after_restore(
            matches!(ready, Some(Phase::Finished { .. })),
            true,
            true,
            true
        ));
    }

    #[test]
    fn an_old_style_outfit_counts_as_worn_only_as_its_own_wear_left_it() {
        let id = Uuid::from_u128;
        let (a, b) = (id(1), id(2));
        let shirt = id(10);
        let mut record = None;
        // not answered yet, or answered without linking its items
        assert!(!old_style_worn(&mut record, a, &[shirt], vec![shirt], false));
        assert!(!old_style_worn(&mut record, a, &[shirt], vec![id(11)], true));
        assert!(record.is_none());
        // answered: worn, and stays so while the Current Outfit is unchanged
        assert!(old_style_worn(&mut record, a, &[shirt], vec![id(9), shirt], true));
        assert!(old_style_worn(&mut record, a, &[shirt], vec![id(9), shirt], true));
        // another outfit worn meanwhile: its portrait would show that one
        assert!(!old_style_worn(&mut record, a, &[shirt], vec![id(9), id(12)], true));
        assert!(!old_style_worn(&mut record, a, &[shirt], vec![id(9), shirt, id(12)], true));
        // the next outfit's record replaces it
        assert!(old_style_worn(&mut record, b, &[id(12)], vec![id(12)], true));
        assert_eq!(record.as_ref().map(|r| r.0), Some(b));
    }

    #[test]
    fn an_old_style_outfits_own_attachment_linked_later_keeps_it_worn() {
        let id = Uuid::from_u128;
        let outfit = id(1);
        let (shirt, pants, hat, other) = (id(10), id(11), id(12), id(20));
        let items = [shirt, pants, hat];
        let mut record = None;
        // the clothes are linked with the answer, the hat once it is worn
        assert!(old_style_worn(&mut record, outfit, &items, vec![id(9), shirt, pants], true));
        assert!(old_style_worn(&mut record, outfit, &items, vec![id(9), shirt, pants, hat], true));
        assert_eq!(record.as_ref().map(|r| r.1.clone()), Some(vec![id(9), shirt, pants, hat]));
        // something else linked, or one of its own items gone: changed
        assert!(!old_style_worn(
            &mut record,
            outfit,
            &items,
            vec![id(9), shirt, pants, hat, other],
            true
        ));
        assert!(!old_style_worn(&mut record, outfit, &items, vec![id(9), shirt, hat], true));
        // something it had kept on taken off: still worn, and only as it is
        // now (that coming back on is a change)
        assert!(old_style_worn(&mut record, outfit, &items, vec![shirt, pants, hat], true));
        assert!(!old_style_worn(&mut record, outfit, &items, vec![id(9), shirt, pants, hat], true));
    }

    #[test]
    fn a_superseded_old_style_portrait_is_worn_again_once_then_skipped() {
        assert_eq!(portrait_superseded(true, true, false, false), Some(true));
        assert_eq!(portrait_superseded(true, true, false, true), Some(false));
        // its own wear still stands, or an outfit folder (its base link tells)
        assert_eq!(portrait_superseded(true, false, false, false), None);
        assert_eq!(portrait_superseded(false, true, false, false), None);
        // what is worn changed: any outfit
        assert_eq!(portrait_superseded(false, false, true, false), Some(true));
        assert_eq!(portrait_superseded(false, false, true, true), Some(false));
    }

    /// An item that comes on once the photo is asked for and goes off before
    /// it is ready is seen only by a check in between.
    #[test]
    fn the_look_is_read_all_along_the_photo() {
        let now = Instant::now();
        let framing = State::Framing { until: now, missing: 0 };
        assert!(framing.look_read(now, false), "just before the photo is asked for");
        assert!(!framing.look_read(now, true), "paused: no photo yet");
        let still = State::Framing {
            until: now + FRAME_WAIT,
            missing: 0,
        };
        assert!(!still.look_read(now, false), "nothing taken yet");
        let shooting = State::Shooting { since: now, missing: 0 };
        assert!(shooting.look_read(now, false) && shooting.look_read(now, true));
        assert!(!State::Saving { missing: 0 }.look_read(now, false), "taken");
    }

    #[test]
    fn something_put_on_or_an_item_taken_off_changes_the_look_framed() {
        let id = Uuid::from_u128;
        let set = |ids: &[u128]| ids.iter().map(|n| id(*n)).collect::<HashSet<_>>();
        // the outfit's shirt and hat; the hat never came, a locked collar
        // stayed on
        let items = [id(10), id(11)];
        let framed = set(&[10, 30]);
        assert!(!look_changed(&framed, &items, &framed));
        assert!(look_changed(&set(&[10, 30, 40]), &items, &framed), "attached meanwhile");
        assert!(look_changed(&set(&[30]), &items, &framed), "the shirt taken off");
        assert!(!look_changed(&set(&[10, 11, 30]), &items, &framed), "the hat arrived");
        assert!(!look_changed(&set(&[10]), &items, &framed), "the last outfit's still coming off");
        // while it loads: against what was worn as its wear was sent
        assert!(!came_on(&set(&[10, 30]), &items, &set(&[30, 31])));
        assert!(came_on(&set(&[10, 30, 40]), &items, &set(&[30, 31])));
    }

    #[test]
    fn another_outfit_change_answered_before_the_poll_is_never_recorded() {
        let id = Uuid::from_u128;
        let (outfit, batch, other) = (id(1), id(20), id(21));
        let (shirt, skirt) = (id(10), id(12));
        let mut wear = OwnWear::sent(Some(batch), false);
        assert!(!wear.done(), "sent, not answered");
        wear.answer(batch, true);
        assert!(wear.done());
        // the user wears another outfit that shares the shirt; its answer
        // lands before the throttled poll reads the Current Outfit
        wear.answer(other, true);
        assert!(wear.superseded && !wear.done());
        let mut record = None;
        assert!(!old_style_worn(&mut record, outfit, &[shirt], vec![shirt, skirt], wear.done()));
        assert!(record.is_none(), "the other outfit's targets are never recorded");
        // an error answer moves nothing, but the Current Outfit is no longer
        // known to be the batch's either
        let mut wear = OwnWear::sent(Some(batch), false);
        wear.answer(batch, true);
        wear.answer(other, false);
        assert!(!wear.done());
        // once recorded, a later change ends it too
        let mut wear = OwnWear::sent(Some(batch), false);
        wear.answer(batch, true);
        assert!(old_style_worn(&mut record, outfit, &[shirt], vec![shirt], wear.done()));
        wear.answer(other, true);
        assert!(!old_style_worn(&mut record, outfit, &[shirt], vec![shirt, skirt], wear.done()));
    }

    #[test]
    fn only_the_batchs_own_answer_counts() {
        let id = Uuid::from_u128;
        // a refused or failed wear never counts
        let mut wear = OwnWear::sent(Some(id(20)), false);
        wear.answer(id(20), false);
        assert!(!wear.done() && !wear.superseded);
        assert!(!OwnWear::sent(None, true).done());
        // nothing sent yet (the demo's own answer comes before `pending` is
        // read): another answer neither counts nor supersedes
        let mut wear = OwnWear::default();
        wear.answer(id(21), true);
        assert_eq!(wear, OwnWear::default());
        // the demo answered at once: a later change supersedes it
        let mut wear = OwnWear::sent(None, false);
        assert!(wear.done());
        wear.answer(id(21), true);
        assert!(wear.superseded && !wear.done());
    }

    fn loaded() -> Signals {
        Signals {
            pending: false,
            worn_base: true,
            worn: 21,
            total: 21,
            extra: false,
            look_complete: true,
            appearance_new: true,
        }
    }

    #[test]
    fn an_outfit_is_photographed_once_it_has_held_loaded() {
        let s = loaded();
        assert_eq!(load_step(&s, Duration::from_secs(3), None), Load::Wait, "just loaded");
        assert_eq!(load_step(&s, Duration::from_secs(3), Some(Duration::from_millis(500))), Load::Wait);
        assert_eq!(load_step(&s, Duration::from_secs(3), Some(SETTLE)), Load::Shoot(0));
    }

    #[test]
    fn every_signal_holds_the_photo_back() {
        let cases: [fn(&mut Signals); 6] = [
            |s| s.pending = true,
            |s| s.worn_base = false,
            |s| s.worn = 14,
            |s| s.extra = true,
            |s| s.look_complete = false,
            |s| s.appearance_new = false,
        ];
        for (i, change) in cases.iter().enumerate() {
            let mut s = loaded();
            change(&mut s);
            assert!(!s.loaded(), "case {i}");
            assert_eq!(load_step(&s, Duration::from_secs(10), Some(SETTLE)), Load::Wait, "case {i}");
        }
    }

    #[test]
    fn after_the_limit_a_drawn_outfit_is_taken_as_it_is_and_another_skipped() {
        let mut s = loaded();
        s.worn = 14;
        assert_eq!(load_step(&s, LOAD_LIMIT, None), Load::Shoot(7), "7 items never came");
        s.appearance_new = false;
        assert_eq!(load_step(&s, LOAD_LIMIT, None), Load::Shoot(7), "the look is drawn");
        s.look_complete = false;
        assert_eq!(load_step(&s, LOAD_LIMIT, None), Load::TooLong);
        let mut s = loaded();
        s.worn_base = false;
        assert_eq!(load_step(&s, LOAD_LIMIT, None), Load::TooLong, "never worn");
        let mut s = loaded();
        s.extra = true;
        assert_eq!(load_step(&s, LOAD_LIMIT, None), Load::TooLong, "something else is on");
        let mut s = loaded();
        s.pending = true;
        assert_eq!(load_step(&s, LOAD_LIMIT, None), Load::TooLong, "the write never ended");
    }

    #[test]
    fn two_outfit_changes_are_at_least_the_gap_apart() {
        let now = Instant::now();
        assert!(wear_due(None, now));
        assert!(!wear_due(Some(now), now));
        assert!(!wear_due(Some(now), now + MIN_GAP - Duration::from_millis(1)));
        assert!(wear_due(Some(now), now + MIN_GAP));
        // a clock read before the last change never sends early
        assert!(!wear_due(Some(now + Duration::from_secs(1)), now));
    }

    #[test]
    fn a_settled_outfit_adjusts_or_frames() {
        let now = Instant::now();
        assert!(matches!(loaded_next(Duration::ZERO, now, false, false), LoadedNext::Frame));
        assert!(matches!(
            loaded_next(Duration::from_millis(7500), now, false, false),
            LoadedNext::Adjust { until } if until == now + Duration::from_millis(7500)
        ));
        assert!(matches!(loaded_next(Duration::ZERO, now, true, false), LoadedNext::Wait), "paused");
        assert!(
            matches!(loaded_next(Duration::ZERO, now, false, true), LoadedNext::Wait),
            "photo busy"
        );
        assert_eq!(FRAME_WAIT, Duration::from_secs(2));
    }

    #[test]
    fn an_adjustment_waits_for_an_unpaused_idle_batch() {
        let now = Instant::now();
        let until = now - Duration::from_secs(1);
        assert!(adjustment_done(until, now, false, false));
        assert!(!adjustment_done(until, now, true, false), "paused");
        assert!(!adjustment_done(until, now, false, true), "photo busy");
        assert!(!adjustment_done(now + Duration::from_secs(1), now, false, false), "still waiting");
    }

    #[test]
    fn the_worn_outfit_comes_first_and_each_outfit_once() {
        let [a, b, c] = [1, 2, 3].map(Uuid::from_u128);
        assert_eq!(order(&[a, b, c], Some(b)), vec![b, a, c]);
        assert_eq!(order(&[a, b, a, c], None), vec![a, b, c]);
        assert_eq!(order(&[a, c], Some(b)), vec![a, c], "the worn outfit not shown is left out");
    }

    #[test]
    fn the_next_outfit_is_the_first_chosen_not_finished() {
        let entry = |chosen, state| Entry {
            outfit: Uuid::nil(),
            chosen,
            had_picture: false,
            locked: false,
            empty: false,
            state,
            picture: None,
        };
        let entries = vec![
            entry(true, State::Done { missing: 0 }),
            entry(false, State::Waiting),
            entry(true, State::Skipped(window::Skip::Locked)),
            entry(true, State::Saving { missing: 0 }),
            entry(true, State::Waiting),
        ];
        assert_eq!(next(&entries), Some(3), "a picture on its way holds the next outfit");
        assert_eq!(next(&entries[..3]), None);
    }

    /// An outfit whose wear waits (its items loading, another change under
    /// way) is not worn once it is no outfit of ours any more, though its
    /// items could still be: skipped, ready or not.
    #[test]
    fn an_outfit_that_stops_being_one_while_its_wear_waits_is_skipped() {
        use crate::world::outfit_folders::{DEMO_OLD_STYLE, seed_demo_old_style};
        let mut inv = crate::world::inventory::Inventory::default();
        crate::world::appearance::seed_demo(&mut inv, Uuid::from_u128(1));
        seed_demo_old_style(&mut inv, Uuid::from_u128(1));
        let secs = Duration::from_secs;
        assert_eq!(wear_refusal(&inv, DEMO_OLD_STYLE, true), None);
        assert_eq!(wear_step(None, false, secs(1)), WearStep::Wait);
        assert_eq!(wear_step(None, true, secs(1)), WearStep::Send);
        assert_eq!(
            wear_step(None, false, LOAD_LIMIT),
            WearStep::Skip(window::Skip::Slow(LOAD_LIMIT.as_secs()))
        );
        // RLVa locks it meanwhile
        assert_eq!(wear_refusal(&inv, DEMO_OLD_STYLE, false), Some(window::Skip::Locked));
        // three items left: a plain folder, whose items can still be worn
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").items.truncate(3);
        assert!(!wearables(&inv, DEMO_OLD_STYLE).is_empty());
        let refusal = wear_refusal(&inv, DEMO_OLD_STYLE, true);
        assert_eq!(refusal, Some(window::Skip::Gone));
        assert_eq!(wear_step(refusal, true, secs(1)), WearStep::Skip(window::Skip::Gone));
        assert_eq!(wear_step(refusal, false, secs(1)), WearStep::Skip(window::Skip::Gone));
    }

    /// Stop leaves the picture on its way as it is: its row says it is saved,
    /// or why not, once that is known.
    #[test]
    fn a_picture_still_saving_at_stop_says_how_it_ended() {
        let entry = |chosen, state| Entry {
            outfit: Uuid::nil(),
            chosen,
            had_picture: false,
            locked: false,
            empty: false,
            state,
            picture: None,
        };
        let stopped = || {
            let mut entries = vec![
                entry(true, State::Done { missing: 1 }),
                entry(true, State::Saving { missing: 2 }),
                entry(true, State::Waiting),
                entry(false, State::Waiting),
            ];
            stop_entries(&mut entries);
            entries
        };
        let states = |e: Vec<Entry>| e.into_iter().map(|e| e.state).collect::<Vec<_>>();
        let expected = |second| vec![State::Done { missing: 1 }, second, State::NotDone, State::Waiting];
        assert_eq!(states(stopped()), expected(State::Saving { missing: 2 }));
        let mut entries = stopped();
        picture_ended(&mut entries, None);
        assert_eq!(states(entries), expected(State::Done { missing: 2 }));
        let mut entries = stopped();
        picture_ended(&mut entries, Some("no longer an outfit"));
        assert_eq!(states(entries), expected(State::Failed("no longer an outfit".to_owned())));
    }

    /// All ticks every outfit the batch can wear, then none; Without
    /// picture puts the opening choice back. Locked and empty outfits stay
    /// unticked throughout.
    #[test]
    fn all_and_without_picture_tick_only_what_can_be_worn() {
        let entry = |had_picture, locked, empty| Entry {
            outfit: Uuid::nil(),
            chosen: false,
            had_picture,
            locked,
            empty,
            state: State::Waiting,
            picture: None,
        };
        let mut entries = vec![
            entry(false, false, false),
            entry(true, false, false),
            entry(false, true, false),
            entry(false, false, true),
            entry(true, false, false),
        ];
        let ticked = |e: &[Entry]| e.iter().map(|e| e.chosen).collect::<Vec<_>>();
        select_missing(&mut entries);
        assert_eq!(ticked(&entries), [true, false, false, false, false], "the opening choice");
        assert!(at_default(&entries));
        // a partial choice of the user's, then All
        entries[4].chosen = true;
        assert!(!at_default(&entries));
        set_all(&mut entries, true);
        assert_eq!(ticked(&entries), [true, true, false, false, true]);
        set_all(&mut entries, false);
        assert_eq!(ticked(&entries), [false; 5]);
        select_missing(&mut entries);
        assert_eq!(ticked(&entries), [true, false, false, false, false]);
    }
}
