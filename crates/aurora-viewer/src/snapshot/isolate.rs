// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloater360capture.cpp, newview/llfloater360capture.h
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Photo isolation (issue #977; an Aurora addition, the Legacy Viewer has
//! none): the photo shows our own avatar alone, or the avatars and objects
//! the photographer chose, everything else left out. A choice is a whole
//! avatar with what it wears, or a whole linkset: what is clicked is
//! followed up to its root. With the transparent background (the default)
//! the sky, the terrain, the water and the clouds are not drawn either,
//! and the photo keeps its alpha: a PNG with nothing around the subject.
//! The other way to choose keeps the scene as it is and leaves out every
//! avatar but those picked ([`Mode::Avatars`], issue #7672), whoever comes
//! there meanwhile; its list is its own, so neither choice changes the
//! other.
//!
//! The scene flags what is left out for the GPU lists ([`object_view`]): a
//! linkset left out is only unseen (`object_flags::UNSEEN`: it still
//! casts its shadow and lights the reflections, so the subject keeps the
//! scene's light, #2316), an avatar left out is gone with what it wears
//! (`object_flags::HIDDEN`); the particles, name plates and water effects
//! read [`object_visible`]. While choosing in the scene everything
//! is drawn, the chosen ones outlined, so that anything can be clicked.
//!
//! Our worn HUDs are chosen the same way in the photo mode (AV-5673; the
//! Second Life viewer, Firestorm and Alchemy only have every HUD or none in
//! a snapshot). They are listed apart ([`Isolation::huds`]): the interface
//! draws them, not the scene, and the Director, which shares the isolation,
//! films without them. Once one is chosen the chosen ones alone show
//! ([`huds_isolated`]); with no avatar nor object beside them they fill the
//! photo's frame, unless `fill_huds` is off.

use uuid::Uuid;

/// What the photo shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    /// Everything.
    #[default]
    Off,
    /// Our own avatar alone.
    Own,
    /// The avatars and objects chosen.
    Chosen,
    /// The whole scene, with no avatar but those picked (none picked: no
    /// avatar at all, ours included).
    Avatars,
    /// Everything but the other avatars (and what they wear): the outfit
    /// portrait in its region (`snapshot::portrait`).
    OthersHidden,
}

impl Mode {
    /// Whether what is around the subjects stays in the photo (the sky, the
    /// ground, the portals): the background is never left empty then.
    pub fn keeps_scene(self) -> bool {
        matches!(self, Mode::Off | Mode::Avatars)
    }

    /// Whether the mode has a list, picked in the scene.
    pub fn uses_list(self) -> bool {
        matches!(self, Mode::Chosen | Mode::Avatars)
    }
}

/// The isolation of the photo session.
#[derive(Debug, Clone, PartialEq)]
pub struct Isolation {
    pub mode: Mode,
    /// The roots chosen (an avatar, or the root prim of a linkset), in the
    /// order they were chosen.
    chosen: Vec<Uuid>,
    /// The avatars shown in `Mode::Avatars`, in the order they were picked.
    avatars: Vec<Uuid>,
    /// The worn HUDs chosen (their root prims), in the order they were
    /// chosen.
    huds: Vec<Uuid>,
    /// HUDs chosen alone are enlarged and centred in the photo's frame;
    /// off, they stay where they sit on the screen.
    pub fill_huds: bool,
    /// Our own avatar (`Mode::Own`).
    own: Uuid,
    /// The background is left empty: no sky, terrain, water or clouds,
    /// and the photo's alpha is kept.
    pub transparent: bool,
    /// Choosing in the scene: everything drawn, the chosen outlined, a
    /// click adds or removes what it lands on.
    pub picking: bool,
    /// The photo mode is open: outside it everything is drawn, the mode and
    /// the choices kept for its next opening.
    pub open: bool,
    /// Bumped when what is drawn changes: the scene flags every object
    /// again.
    pub version: u64,
    /// Every avatar left out, with what it wears, whatever the mode (the
    /// 360° snapshot's "Hide all avatars", LLFloater360Capture's
    /// RENDER_TYPE_AVATAR toggle).
    pub hide_avatars: bool,
}

impl Default for Isolation {
    fn default() -> Self {
        Isolation {
            mode: Mode::Off,
            chosen: Vec::new(),
            avatars: Vec::new(),
            huds: Vec::new(),
            fill_huds: true,
            own: Uuid::nil(),
            transparent: true,
            picking: false,
            open: false,
            version: 0,
            hide_avatars: false,
        }
    }
}

impl Isolation {
    /// The choice decides what is drawn now.
    pub fn applied(&self) -> bool {
        self.open && !self.picking && self.mode != Mode::Off
    }

    /// Something is left out now: the choice, or every avatar.
    pub fn hides(&self) -> bool {
        self.applied() || self.hide_avatars
    }

    /// Every avatar left out (the 360° snapshot's capture), or back.
    pub fn set_hide_avatars(&mut self, on: bool) {
        if self.hide_avatars != on {
            self.hide_avatars = on;
            self.bump();
        }
    }

    /// Nothing but avatars, with what they wear, is left out now.
    pub fn scene_whole(&self) -> bool {
        !self.applied() || self.mode.keeps_scene()
    }

    /// The background is left empty now (and the photo keeps its alpha).
    pub fn empty_background(&self) -> bool {
        self.applied() && self.transparent && !self.mode.keeps_scene()
    }

    /// The avatars left out take their worn lights with them: the scene is
    /// in the photo, where a face light without its wearer would show.
    pub fn drops_worn_lights(&self) -> bool {
        self.applied() && self.mode == Mode::Avatars
    }

    /// Whether the avatar or linkset whose root is `root` is drawn;
    /// `avatar`: that root is an avatar.
    pub fn root_visible(&self, root: &Uuid, avatar: bool) -> bool {
        if !self.applied() {
            return true;
        }
        match self.mode {
            Mode::Off => true,
            Mode::Own => *root == self.own,
            Mode::Chosen => self.chosen.contains(root),
            Mode::Avatars => !avatar || self.avatars.contains(root),
            Mode::OthersHidden => !avatar || *root == self.own,
        }
    }

    /// Whether `root` is in the mode's list, or a HUD chosen beside it.
    pub fn is_listed(&self, root: &Uuid) -> bool {
        self.listed().contains(root) || (self.mode != Mode::Avatars && self.huds.contains(root))
    }

    /// The mode's list: the avatars shown in `Mode::Avatars`, else the
    /// avatars and objects chosen.
    pub fn listed(&self) -> &[Uuid] {
        match self.mode {
            Mode::Avatars => &self.avatars,
            _ => &self.chosen,
        }
    }

    fn listed_mut(&mut self) -> &mut Vec<Uuid> {
        match self.mode {
            Mode::Avatars => &mut self.avatars,
            _ => &mut self.chosen,
        }
    }

    /// Whether a root can be picked in the mode (`avatar`: it is an avatar):
    /// `Mode::Avatars` lists avatars alone.
    pub fn pickable(&self, avatar: bool) -> bool {
        avatar || self.mode != Mode::Avatars
    }

    /// Whether the pointer names the root it is over: what a click would
    /// pick while choosing. A camera preset looking for its anchor object
    /// uses the same pointer, whatever the mode.
    pub fn names(&self, avatar: bool) -> bool {
        !self.picking || self.pickable(avatar)
    }

    /// What the pointer is on, of the root of the face in `front` and of
    /// the one of the solid face `behind` it, each with whether it is an
    /// avatar: the front one, but where avatars alone are picked, one behind
    /// a pane of glass or a light beam is reached through it.
    pub fn reached<T>(&self, front: Option<(T, bool)>, behind: Option<(T, bool)>) -> Option<(T, bool)> {
        let through = self.picking && self.mode == Mode::Avatars && !front.as_ref().is_some_and(|(_, avatar)| *avatar);
        if through { behind } else { front }
    }

    /// The HUDs chosen.
    pub fn huds(&self) -> &[Uuid] {
        &self.huds
    }

    /// A click chooses HUDs too: not where avatars alone are picked.
    pub fn picks_huds(&self) -> bool {
        self.picking && self.mode == Mode::Chosen
    }

    /// The HUDs chosen are the only ones shown now.
    fn isolates_huds(&self) -> bool {
        self.applied() && self.mode == Mode::Chosen && !self.huds.is_empty()
    }

    /// HUDs are chosen, with no avatar nor object beside them.
    pub fn huds_alone(&self) -> bool {
        self.mode == Mode::Chosen && self.chosen.is_empty() && !self.huds.is_empty()
    }

    /// A click on the HUD whose root is `root` while choosing: as
    /// [`Self::toggle`]. No object of the scene changes.
    pub fn toggle_hud(&mut self, root: Uuid) -> bool {
        if let Some(i) = self.huds.iter().position(|id| *id == root) {
            self.huds.remove(i);
            false
        } else {
            self.huds.push(root);
            true
        }
    }

    /// A click on `root` while choosing: added to the mode's list, or
    /// removed when it was in it. True when added.
    pub fn toggle(&mut self, root: Uuid) -> bool {
        let list = self.listed_mut();
        let added = if let Some(i) = list.iter().position(|id| *id == root) {
            list.remove(i);
            false
        } else {
            list.push(root);
            true
        };
        self.choice_changed();
        added
    }

    pub fn remove(&mut self, root: &Uuid) {
        self.huds.retain(|id| id != root);
        let list = self.listed_mut();
        if let Some(i) = list.iter().position(|id| id == root) {
            list.remove(i);
            self.choice_changed();
        }
    }

    /// Forget the roots that left the scene (a teleport, an avatar gone, a
    /// HUD taken off).
    pub fn retain(&mut self, mut present: impl FnMut(&Uuid) -> bool) {
        self.huds.retain(|id| present(id));
        let before = self.listed().len();
        self.chosen.retain(|id| present(id));
        self.avatars.retain(|id| present(id));
        if self.listed().len() != before {
            self.choice_changed();
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode {
            let applied = self.applied();
            self.mode = mode;
            if applied || self.applied() {
                self.bump();
            }
        }
    }

    /// Our own avatar, known again at each frame (a relog changes it).
    pub fn set_own(&mut self, own: Uuid) {
        if self.own != own {
            self.own = own;
            if self.applied() && matches!(self.mode, Mode::Own | Mode::OthersHidden) {
                self.bump();
            }
        }
    }

    /// (the renderer's switch alone: no object changes)
    pub fn set_transparent(&mut self, on: bool) {
        self.transparent = on;
    }

    pub fn set_picking(&mut self, on: bool) {
        if self.picking != on {
            let applied = self.applied();
            self.picking = on;
            if applied != self.applied() {
                self.bump();
            }
        }
    }

    /// The photo mode opens or closes (the choosing stops).
    pub fn set_open(&mut self, open: bool) {
        if self.open != open {
            let applied = self.applied();
            self.open = open;
            self.picking = false;
            if applied != self.applied() {
                self.bump();
            }
        }
    }

    /// For a frame that draws a part of a photo: `photo`, the isolation its
    /// shutter found, in the place of the panel's, which is given back to
    /// return once the frame is laid out; None when they are the same. Each
    /// keeps its version, so the scene flags its objects again both ways.
    #[must_use]
    pub fn lend(&mut self, photo: &Isolation) -> Option<Isolation> {
        (*self != *photo).then(|| std::mem::replace(self, photo.clone()))
    }

    fn choice_changed(&mut self) {
        if self.applied() && self.mode.uses_list() {
            self.bump();
        }
    }

    fn bump(&mut self) {
        self.version = self.version.wrapping_add(1);
    }
}

/// What a choice is: the avatar of what it wears, a linkset's root prim, the
/// avatar itself even when seated. None for a HUD (interface, never
/// isolated) or an object whose parent is not known yet.
pub fn root_of(world: &crate::world::World, index: usize) -> Option<(usize, Uuid)> {
    root_including_huds(world, index, false)
}

fn root_including_huds(world: &crate::world::World, index: usize, huds: bool) -> Option<(usize, Uuid)> {
    let mut index = index;
    for _ in 0..64 {
        let object = world.objects.get(index)?;
        if object.is_avatar() || object.parent_id == 0 {
            return Some((index, object.full_id));
        }
        // (the attachment point is the state of a worn root prim; a tree's
        // state is its species, hence the parent)
        if !huds
            && (31..=38).contains(&object.attachment_point())
            && world
                .objects
                .parent_of(object)
                .is_some_and(|p| world.objects.get(p).is_some_and(|a| a.is_avatar()))
        {
            return None;
        }
        index = world.objects.parent_of(object)?;
    }
    None
}

/// The HUDs chosen are the only ones shown, on screen and in the photo. Not
/// in the local studio, a stage of its own that leaves the choices aside.
pub fn huds_isolated(world: &crate::world::World) -> bool {
    !world.avatar_studio && world.photo_isolation.isolates_huds()
}

/// The HUDs chosen are the photo's only subject and fill its frame.
pub fn huds_fill_frame(world: &crate::world::World) -> bool {
    huds_isolated(world) && world.photo_isolation.huds_alone() && world.photo_isolation.fill_huds
}

fn seat_root(world: &crate::world::World, avatar: usize) -> Option<(usize, Uuid)> {
    let object = world.objects.get(avatar).filter(|o| o.is_avatar())?;
    let seat = world.objects.parent_of(object)?;
    let root = root_of(world, seat)?;
    (!world.objects.get(root.0)?.is_avatar()).then_some(root)
}

pub(crate) fn studio_seat(world: &crate::world::World) -> Option<(usize, Uuid)> {
    world.objects.index_of_uuid(&world.agent_id).and_then(|i| seat_root(world, i))
}

pub(crate) fn studio_roots(world: &crate::world::World) -> Vec<Uuid> {
    let mut roots = vec![world.agent_id];
    // the animation editor's couple partner stands on the stage with us
    roots.extend(world.couple_partner);
    // and the mirror of us that is becoming Person B
    roots.extend(world.mirror());
    if let Some((_, seat)) = studio_seat(world) {
        roots.push(seat);
        roots.extend(
            world
                .objects
                .avatars()
                .filter(|(i, _)| seat_root(world, *i).is_some_and(|(_, root)| root == seat))
                .map(|(_, o)| o.full_id),
        );
    }
    roots.sort_unstable();
    roots.dedup();
    roots
}

/// How an object takes part in the frame ([`object_view`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Drawn.
    Drawn,
    /// Left out of the picture only: the scene still has it, so it still
    /// casts its shadow and shows in the reflections and the reflection
    /// probes, and the subject keeps the light of the entire scene (#2316:
    /// an avatar under a roof left out took the full sun, with hard
    /// shadows on the face, and the probes lit it with the open sky).
    Unseen,
    /// Not there at all: no shadow, no reflection.
    Gone,
}

/// How the object at `index` takes part in the frame: in the local studio
/// the live avatar, and what it sits on with the avatars seated on it, are
/// drawn and the rest is gone (the studio is a stage of its own); else
/// under the photo's isolation, or with every avatar hidden (an avatar and
/// what it wears go together). A linkset the photo leaves out is
/// [`View::Unseen`]; an avatar left out is [`View::Gone`] with what it
/// wears: it takes no place among the avatars drawn in full (the scene's
/// avatar limit), so it casts nothing either.
pub fn object_view(world: &crate::world::World, index: usize) -> View {
    let drawn = |on: bool| if on { View::Drawn } else { View::Gone };
    if world.avatar_studio {
        let Some((root_index, root)) = root_including_huds(world, index, true) else {
            return View::Gone;
        };
        if root == world.agent_id || Some(root) == world.couple_partner || world.is_mirror(&root) {
            return View::Drawn;
        }
        let Some((_, seat)) = studio_seat(world) else {
            return View::Gone;
        };
        return drawn(
            root == seat || root_of(world, index).is_some() && seat_root(world, root_index).is_some_and(|(_, root)| root == seat),
        );
    }
    let iso = &world.photo_isolation;
    if !iso.hides() {
        return View::Drawn;
    }
    let Some((root_index, root)) = root_of(world, index) else {
        return View::Drawn;
    };
    let avatar = world.objects.get(root_index).is_some_and(|o| o.is_avatar());
    if iso.hide_avatars && avatar {
        return View::Gone;
    }
    match (iso.root_visible(&root, avatar), avatar) {
        (true, _) => View::Drawn,
        (false, true) => View::Gone,
        (false, false) => View::Unseen,
    }
}

/// Whether the object at `index` is drawn ([`object_view`]): what the
/// particles, the name plates and the water effects follow.
pub fn object_visible(world: &crate::world::World, index: usize) -> bool {
    object_view(world, index) == View::Drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn opened() -> Isolation {
        let mut iso = Isolation::default();
        iso.set_open(true);
        iso.set_own(id(9));
        iso
    }

    /// Whether the scene would flag its objects again (`Scene::sync_photo_isolation`)
    /// and whether the avatar `root` is drawn then.
    fn drawn(seen: &mut u64, iso: &Isolation, root: u128) -> (bool, bool) {
        let again = std::mem::replace(seen, iso.version) != iso.version;
        (again, iso.root_visible(&id(root), true))
    }

    #[test]
    fn every_part_of_a_photo_shows_what_its_shutter_found() {
        let mut iso = opened();
        iso.set_mode(Mode::Chosen);
        iso.toggle(id(5));
        let photo = iso.clone();
        let mut seen = iso.version;
        assert_eq!(iso.lend(&photo), None, "nothing changed: nothing is put aside");
        type Change = fn(&mut Isolation);
        let changes: [(&str, Change); 6] = [
            ("back to the entire scene", |iso| iso.set_mode(Mode::Off)),
            ("My avatar", |iso| iso.set_mode(Mode::Own)),
            ("taken off the list", |iso| iso.remove(&id(5))),
            ("another one chosen", |iso| {
                iso.toggle(id(6));
            }),
            ("it left the scene", |iso| iso.retain(|_| false)),
            ("the photo mode closed", |iso| iso.set_open(false)),
        ];
        for (what, change) in changes {
            change(&mut iso);
            let panel = iso.clone();
            drawn(&mut seen, &iso, 5);
            // a part of the photo
            let aside = iso.lend(&photo).expect(what);
            assert_eq!(drawn(&mut seen, &iso, 5), (true, true), "{what}: what was chosen");
            assert_eq!(drawn(&mut seen, &iso, 6), (false, false), "{what}: nothing else");
            assert!(iso.empty_background(), "{what}: still cut out");
            // then the view again, as the panel left it
            iso = aside;
            assert_eq!(iso, panel, "{what}: the panel's choice is kept");
            assert!(drawn(&mut seen, &iso, 5).0, "{what}: the scene follows the panel again");
            iso = photo.clone();
            seen = iso.version;
        }
    }

    #[test]
    fn a_hud_chosen_is_listed_apart_and_changes_no_object_of_the_scene() {
        let mut iso = opened();
        iso.set_mode(Mode::Chosen);
        let version = iso.version;
        assert!(iso.toggle_hud(id(31)));
        assert!(iso.toggle_hud(id(32)));
        assert_eq!((iso.huds(), iso.listed()), (&[id(31), id(32)][..], &[][..]));
        assert!(iso.is_listed(&id(31)) && iso.isolates_huds() && iso.huds_alone());
        assert!(!iso.toggle_hud(id(32)), "a second click takes it off");
        assert_eq!(iso.version, version, "the scene is not flagged again for a HUD");
        // beside an avatar it is no longer alone
        iso.toggle(id(5));
        assert!(iso.isolates_huds() && !iso.huds_alone());
        // the list's cross, and a HUD taken off
        iso.remove(&id(31));
        assert!(!iso.isolates_huds() && iso.is_listed(&id(5)));
        iso.toggle_hud(id(33));
        iso.retain(|root| *root != id(33));
        assert!(iso.huds().is_empty() && iso.is_listed(&id(5)));
    }

    /// "Avatars" picks avatars alone: the HUDs chosen in "My choice" are
    /// neither listed nor outlined there, and the HUDs switch decides.
    #[test]
    fn picking_avatars_leaves_the_huds_chosen_aside() {
        let mut iso = opened();
        iso.set_mode(Mode::Chosen);
        iso.set_picking(true);
        iso.toggle_hud(id(31));
        assert!(iso.picks_huds() && iso.is_listed(&id(31)));
        iso.set_mode(Mode::Avatars);
        assert!(!iso.picks_huds() && !iso.is_listed(&id(31)));
        iso.set_picking(false);
        assert!(!iso.isolates_huds() && !iso.huds_alone());
        iso.set_mode(Mode::Chosen);
        assert!(iso.isolates_huds() && iso.is_listed(&id(31)), "back to My choice");
    }

    #[test]
    fn the_huds_chosen_show_alone_only_while_the_choice_applies() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.photo_isolation = opened();
        world.photo_isolation.toggle_hud(id(31));
        assert!(!huds_isolated(&world), "the entire scene");
        world.photo_isolation.set_mode(Mode::Own);
        assert!(!huds_isolated(&world), "My avatar keeps the HUDs switch");
        world.photo_isolation.set_mode(Mode::Chosen);
        assert!(huds_isolated(&world) && huds_fill_frame(&world), "the frame filled by default");
        world.photo_isolation.fill_huds = false;
        assert!(huds_isolated(&world) && !huds_fill_frame(&world));
        world.photo_isolation.fill_huds = true;
        world.photo_isolation.set_picking(true);
        assert!(!huds_isolated(&world), "every HUD shows while choosing");
        world.photo_isolation.set_picking(false);
        world.avatar_studio = true;
        assert!(!huds_isolated(&world), "the studio leaves the choices aside");
        world.avatar_studio = false;
        world.photo_isolation.toggle(id(5));
        assert!(
            huds_isolated(&world) && !huds_fill_frame(&world),
            "beside an avatar they keep their place"
        );
        world.photo_isolation.set_open(false);
        assert!(!huds_isolated(&world), "the photo mode closed");
    }

    #[test]
    fn studio_isolates_the_live_avatar_without_replacing_photo_choices() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::hud::events()) {
            world.apply(event);
        }
        world.photo_isolation = opened();
        world.photo_isolation.set_mode(Mode::Chosen);
        world.photo_isolation.toggle(id(99));
        let version = world.photo_isolation.version;
        let position = world.agent.position;
        let yaw = world.agent.yaw;
        let own = world.objects.index_of_uuid(&world.agent_id).expect("demo avatar");
        world.avatar_studio = true;
        assert!(object_visible(&world, own));
        let hud = world
            .objects
            .index_of_uuid(&crate::demo::hud::object(31, false).full_id)
            .expect("own HUD");
        let other_hud = world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == 8241)
            .map(|(i, _)| i)
            .expect("other HUD");
        assert!(object_visible(&world, hud));
        assert!(!object_visible(&world, other_hud));
        let mut hidden = 0;
        for (index, _) in world.objects.iter() {
            if let Some((_, root)) = root_of(&world, index) {
                assert_eq!(object_visible(&world, index), root == world.agent_id);
                hidden += usize::from(root != world.agent_id);
            }
        }
        assert!(hidden > 0, "demo world geometry is left out");
        world.avatar_studio = false;
        assert!(!object_visible(&world, own), "the original photo choice resumes");
        assert_eq!(world.photo_isolation.version, version);
        assert_eq!(world.photo_isolation.listed(), &[id(99)]);
        assert_eq!((world.agent.position, world.agent.yaw), (position, yaw));
    }

    #[test]
    fn a_linkset_left_out_stays_in_the_light_an_avatar_left_out_is_gone() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let agent = world.agent_id;
        world.photo_isolation.set_open(true);
        world.photo_isolation.set_own(agent);
        let views = |world: &crate::world::World| {
            world
                .objects
                .iter()
                .filter_map(|(index, _)| {
                    let (root_index, root) = root_of(world, index)?;
                    let avatar = world.objects.get(root_index).is_some_and(|o| o.is_avatar());
                    Some((root == agent, avatar, object_view(world, index)))
                })
                .collect::<Vec<_>>()
        };
        assert!(
            views(&world).iter().all(|v| v.2 == View::Drawn),
            "nothing left out outside an isolation"
        );
        world.photo_isolation.set_mode(Mode::Own);
        let (mut unseen, mut gone) = (0, 0);
        for (own, avatar, view) in views(&world) {
            let expected = match (own, avatar) {
                (true, _) => View::Drawn,
                (false, true) => View::Gone,
                (false, false) => View::Unseen,
            };
            assert_eq!(view, expected, "own {own}, avatar {avatar}");
            unseen += usize::from(view == View::Unseen);
            gone += usize::from(view == View::Gone);
        }
        assert!(
            unseen > 0 && gone > 0,
            "the demo has linksets and other avatars: {unseen} unseen, {gone} gone"
        );
        // the 360° capture's "Hide all avatars" alone: every avatar gone,
        // the linksets drawn
        world.photo_isolation.set_mode(Mode::Off);
        world.photo_isolation.set_hide_avatars(true);
        for (_, avatar, view) in views(&world) {
            assert_eq!(view, if avatar { View::Gone } else { View::Drawn });
        }
    }

    #[test]
    fn studio_shows_the_couple_partner_beside_the_live_avatar() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let handle = world.main_region.expect("demo region");
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![crate::demo::poser::peer()],
        });
        let partner = world.objects.index_of_uuid(&crate::demo::poser::PEER).expect("partner");
        world.avatar_studio = true;
        assert!(!object_visible(&world, partner));
        world.couple_partner = Some(crate::demo::poser::PEER);
        assert!(object_visible(&world, partner));
        assert!(studio_roots(&world).contains(&crate::demo::poser::PEER));
    }

    #[test]
    fn studio_includes_the_seated_linkset_and_companions_until_they_stand() {
        use aurora_net::NetEvent;
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::sit_events(250)) {
            world.apply(event);
        }
        let sit = crate::demo::sit_events(300);
        let (handle, mut own) = sit
            .iter()
            .find_map(|event| match event {
                NetEvent::ObjectUpdates { handle, objects } => objects.first().cloned().map(|o| (*handle, o)),
                _ => None,
            })
            .expect("seated fixture");
        for event in sit {
            world.apply(event);
        }
        let mut companion = own.clone();
        companion.local_id = 9800;
        companion.full_id = id(9800);
        companion.parent_id = 951;
        let mut body = crate::demo::hud::object(1, false);
        body.local_id = 9801;
        body.full_id = id(9801);
        body.parent_id = companion.local_id;
        let mut hud = crate::demo::hud::object(31, false);
        hud.local_id = 9802;
        hud.full_id = id(9802);
        hud.parent_id = companion.local_id;
        let mut other_seat = body.clone();
        other_seat.local_id = 9803;
        other_seat.full_id = id(9803);
        other_seat.parent_id = 0;
        let mut bystander = companion.clone();
        bystander.local_id = 9804;
        bystander.full_id = id(9804);
        bystander.parent_id = other_seat.local_id;
        let update = |objects| NetEvent::ObjectUpdates { handle, objects };
        world.apply(update(vec![companion.clone(), body, hud, other_seat, bystander]));
        world.avatar_studio = true;
        let visible = |world: &crate::world::World, local_id| {
            let index = world
                .objects
                .iter()
                .find(|(_, o)| o.key.local_id == local_id)
                .expect("fixture object")
                .0;
            object_visible(world, index)
        };
        for local in [950, 951, own.local_id, 9800, 9801] {
            assert!(visible(&world, local), "furniture, companion and worn body: {local}");
        }
        for local in [9802, 9803, 9804] {
            assert!(!visible(&world, local), "other HUD, furniture and occupant: {local}");
        }
        let group = studio_roots(&world);
        companion.parent_id = 0;
        world.apply(update(vec![companion.clone()]));
        assert_ne!(studio_roots(&world), group, "standing invalidates the cached scene visibility");
        assert!(!visible(&world, 9800) && !visible(&world, 9801));
        companion.parent_id = 951;
        world.apply(update(vec![companion]));
        assert_eq!(studio_roots(&world), group);
        own.parent_id = 0;
        world.apply(update(vec![own]));
        assert_eq!(studio_roots(&world), vec![world.agent_id]);
        for local in [950, 951, 9800, 9801] {
            assert!(!visible(&world, local), "our standing restores the ordinary studio: {local}");
        }
    }

    #[test]
    fn own_shows_our_avatar_alone_and_chosen_the_choices() {
        let mut iso = opened();
        assert!(iso.root_visible(&id(1), true), "off: everything drawn");
        iso.set_mode(Mode::Own);
        assert!(iso.root_visible(&id(9), true));
        assert!(!iso.root_visible(&id(1), true));
        assert!(iso.empty_background());
        iso.set_mode(Mode::Chosen);
        assert!(!iso.root_visible(&id(9), true), "chosen, nothing chosen: nothing drawn");
        assert!(iso.toggle(id(1)));
        assert!(iso.toggle(id(2)));
        assert!(iso.root_visible(&id(1), true) && iso.root_visible(&id(2), true));
        assert!(!iso.toggle(id(1)), "a second click removes");
        assert!(!iso.root_visible(&id(1), true));
        assert_eq!(iso.listed(), &[id(2)]);
        iso.set_picking(true);
        assert!(iso.root_visible(&id(1), true), "choosing shows everything");
        assert!(!iso.empty_background());
        iso.set_transparent(false);
        iso.set_picking(false);
        assert!(!iso.empty_background(), "the sky and the ground kept");
    }

    #[test]
    fn others_hidden_keeps_the_scene_and_our_avatar() {
        let mut iso = opened();
        iso.set_transparent(false);
        iso.set_mode(Mode::OthersHidden);
        assert!(iso.root_visible(&id(9), true), "our avatar");
        assert!(!iso.root_visible(&id(1), true), "another avatar");
        assert!(iso.root_visible(&id(2), false), "a linkset of the region");
        assert!(!iso.empty_background());
    }

    #[test]
    fn only_the_picked_avatars_are_shown_in_the_whole_scene() {
        let mut iso = opened();
        assert!(iso.transparent, "the default of the other modes");
        iso.set_mode(Mode::Avatars);
        assert!(!iso.empty_background(), "the sky and the ground stay");
        assert!(iso.scene_whole(), "the portals and the far land too");
        assert!(iso.root_visible(&id(2), false), "an object of the scene");
        assert!(!iso.root_visible(&id(9), true), "nobody picked: not even us");
        assert!(!iso.root_visible(&id(1), true));
        let before = iso.version;
        assert!(iso.toggle(id(1)));
        assert_ne!(iso.version, before, "drawn at once");
        assert!(iso.root_visible(&id(1), true));
        assert!(!iso.root_visible(&id(3), true), "whoever comes later stays out");
        iso.set_picking(true);
        assert!(iso.root_visible(&id(3), true), "choosing shows everyone, to click them");
        iso.set_picking(false);
        iso.retain(|root| *root != id(1));
        assert!(iso.listed().is_empty(), "gone from the region");
        assert!(iso.pickable(true) && !iso.pickable(false), "avatars alone are picked");
        assert!(iso.names(false), "a camera preset's anchor may be an object");
        iso.set_picking(true);
        assert!(iso.names(true) && !iso.names(false), "while choosing, what a click picks");
    }

    #[test]
    fn an_avatar_is_picked_through_the_glass_in_front_of_it() {
        let (glass, hair, avatar) = (Some((1, false)), Some((2, true)), Some((3, true)));
        let mut iso = opened();
        iso.set_mode(Mode::Avatars);
        assert_eq!(iso.reached(glass, avatar), glass, "not choosing: a camera preset's anchor");
        iso.set_picking(true);
        assert_eq!(iso.reached(glass, avatar), avatar);
        assert_eq!(iso.reached(hair, avatar), hair, "a strand of hair before someone else");
        assert_eq!(iso.reached(None, avatar), avatar);
        iso.set_mode(Mode::Chosen);
        iso.set_picking(true);
        assert_eq!(iso.reached(glass, avatar), glass, "an object can be picked itself");
    }

    #[test]
    fn my_choice_leaves_out_more_than_avatars() {
        let mut iso = opened();
        assert!(iso.scene_whole());
        for mode in [Mode::Own, Mode::Chosen] {
            iso.set_mode(mode);
            iso.set_picking(false);
            assert!(!iso.scene_whole(), "{mode:?}");
        }
    }

    #[test]
    fn the_avatars_shown_and_my_choice_are_two_lists() {
        let mut iso = opened();
        iso.set_mode(Mode::Chosen);
        iso.toggle(id(2));
        iso.set_mode(Mode::Avatars);
        assert!(iso.listed().is_empty());
        iso.toggle(id(1));
        iso.remove(&id(2));
        iso.set_mode(Mode::Chosen);
        assert_eq!(iso.listed(), &[id(2)]);
        assert!(iso.pickable(false));
        iso.set_mode(Mode::Avatars);
        assert_eq!(iso.listed(), &[id(1)]);
    }

    #[test]
    fn an_avatar_left_out_of_the_scene_goes_with_what_it_wears() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let agent = world.agent_id;
        world.photo_isolation.set_open(true);
        world.photo_isolation.set_own(agent);
        world.photo_isolation.set_mode(Mode::Avatars);
        for shown in [false, true] {
            if shown {
                world.photo_isolation.toggle(agent);
            }
            let (mut objects, mut others) = (0, 0);
            for (index, _) in world.objects.iter() {
                let Some((root_index, root)) = root_of(&world, index) else {
                    continue;
                };
                let avatar = world.objects.get(root_index).is_some_and(|o| o.is_avatar());
                let expected = if !avatar || (shown && root == agent) {
                    View::Drawn
                } else {
                    View::Gone
                };
                assert_eq!(object_view(&world, index), expected);
                objects += usize::from(!avatar);
                others += usize::from(avatar && root != agent);
            }
            assert!(objects > 0 && others > 0, "the demo has both");
        }
    }

    #[test]
    fn only_what_changes_the_drawing_bumps_the_version() {
        let mut iso = opened();
        iso.toggle(id(3));
        iso.remove(&id(4));
        iso.retain(|_| true);
        assert_eq!(iso.version, 0, "off: the choices alone");
        iso.set_mode(Mode::Chosen);
        assert_eq!(iso.version, 1);
        iso.set_picking(true);
        iso.toggle(id(4));
        assert_eq!(iso.version, 2, "choosing draws everything: a click changes nothing drawn");
        iso.set_picking(false);
        iso.retain(|r| *r != id(3));
        assert_eq!(iso.version, 4);
        iso.set_mode(Mode::Own);
        iso.set_own(id(8));
        assert_eq!(iso.version, 6);
        iso.set_open(false);
        assert!(
            iso.root_visible(&id(4), true) && iso.root_visible(&id(5), true),
            "photo mode closed: everything drawn"
        );
        assert_eq!(
            (iso.version, iso.mode, iso.listed()),
            (7, Mode::Own, &[id(4)][..]),
            "the mode and the choices kept"
        );
    }
}
