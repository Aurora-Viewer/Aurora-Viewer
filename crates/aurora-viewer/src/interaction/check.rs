//! The check before a payment or a purchase: the region confirms the object.
//!
//! An object on screen may come from the object cache and be out of date. So
//! the region is asked first what it has at the local ids of the prim clicked
//! and of its root (`NetCommand::CheckObjects`), whichever way the window was
//! opened. The other questions leave with this one, and their answers wait for
//! it: in the usual case the window is as fast as without it.
//!
//! A menu or a window about an object keeps it as it was shown when it came
//! up (`Interactions::hold`), and closes when the object has changed. The user
//! then picks it again as it is now, in the world
//! (`Interactions::pick_again`) or in Area Search.

use super::*;
use crate::world::objects::Object;
use aurora_net::RegionHandle;
use aurora_prim::VolumeParams;
use glam::{Quat, Vec3};

/// How long the region may take to answer.
const PATIENCE: Duration = Duration::from_secs(10);
/// How far from where it was shown the region may have a saved object (m), its
/// speed aside. The simulator's own rounding of a moved object is a few mm.
const REACH: f32 = 0.5;
/// How much further a moving one may be (m).
const DRIFT: f32 = 2.5;

/// Why a window closed without a payment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The object has changed: the region has another one there, or has this
    /// one elsewhere.
    AnotherObject,
    /// The region did not answer in time.
    NoAnswer,
}

impl Refusal {
    pub fn text(self) -> &'static str {
        match self {
            Refusal::AnotherObject => aurora_i18n::tr!("interaction-object-changed-nothing-was-paid"),
            Refusal::NoAnswer => aurora_i18n::tr!("interaction-object-not-confirmed-nothing-was-paid"),
        }
    }
}

/// A prim as the scene shows it, or as the region says it is.
#[derive(Clone, Copy)]
struct Prim {
    local_id: u32,
    id: Uuid,
    parent: u32,
    position: Vec3,
    rotation: Quat,
    /// None in the compressed form of an answer.
    velocity: Vec3,
    scale: Vec3,
    volume: VolumeParams,
}

impl From<&Object> for Prim {
    fn from(o: &Object) -> Prim {
        Prim {
            local_id: o.key.local_id,
            id: o.full_id,
            parent: o.parent_id,
            position: o.position,
            rotation: o.rotation,
            velocity: o.velocity,
            scale: o.scale,
            volume: o.volume,
        }
    }
}

impl From<&ObjectUpdate> for Prim {
    fn from(u: &ObjectUpdate) -> Prim {
        Prim {
            local_id: u.local_id,
            id: u.full_id,
            parent: u.parent_id,
            position: u.position,
            rotation: u.rotation,
            velocity: u.velocity,
            scale: u.scale,
            volume: u.volume,
        }
    }
}

/// Whether what the region has (`truth`, as far as it is known) is not what
/// was shown `since` ago. The prim picked comes first, then its root when it
/// is not the root itself. Its look and its place count only when some of it
/// was `saved`: what the region has sent may have moved or changed since.
fn differs(shown: &[Prim], truth: &[Option<Prim>], saved: bool, since: Duration) -> bool {
    let mut known = shown.iter().zip(truth).filter_map(|(s, t)| Some((s, t.as_ref()?)));
    if known.any(|(s, t)| (s.local_id, s.id, s.parent) != (t.local_id, t.id, t.parent)) {
        return true;
    }
    if !saved {
        return false;
    }
    let reshaped = |t: &Prim| t.volume != shown[0].volume || !t.scale.abs_diff_eq(shown[0].scale, 0.01);
    if truth[0].as_ref().is_some_and(reshaped) {
        return true;
    }
    let all: Option<Vec<Prim>> = truth.iter().copied().collect();
    all.is_some_and(|truth| moved(shown, &truth, since))
}

/// Whether the prim picked is out of `REACH` of where it was shown, by its
/// centre and by the turn of its corners.
fn moved(shown: &[Prim], truth: &[Prim], since: Duration) -> bool {
    // (a child's place is in the frame of its root)
    let place = |prims: &[Prim]| {
        prims.iter().fold((Vec3::ZERO, Quat::IDENTITY), |(at, turn), p| {
            (p.position + p.rotation * at, p.rotation * turn)
        })
    };
    let ((at, turn), (true_at, true_turn)) = (place(shown), place(truth));
    let corner = shown[0].scale / 2.0;
    let swing = [
        Vec3::ONE,
        Vec3::new(-1.0, 1.0, 1.0),
        Vec3::new(1.0, -1.0, 1.0),
        Vec3::new(1.0, 1.0, -1.0),
    ]
    .map(|side| (turn * (corner * side)).distance(true_turn * (corner * side)))
    .into_iter()
    .fold(0.0, f32::max);
    let speed = shown.iter().chain(truth).map(|p| p.velocity.length()).fold(0.0, f32::max);
    // (its last report may be a second old)
    let drift = (speed * (since.as_secs_f32() + 1.0)).min(DRIFT);
    let off = at.distance(true_at) + swing;
    off.is_nan() || off > REACH + drift
}

/// What a menu or a window about an object belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Holder {
    Menu,
    Tip,
    Profile,
    AreaSearch,
    Contents,
}

/// An object as the user saw it when they picked it.
pub struct Picked {
    region: RegionHandle,
    prims: Vec<Prim>,
    /// Some of it is known from the object cache alone (`Object::saved`).
    saved: bool,
    since: Instant,
}

impl Picked {
    fn of(world: &World, idx: usize) -> Option<Picked> {
        let clicked = world.objects.get(idx)?;
        let root = world.objects.get(root(world, idx)?.0)?;
        let parts = [Some(clicked), (root.key != clicked.key).then_some(root)];
        Some(Picked {
            region: clicked.key.region,
            prims: parts.iter().flatten().map(|&o| o.into()).collect(),
            saved: parts.iter().flatten().any(|o| o.saved),
            since: Instant::now(),
        })
    }

    fn is(&self, id: Uuid) -> bool {
        self.prims[0].id == id
    }

    /// The prim picked or its root.
    fn names(&self, id: Uuid) -> bool {
        self.prims.iter().any(|p| p.id == id)
    }

    /// Whether the scene still has what was picked. What the region has sent
    /// may go where it wants from there.
    fn stands(&mut self, world: &World) -> bool {
        if !self.saved {
            return true;
        }
        let key = |p: &Prim| ObjKey {
            region: self.region,
            local_id: p.local_id,
        };
        let objects: Option<Vec<&Object>> = self
            .prims
            .iter()
            .map(|p| world.objects.index_of(&key(p)).and_then(|i| world.objects.get(i)))
            .collect();
        let Some(objects) = objects else { return false };
        let now: Vec<_> = objects.iter().map(|&o| Some(o.into())).collect();
        let stands = !differs(&self.prims, &now, true, self.since.elapsed());
        // (what was not the same once never is again)
        self.saved = !stands || objects.iter().any(|o| o.saved);
        stands
    }
}

/// The check of a window, and what came for it meanwhile.
pub(super) struct Check {
    number: u64,
    shown: Vec<Prim>,
    /// `Picked::saved` when the window was opened.
    saved: bool,
    truth: Vec<Option<Prim>>,
    pub props: Option<ObjectProps>,
    pub prices: Option<(i32, Vec<i32>)>,
    pub inventory: Option<Result<Vec<TaskItem>, String>>,
}

impl Interactions {
    /// What a menu or a window is about: kept as it is shown when it comes
    /// up, until it is about another object or none. The region is asked for
    /// what only the object cache has said.
    pub fn hold(&mut self, holder: Holder, object: Option<Uuid>, world: &World) -> Option<NetCommand> {
        let held = self.picks.get(&holder);
        if held.is_some_and(|h| object.is_some_and(|id| h.is(id))) {
            return None;
        }
        self.picks.remove(&holder);
        let picked = Picked::of(world, world.objects.index_of_uuid(&object?)?)?;
        let ask = picked.saved.then(|| NetCommand::RequestObjects {
            handle: picked.region,
            local_ids: picked.prims.iter().map(|p| p.local_id).collect(),
        });
        // (a tip is on what the pointer rests on in the world, and a row of
        // Area Search is newly selected: `refuse`)
        if matches!(holder, Holder::Tip | Holder::AreaSearch) {
            self.refused.retain(|id| !picked.names(*id));
        }
        self.picks.insert(holder, picked);
        ask
    }

    /// These objects are not what the user picked. Area Search clears its
    /// selection with them (`AreaSearchUi::drop_objects`): a row selected after
    /// this is a new choice, be it the same one.
    pub fn refuse(&mut self, objects: &[Uuid]) {
        self.refused.extend(objects);
        self.picks
            .retain(|holder, picked| *holder != Holder::AreaSearch || !objects.iter().any(|&id| picked.is(id)));
    }

    /// The user points at this object in the world, as it is now.
    pub fn pick_again(&mut self, world: &World, idx: usize) {
        if !self.refused.is_empty()
            && let Some(picked) = Picked::of(world, idx)
        {
            self.refused.retain(|id| !picked.names(*id));
        }
    }

    /// The objects held (`hold`) that are not what was picked: whatever is
    /// about them closes.
    pub fn no_longer_held(&mut self, world: &World) -> Vec<Uuid> {
        let gone = self.picks.extract_if(|_, picked| !picked.stands(world));
        gone.flat_map(|(_, picked)| picked.prims).map(|p| p.id).collect()
    }

    /// Opens the Pay or Buy window of `target`, with nothing shown nor paid
    /// before the region has confirmed its object. An error when the scene
    /// knows already that the region has another object there.
    pub fn open_checked(&mut self, world: &World, target: Target) -> Result<Vec<NetCommand>, Refusal> {
        // the target may be older than the scene
        let is_target = |p: &Picked| {
            let paid = |prim: &Prim| (p.region, prim.local_id, prim.id) == (target.key.region, target.key.local_id, target.object);
            p.is(target.clicked_id) && p.prims.last().is_some_and(|r| r.id == target.root) && p.prims.iter().any(paid)
        };
        let refused = |id: Uuid| self.refused.contains(&id);
        if refused(target.clicked_id) || refused(target.root) {
            return Err(Refusal::AnotherObject);
        }
        let picked = world.objects.index_of(&target.clicked).and_then(|idx| Picked::of(world, idx));
        let Some(picked) = picked.filter(is_target) else {
            return Err(Refusal::AnotherObject);
        };
        let displaced = |p: &Prim| {
            world.objects.is_displaced(&ObjKey {
                region: picked.region,
                local_id: p.local_id,
            })
        };
        let mut held = self.picks.values_mut().filter(|h| h.is(target.clicked_id));
        if picked.prims.iter().any(displaced) || held.any(|h| !h.stands(world)) {
            return Err(Refusal::AnotherObject);
        }
        self.checks += 1;
        let ask = NetCommand::CheckObjects {
            handle: picked.region,
            check: self.checks,
            local_ids: picked.prims.iter().map(|p| p.local_id).collect(),
        };
        let mut out = vec![ask];
        out.extend(self.open(target));
        if let Some(d) = &mut self.dialog {
            d.check = Some(Check {
                number: self.checks,
                truth: vec![None; picked.prims.len()],
                saved: picked.saved,
                shown: picked.prims,
                props: None,
                prices: None,
                inventory: None,
            });
        }
        Ok(out)
    }

    /// What the region has at local ids it was asked about by the check
    /// `number`. The window goes on once each is what was shown; its target
    /// when it is closed instead.
    pub fn on_objects_answered(&mut self, region: RegionHandle, number: u64, objects: &[ObjectUpdate]) -> Option<(Target, Refusal)> {
        let d = self.dialog.as_mut().filter(|d| d.target.clicked.region == region)?;
        let check = d.check.as_mut().filter(|c| c.number == number)?;
        let waited = d.opened.elapsed();
        for o in objects {
            let asked = check.shown.iter().position(|p| p.local_id == o.local_id);
            if let Some(truth) = asked.map(|i| &mut check.truth[i]) {
                truth.get_or_insert_with(|| o.into());
            }
        }
        let refusal = if waited > PATIENCE {
            Some(Refusal::NoAnswer)
        } else {
            differs(&check.shown, &check.truth, check.saved, waited).then_some(Refusal::AnotherObject)
        };
        if let Some(refusal) = refusal {
            return self.dialog.take().map(|d| (d.target, refusal));
        }
        if check.truth.iter().all(Option::is_some)
            && let Some(check) = d.check.take()
        {
            log::debug!("object {} confirmed by its region in {waited:.0?}", d.target.object);
            (d.props, d.prices, d.inventory) = (check.props, check.prices, check.inventory);
        }
        None
    }

    /// Closes the window of an object the region has not confirmed in
    /// time. True once, when it does.
    pub fn check_expired(&mut self) -> bool {
        let expired = self
            .dialog
            .as_ref()
            .is_some_and(|d| d.check.is_some() && d.opened.elapsed() > PATIENCE);
        if expired {
            self.dialog = None;
        }
        expired
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{index, world};
    use super::*;

    const PRICE: i32 = 25;

    /// What the region answers when it has just what the scene shows.
    fn unchanged(w: &World, commands: &[NetCommand]) -> Vec<ObjectUpdate> {
        let NetCommand::CheckObjects { handle, local_ids, .. } = &commands[0] else {
            panic!("the region is asked first: {commands:?}");
        };
        let object = |&local_id: &u32| {
            let key = ObjKey { region: *handle, local_id };
            crate::build::replace::demo_update(w.objects.get(w.objects.index_of(&key).unwrap()).unwrap())
        };
        local_ids.iter().map(object).collect()
    }

    fn props(target: &Target) -> ObjectProps {
        ObjectProps {
            object_id: target.root,
            name: "Vendor".into(),
            sale_type: 2,
            sale_price: PRICE,
            ..Default::default()
        }
    }

    /// A world with L$, the Pay window of a child of a linkset or the Buy
    /// window of its root opened with the check, and everything the region
    /// says of the object already there. `saved`: the root is known from the
    /// object cache alone.
    fn opened(action: Action, saved: bool) -> (World, Interactions, Target, Vec<ObjectUpdate>) {
        let mut w = world();
        w.balance = Some(1000);
        w.inventory.root = Uuid::from_u128(60);
        let child = index(&w, 974);
        w.objects.get_mut(child).unwrap().update_flags |= 1 << 9;
        let target = menu_target(&w, child, action).unwrap();
        if saved {
            let root = w.objects.index_of_uuid(&target.root).unwrap();
            let key = w.objects.get(root).unwrap().key;
            w.objects.mark_saved(&key);
        }
        let mut state = Interactions::default();
        let commands = state.open_checked(&w, target).expect("asked");
        assert!(commands.len() > 1, "the other questions leave at once");
        state.on_properties(&[props(&target)]);
        state.on_prices(target.object, -2, vec![PRICE]);
        state.on_purchase_inventory(target.root, &Ok(Vec::new()));
        let answers = unchanged(&w, &commands);
        assert_eq!(answers.len(), 2, "the prim clicked and its root");
        (w, state, target, answers)
    }

    /// The window has nothing to show and nothing to confirm before both
    /// local ids are answered for; then it has all that came meanwhile.
    #[test]
    fn nothing_is_shown_nor_paid_before_the_region_confirms_the_object() {
        for action in [Action::Pay, Action::Buy] {
            let (w, mut state, target, answers) = opened(action, false);
            let empty = |state: &Interactions| {
                let d = state.dialog.as_ref().unwrap();
                d.props.is_none() && d.prices.is_none() && d.inventory.is_none()
            };
            assert!(empty(&state) && state.confirm(&w, Some(PRICE)).is_none());
            // (the answer of another region is not this one's)
            assert!(state.on_objects_answered(target.clicked.region + 1, 1, &answers).is_none());
            assert!(state.on_objects_answered(target.clicked.region, 1, &answers[..1]).is_none());
            assert!(empty(&state) && state.confirm(&w, Some(PRICE)).is_none());
            assert!(state.on_objects_answered(target.clicked.region, 1, &answers[1..]).is_none());
            match (action, state.confirm(&w, Some(PRICE))) {
                (Action::Pay, Some(NetCommand::PayObject { object, amount: PRICE, .. })) => assert_eq!(object, target.clicked_id),
                (
                    Action::Buy,
                    Some(NetCommand::BuyObject {
                        local_id, price: PRICE, ..
                    }),
                ) => assert_eq!(local_id, 971),
                (_, command) => panic!("{command:?}"),
            }
        }
    }

    /// Whatever the region has otherwise than the scene shows it closes the
    /// window: either id or both, and whose part it is; of an object known
    /// from the cache also where it stands, its size and shape.
    #[test]
    fn an_object_that_changed_is_not_paid() {
        let other = Uuid::from_u128(0xabc);
        type Change = (&'static str, bool, fn(&mut [ObjectUpdate], Uuid));
        let changes: [Change; 9] = [
            ("the id of the prim", true, |a, other| a[0].full_id = other),
            ("the id of the root", true, |a, other| a[1].full_id = other),
            ("both ids", true, |a, _| {
                let id = a[0].full_id;
                a[0].full_id = std::mem::replace(&mut a[1].full_id, id);
            }),
            ("its parent", true, |a, _| a[0].parent_id = 0),
            ("its place in the linkset", false, |a, _| a[0].position.x += 1.0),
            ("the place of the linkset", false, |a, _| a[1].position.z += 3000.0),
            ("its turn", false, |a, _| {
                a[0].scale.z = 20.0;
                a[1].rotation *= Quat::from_rotation_x(0.5);
            }),
            ("its size", false, |a, _| a[0].scale *= 0.5),
            ("its shape", false, |a, _| a[0].volume.profile.hollow = 0.9),
        ];
        for action in [Action::Pay, Action::Buy] {
            for (what, always, change) in changes {
                for saved in [true, false] {
                    let (w, mut state, target, mut answers) = opened(action, saved);
                    change(&mut answers, other);
                    let refused = state.on_objects_answered(target.clicked.region, 1, &answers);
                    let expected = (saved || always).then_some((target.clicked_id, Refusal::AnotherObject));
                    assert_eq!(refused.map(|(t, why)| (t.clicked_id, why)), expected, "{what}, saved {saved}");
                    let paid = state.dialog.is_some() && state.confirm(&w, Some(PRICE)).is_some();
                    assert_eq!(paid, expected.is_none(), "{what}, saved {saved}");
                }
            }
        }
    }

    /// An object that the region has sent moves on after its last report,
    /// slowly and for long: it is the same one. A saved one is where it was
    /// shown, or a little further when it moves.
    #[test]
    fn a_moving_object_can_be_paid() {
        for (saved, metres, speed, paid) in [
            (false, 10.0, 1.0, true),
            (true, 10.0, 1.0, false),
            (true, 2.0, 5.0, true),
            (true, DRIFT + 1.0, 200.0, false),
        ] {
            let (_, mut state, target, mut answers) = opened(Action::Pay, saved);
            answers[1].position.x += metres;
            answers[1].velocity.x = speed;
            let refused = state.on_objects_answered(target.clicked.region, 1, &answers).is_some();
            assert_eq!(!refused, paid, "saved {saved}, {metres} m at {speed} m/s");
            assert_eq!(state.dialog.is_some_and(|d| d.check.is_none()), paid);
        }
    }

    /// An answer is for one press, once, and in time.
    #[test]
    fn a_check_belongs_to_one_press() {
        // after the deadline, though nobody has looked at the clock since
        let (w, mut state, target, answers) = opened(Action::Pay, false);
        let region = target.clicked.region;
        state.dialog.as_mut().unwrap().opened -= PATIENCE + Duration::from_secs(1);
        let late = state.on_objects_answered(region, 1, &answers);
        assert_eq!(late.map(|(_, why)| why), Some(Refusal::NoAnswer));
        assert!(state.dialog.is_none() && !state.check_expired(), "said once");
        // the answer to a window that another one has replaced
        state.open_checked(&w, target).expect("asked");
        state.open_checked(&w, target).expect("asked again");
        assert!(state.on_objects_answered(region, 2, &answers).is_none());
        assert!(state.dialog.as_ref().unwrap().check.is_some());
        // the first answer counts, and none after the window has it all
        let mut other = answers.clone();
        other[0].full_id = Uuid::from_u128(0xabc);
        assert!(state.on_objects_answered(region, 3, &answers[..1]).is_none());
        assert!(state.on_objects_answered(region, 3, &other[..1]).is_none());
        assert!(state.on_objects_answered(region, 3, &answers[1..]).is_none());
        assert!(state.dialog.as_ref().unwrap().check.is_none());
        assert!(state.on_objects_answered(region, 3, &other).is_none());
        assert!(state.dialog.is_some());
        // no window at all
        state.dialog = None;
        assert!(state.on_objects_answered(region, 3, &answers).is_none() && state.dialog.is_none());
    }

    /// The scene once the region has sent, for a saved object, what `truth`
    /// makes of it.
    fn sent(w: &mut World, idx: usize, truth: impl Fn(&mut ObjectUpdate)) {
        let o = w.objects.get(idx).unwrap();
        let (handle, local_id, mut update) = (o.key.region, o.key.local_id, crate::build::replace::demo_update(o));
        truth(&mut update);
        if update.local_id != local_id {
            let local_ids = vec![local_id];
            w.apply(aurora_net::NetEvent::ObjectsKilled { handle, local_ids });
        }
        w.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![update],
        });
    }

    /// A menu or a window that came up on a saved object is about that one,
    /// where it was shown: once the region has it elsewhere, nothing pressed
    /// there opens a window for it, a first time or again after a refusal.
    #[test]
    fn a_window_is_about_the_object_that_was_picked() {
        type Truth = fn(&mut ObjectUpdate);
        let truths: [Truth; 3] = [
            |u| u.local_id = 4000,
            |u| u.position.z += 3000.0,
            |u| (u.local_id, u.position.x) = (4000, u.position.x + 20.0),
        ];
        for truth in truths {
            let mut w = world();
            let idx = index(&w, 972);
            let (key, id) = w.objects.get(idx).map(|o| (o.key, o.full_id)).unwrap();
            w.objects.mark_saved(&key);
            let mut state = Interactions::default();
            let ask = state.hold(Holder::Profile, Some(id), &w);
            assert!(matches!(ask, Some(NetCommand::RequestObjects { local_ids, .. }) if local_ids == [972]));
            assert!(state.hold(Holder::Profile, Some(id), &w).is_none(), "asked once");
            assert!(state.no_longer_held(&w).is_empty());

            sent(&mut w, idx, truth);
            let pay = |w: &World| menu_target(w, w.objects.index_of_uuid(&id).unwrap(), Action::Pay).unwrap();
            for _ in 0..2 {
                assert_eq!(state.open_checked(&w, pay(&w)).err(), Some(Refusal::AnotherObject));
                assert!(state.dialog.is_none());
            }
            let ids = state.no_longer_held(&w);
            assert_eq!(ids, [id], "the window closes");
            // and whatever else still names it opens nothing for it
            state.refuse(&ids);
            assert!(state.hold(Holder::Profile, Some(id), &w).is_none(), "the region has sent it");
            assert_eq!(state.open_checked(&w, pay(&w)).err(), Some(Refusal::AnotherObject));
            // picked in the world again, another object first
            state.pick_again(&w, index(&w, 974));
            assert!(state.open_checked(&w, pay(&w)).is_err());
            state.pick_again(&w, w.objects.index_of_uuid(&id).unwrap());
            assert!(state.open_checked(&w, pay(&w)).is_ok());
        }
    }

    /// A refusal clears the selection of Area Search: the row can be paid
    /// once the user has selected it again, however fast.
    #[test]
    fn a_row_selected_again_can_be_paid() {
        let w = world();
        let idx = index(&w, 972);
        let id = w.objects.get(idx).map(|o| o.full_id).unwrap();
        let target = menu_target(&w, idx, Action::Pay).unwrap();
        let mut state = Interactions::default();
        state.hold(Holder::AreaSearch, Some(id), &w);
        state.refuse(&[id]);
        assert!(state.open_checked(&w, target).is_err());
        state.hold(Holder::AreaSearch, Some(id), &w);
        assert!(state.open_checked(&w, target).is_ok());
    }

    /// An object that is what it was shown to be goes where it wants after
    /// that: its window stays.
    #[test]
    fn a_window_follows_an_object_the_region_has_sent() {
        let mut w = world();
        let idx = index(&w, 972);
        let (key, id) = w.objects.get(idx).map(|o| (o.key, o.full_id)).unwrap();
        w.objects.mark_saved(&key);
        let mut state = Interactions::default();
        state.hold(Holder::Profile, Some(id), &w);
        sent(&mut w, idx, |_| ());
        assert!(state.no_longer_held(&w).is_empty());
        sent(&mut w, idx, |u| u.position.x += 30.0);
        assert!(state.no_longer_held(&w).is_empty());
        let target = menu_target(&w, idx, Action::Pay).unwrap();
        assert!(state.open_checked(&w, target).is_ok());
        // its window closes: nothing is held
        assert!(state.hold(Holder::Profile, None, &w).is_none() && state.picks.is_empty());
    }

    #[test]
    fn a_region_that_does_not_answer_ends_the_window() {
        let (w, mut state, target, answers) = opened(Action::Pay, false);
        assert!(!state.check_expired());
        state.dialog.as_mut().unwrap().opened -= PATIENCE + Duration::from_secs(1);
        assert!(state.check_expired());
        assert!(!state.check_expired(), "said once");
        // too late
        assert!(state.on_objects_answered(target.clicked.region, 1, &answers).is_none());
        assert!(state.confirm(&w, Some(PRICE)).is_none());
        // a confirmed window has all the time of the user
        let (_, mut state, target, answers) = opened(Action::Pay, false);
        state.on_objects_answered(target.clicked.region, 1, &answers);
        state.dialog.as_mut().unwrap().opened -= PATIENCE * 100;
        assert!(!state.check_expired());
    }

    /// The region has sent another object at the local id of one still in the
    /// scene (its saved copy was out of date): no question left.
    #[test]
    fn an_object_whose_local_id_another_one_has_is_refused_at_once() {
        let mut w = world();
        let idx = index(&w, 972);
        let shown = w.objects.get(idx).unwrap();
        let handle = shown.key.region;
        let mut sent = crate::build::replace::demo_update(shown);
        sent.full_id = Uuid::from_u128(0xabc);
        w.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![sent],
        });
        let mut state = Interactions::default();
        let target = menu_target(&w, index(&w, 972), Action::Pay).unwrap();
        assert!(matches!(state.open_checked(&w, target), Err(Refusal::AnotherObject)));
        assert!(state.dialog.is_none());
        let true_one = w.objects.index_of_uuid(&Uuid::from_u128(0xabc)).unwrap();
        let target = menu_target(&w, true_one, Action::Pay).unwrap();
        assert!(state.open_checked(&w, target).is_ok());
    }
}
