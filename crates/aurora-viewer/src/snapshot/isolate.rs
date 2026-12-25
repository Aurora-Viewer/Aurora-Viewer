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
//!
//! The scene flags what is left out for the GPU lists ([`object_view`]): a
//! linkset left out is only unseen (`object_flags::UNSEEN`: it still
//! casts its shadow and lights the reflections, so the subject keeps the
//! scene's light, #2316), an avatar left out is gone with what it wears
//! (`object_flags::HIDDEN`); the particles, name plates and water effects
//! read [`object_visible`]. While choosing in the scene everything
//! is drawn, the chosen ones outlined, so that anything can be clicked.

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
    /// Everything but the other avatars (and what they wear): the outfit
    /// portrait in its region (`snapshot::portrait`).
    OthersHidden,
    /// One worn attachment alone (`chosen` holds its root prim): the auto
    /// image of an attachable inventory item. The wearer's body stays
    /// [`View::Unseen`] — it is a skeleton owner and a light caster, and a
    /// rigged garment is drawn through its pose. Everything else is gone.
    Attachment,
    /// Our avatar's body alone, with no wearable objects: a system wearable
    /// photographed from its locally composed bakes.
    AvatarOnly,
}

/// The isolation of the photo session.
#[derive(Debug, Clone, PartialEq)]
pub struct Isolation {
    pub mode: Mode,
    /// The roots chosen (an avatar, or the root prim of a linkset), in the
    /// order they were chosen.
    chosen: Vec<Uuid>,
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

    /// The background is left empty now (and the photo keeps its alpha).
    pub fn empty_background(&self) -> bool {
        self.applied() && self.transparent
    }

    /// Whether the avatar or linkset whose root is `root` is drawn;
    /// `avatar`: that root is an avatar.
    pub fn root_visible(&self, root: &Uuid, avatar: bool) -> bool {
        if !self.applied() {
            return true;
        }
        match self.mode {
            Mode::Off => true,
            Mode::Own | Mode::AvatarOnly => *root == self.own,
            Mode::Chosen | Mode::Attachment => self.chosen.contains(root),
            Mode::OthersHidden => !avatar || *root == self.own,
        }
    }

    pub fn is_chosen(&self, root: &Uuid) -> bool {
        self.chosen.contains(root)
    }

    pub fn chosen(&self) -> &[Uuid] {
        &self.chosen
    }

    /// A click on `root` while choosing: added, or removed when it was
    /// chosen. True when added.
    pub fn toggle(&mut self, root: Uuid) -> bool {
        let added = if let Some(i) = self.chosen.iter().position(|id| *id == root) {
            self.chosen.remove(i);
            false
        } else {
            self.chosen.push(root);
            true
        };
        self.choice_changed();
        added
    }

    pub fn remove(&mut self, root: &Uuid) {
        if let Some(i) = self.chosen.iter().position(|id| id == root) {
            self.chosen.remove(i);
            self.choice_changed();
        }
    }

    /// Forget the roots that left the scene (a teleport, an avatar gone).
    pub fn retain(&mut self, mut present: impl FnMut(&Uuid) -> bool) {
        let before = self.chosen.len();
        self.chosen.retain(|id| present(id));
        if self.chosen.len() != before {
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
            if self.applied() && matches!(self.mode, Mode::Own | Mode::OthersHidden | Mode::Attachment | Mode::AvatarOnly) {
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

    fn choice_changed(&mut self) {
        if self.applied() && matches!(self.mode, Mode::Chosen | Mode::Attachment) {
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

/// Whether an object shows the avatar's bakes on mesh (BOM): one of its faces
/// carries a "use baked texture" id instead of its own asset. In the wearable
/// picture these are the only worn meshes kept — they are the mannequin the
/// composed bake is drawn on; an ordinary mesh attachment would cover it.
fn uses_baked_texture(world: &crate::world::World, index: usize) -> bool {
    world.objects.get(index).is_some_and(|o| {
        o.te.as_ref().is_some_and(|te| {
            te.faces
                .iter()
                .any(|face| crate::scene::avatar::bake_slot_for(&face.texture).is_some())
        })
    })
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

/// The worn attachment a drawn face belongs to: climb to the first child of
/// an avatar. HUD points have no place here (they are screen space, never
/// isolated). A seated avatar's furniture is not an attachment either.
pub fn attachment_root_of(world: &crate::world::World, index: usize) -> Option<(usize, Uuid)> {
    let mut index = index;
    for _ in 0..64 {
        let object = world.objects.get(index)?;
        if object.is_avatar() {
            return None;
        }
        let parent = world.objects.parent_of(object)?;
        if world.objects.get(parent).is_some_and(|o| o.is_avatar()) && object.state != 0 {
            if (31..=38).contains(&object.attachment_point()) {
                return None;
            }
            return Some((index, object.full_id));
        }
        index = parent;
    }
    None
}

/// The avatar that wears the object at `index`, if any.
pub fn wearer_of(world: &crate::world::World, index: usize) -> Option<(usize, Uuid)> {
    let mut index = index;
    for _ in 0..64 {
        let object = world.objects.get(index)?;
        if object.is_avatar() {
            return Some((index, object.full_id));
        }
        index = world.objects.parent_of(object)?;
    }
    None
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
    object_view_with(world, index, |i| uses_baked_texture(world, i))
}

/// The same as [`object_view`], with `bom` deciding whether a worn object
/// shows baked textures: the scene's BOM classification also counts PBR
/// material maps and face overrides, beyond the legacy texture entry.
pub fn object_view_with(world: &crate::world::World, index: usize, bom: impl Fn(usize) -> bool) -> View {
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
    if iso.mode == Mode::AvatarOnly && iso.applied() {
        // The avatar's own body is the mannequin. Anything worn by it is kept
        // only when it shows a bake on mesh: an ordinary mesh shirt or hair
        // would cover the composed layer. `root_of` cannot decide this — it
        // returns the avatar for ordinary attachment points and None for HUD
        // ones, so walk the parent chain instead.
        let own = world.agent_id;
        if world.objects.get(index).is_some_and(|o| o.full_id == own) {
            return View::Drawn;
        }
        let worn = root_including_huds(world, index, true).is_some_and(|(_, root)| root == own);
        return if worn && (uses_baked_texture(world, index) || bom(index)) {
            View::Drawn
        } else {
            View::Gone
        };
    }
    if iso.mode == Mode::Attachment && iso.applied() {
        return attachment_view(world, index, iso);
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

/// One worn attachment alone: its linkset is drawn, every other object and
/// avatar is gone. The wearer's body is the one exception — it is [`View::Unseen`]
/// rather than gone, so its skeleton still poses a rigged garment and its
/// cull state stays FULL (a hidden avatar stops being ranked in full detail,
/// and the attachment is then dropped by the avatar-state cull or baked into
/// an impostor).
fn attachment_view(world: &crate::world::World, index: usize, iso: &Isolation) -> View {
    let Some((root_index, root)) = root_of(world, index) else {
        return View::Drawn; // a HUD point: never isolated
    };
    let Some((_, attachment_root)) = attachment_root_of(world, index) else {
        if world.objects.get(root_index).is_some_and(|o| o.is_avatar()) {
            let wearer = iso.chosen().iter().any(|target| {
                world
                    .objects
                    .index_of_uuid(target)
                    .and_then(|i| wearer_of(world, i))
                    .is_some_and(|(_, id)| id == root)
            });
            return if wearer { View::Unseen } else { View::Gone };
        }
        return View::Gone;
    };
    if iso.chosen().contains(&attachment_root) {
        View::Drawn
    } else {
        View::Gone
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
        assert_eq!(world.photo_isolation.chosen(), &[id(99)]);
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
    fn one_worn_attachment_alone_hides_the_body_and_everything_else() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::hud::events()) {
            world.apply(event);
        }
        for event in crate::demo::worn::events() {
            world.apply(event);
        }
        let root = crate::demo::worn::root().full_id;
        let root_index = world.objects.index_of_uuid(&root).expect("backpack root");
        let local_id = world.objects.get(root_index).expect("backpack").key.local_id;
        let child_index = world
            .objects
            .iter()
            .find(|(_, o)| o.parent_id == local_id)
            .map(|(i, _)| i)
            .expect("backpack child");
        let agent_index = world.objects.index_of_uuid(&world.agent_id).expect("agent");
        let other_avatar = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .map(|(i, _)| i)
            .expect("another avatar");
        let region_object = world
            .objects
            .iter()
            .find(|(i, o)| !o.is_avatar() && o.parent_id == 0 && *i != root_index)
            .map(|(i, _)| i)
            .expect("region object");
        let hud = world
            .objects
            .index_of_uuid(&crate::demo::hud::object(31, false).full_id)
            .expect("own HUD");

        world.photo_isolation.set_open(true);
        world.photo_isolation.set_mode(Mode::Attachment);
        let version = world.photo_isolation.version;
        world.photo_isolation.toggle(root);
        assert!(world.photo_isolation.version > version, "the choice re-flags the scene");
        assert_eq!(object_view(&world, root_index), View::Drawn);
        assert_eq!(object_view(&world, child_index), View::Drawn, "a linkset child comes with it");
        assert_eq!(object_view(&world, agent_index), View::Unseen, "the body poses the rig");
        assert_eq!(object_view(&world, other_avatar), View::Gone);
        assert_eq!(object_view(&world, region_object), View::Gone);
        assert_eq!(object_view(&world, hud), View::Drawn, "a HUD is never isolated");
    }

    #[test]
    fn the_wearable_picture_keeps_only_the_bom_meshes() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events().into_iter().chain(crate::demo::worn::events()) {
            world.apply(event);
        }
        let root = crate::demo::worn::root().full_id;
        let index = world.objects.index_of_uuid(&root).expect("backpack root");
        world.photo_isolation.set_open(true);
        world.photo_isolation.set_mode(Mode::AvatarOnly);
        assert_eq!(object_view(&world, index), View::Gone, "an ordinary worn mesh covers the picture");

        let bom = crate::scene::avatar::BAKES[0].2;
        let face = aurora_prim::te::TextureFace {
            texture: bom,
            ..Default::default()
        };
        if let Some(o) = world.objects.get_mut(index) {
            o.te = Some(std::sync::Arc::new(aurora_prim::TextureEntry { faces: vec![face] }));
        }
        assert_eq!(object_view(&world, index), View::Drawn, "a BOM mesh is the mannequin");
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
        assert_eq!(iso.chosen(), &[id(2)]);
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
            (iso.version, iso.mode, iso.chosen()),
            (7, Mode::Own, &[id(4)][..]),
            "the mode and the choices kept"
        );
    }
}
