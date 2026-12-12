//! Where the bubbles above objects go (`object_bubble_spots`): over the
//! speaker's floating text, a child's from under its root's text, a far
//! text only while highlighted, and our own attachments' only while our own
//! tag shows.

use super::*;
use crate::world::bubble_chat::{Utterance, Voice};
use crate::world::objects::ObjKey;
use uuid::Uuid;

fn demo_world() -> World {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    world
}

/// Loose world prims of the demo (no parent, not worn, no text, small
/// enough that their text anchor stays near them): their indices.
fn small_prims(world: &World) -> Vec<usize> {
    world
        .objects
        .iter()
        .filter(|(idx, o)| {
            !o.is_avatar() && o.parent_id == 0 && world.hud_root(*idx).is_none() && o.text.is_empty() && o.scale.max_element() < 4.0
        })
        .map(|(idx, _)| idx)
        .take(3)
        .collect()
}

fn two_prims(world: &World) -> (usize, usize) {
    match small_prims(world)[..] {
        [a, b, ..] => (a, b),
        _ => panic!("the demo has two small objects"),
    }
}

fn says(world: &mut World, idx: usize, now: Instant) -> Uuid {
    let id = world.objects.get(idx).expect("object").full_id;
    world.object_bubble_chat.add(
        id,
        Utterance {
            text: "Welcome".into(),
            from: "Greeter".into(),
            voice: Voice::Normal,
            said: now,
        },
    );
    id
}

fn set_text(world: &mut World, idx: usize, text: &str, alpha: u8) {
    let o = world.objects.get_mut(idx).expect("object");
    o.text = text.into();
    o.text_color = [255, 255, 255, alpha];
}

/// A point `metres` from the object `idx`, level with it.
fn eye_near(world: &World, idx: usize, metres: f32, now: Instant) -> Vec3 {
    let (pos, _, _) = Scene::object_transform(world, idx, now, 0).expect("placed");
    pos + Vec3::new(metres, 0.0, 0.0)
}

#[test]
fn a_bubble_rises_over_its_objects_text_while_that_text_shows() {
    let now = Instant::now();
    let mut world = demo_world();
    let mut settings = crate::settings::Settings::default();
    let (idx, _) = two_prims(&world);
    let id = says(&mut world, idx, now);
    let near = eye_near(&world, idx, 3.0, now);
    let spots = object_bubble_spots(&world, near, &settings, true, None, now);
    assert_eq!(spots.len(), 1);
    assert_eq!((spots[0].id, spots[0].text.as_deref()), (id, None));
    set_text(&mut world, idx, "Sale", 255);
    let spots = object_bubble_spots(&world, near, &settings, true, None, now);
    assert_eq!(spots[0].text.as_deref(), Some("Sale"));
    // an invisible text (alpha 0) is no text to rise over
    set_text(&mut world, idx, "Sale", 0);
    let spots = object_bubble_spots(&world, near, &settings, true, None, now);
    assert_eq!(spots[0].text, None);
    // past the text's fade, nothing to rise over unless it is highlighted
    set_text(&mut world, idx, "Sale", 255);
    let far = eye_near(&world, idx, 30.0, now);
    let spots = object_bubble_spots(&world, far, &settings, true, Some(idx), now);
    assert_eq!(spots[0].text, None);
    settings.floating_text_hover_highlight = true;
    let spots = object_bubble_spots(&world, far, &settings, true, Some(idx), now);
    assert_eq!(spots[0].text.as_deref(), Some("Sale"));
    let spots = object_bubble_spots(&world, far, &settings, true, None, now);
    assert_eq!(spots[0].text, None);
}

#[test]
fn a_child_speaks_from_under_its_roots_text_while_it_shows() {
    let now = Instant::now();
    let mut world = demo_world();
    let settings = crate::settings::Settings::default();
    let (root, child) = two_prims(&world);
    let key: ObjKey = world.objects.get(root).expect("root").key;
    {
        let c = world.objects.get_mut(child).expect("child");
        c.parent_id = key.local_id;
        c.parent_region = key.region;
        c.position = Vec3::new(6.0, 0.0, 0.0);
    }
    assert_eq!(world.objects.linkset_root(child), root);
    says(&mut world, child, now);
    let eye = eye_near(&world, root, 3.0, now);
    let at = |world: &World| object_bubble_spots(world, eye, &settings, true, None, now)[0].at;
    // no text on the root: the child's own place
    let own = at(&world);
    set_text(&mut world, root, "Vendor", 255);
    let under_root = at(&world);
    assert!(own.distance(under_root) > 1.0, "{own} {under_root}");
    assert_eq!(
        object_bubble_spots(&world, eye, &settings, true, None, now)[0].text.as_deref(),
        Some("Vendor")
    );
    // the root's text unseen (alpha 0): the child's own place again
    set_text(&mut world, root, "Vendor", 0);
    assert!(at(&world).distance(own) < 1e-4);
}

#[test]
fn our_own_attachments_bubble_follows_our_own_tag() {
    let now = Instant::now();
    let mut world = demo_world();
    let settings = crate::settings::Settings::default();
    let (prim, _) = two_prims(&world);
    let me = world.objects.index_of_uuid(&world.agent_id).expect("our avatar");
    let key = world.objects.get(me).expect("avatar").key;
    {
        let o = world.objects.get_mut(prim).expect("prim");
        o.parent_id = key.local_id;
        o.parent_region = key.region;
        // attachment point 2, the chest (attachment_point swaps the
        // nibbles of `state`)
        o.state = 0x20;
    }
    assert_eq!(world.objects.get(prim).expect("prim").attachment_point(), 2);
    assert!(
        Scene::object_transform(&world, prim, now, 0).is_some_and(|(_, _, hud)| !hud),
        "worn in the world"
    );
    says(&mut world, prim, now);
    let eye = world.agent.position + Vec3::new(3.0, 0.0, 1.0);
    // as any object, on our body
    assert_eq!(object_bubble_spots(&world, eye, &settings, true, None, now).len(), 1);
    // mouselook, the animation editor
    assert!(object_bubble_spots(&world, eye, &settings, false, None, now).is_empty());
}

/// A HUD that speaks (with a floating text or not) has no bubble: it stands
/// nowhere in the world; its lines stay in the chat, its text on the HUD.
#[test]
fn a_hud_gets_no_bubble() {
    let now = Instant::now();
    let mut world = demo_world();
    let settings = crate::settings::Settings::default();
    let (prim, _) = two_prims(&world);
    let me = world.objects.index_of_uuid(&world.agent_id).expect("our avatar");
    let key = world.objects.get(me).expect("avatar").key;
    {
        let o = world.objects.get_mut(prim).expect("prim");
        o.parent_id = key.local_id;
        o.parent_region = key.region;
        // attachment point 31, the HUD's centre 2 (attachment_point swaps
        // the nibbles of `state`)
        o.state = 0xF1;
    }
    set_text(&mut world, prim, "Menu", 255);
    assert!(world.hud_root(prim).is_some(), "worn on a HUD point");
    assert!(
        Scene::object_transform(&world, prim, now, 0).is_some_and(|(_, _, hud)| hud),
        "placed on the HUD"
    );
    assert!(label_visible(&world, prim, &world.objects.get(prim).expect("prim").full_id));
    says(&mut world, prim, now);
    let eye = world.agent.position + Vec3::new(3.0, 0.0, 1.0);
    assert!(object_bubble_spots(&world, eye, &settings, true, None, now).is_empty());
}

/// Two speakers of one linkset on one anchor (two children under the
/// root's text): one bubble over the other, the newest speaker's nearest
/// the text; another anchor's bubble keeps its own place.
#[test]
fn speakers_on_one_anchor_are_stacked() {
    let t0 = Instant::now();
    let later = t0 + std::time::Duration::from_secs(2);
    let gap = super::super::chat_bubbles::GAP;
    // (anchor, newest line, height): 7's older speaker, 7's newer, 9's
    let lifts = stacked_lifts(&[(7, t0, 40.0), (7, later, 20.0), (9, t0, 30.0)]);
    assert_eq!(lifts, vec![20.0 + gap, 0.0, 0.0]);
}

#[test]
fn two_children_under_their_roots_text_share_its_anchor() {
    let now = Instant::now();
    let mut world = demo_world();
    let settings = crate::settings::Settings::default();
    let [root, a, b] = small_prims(&world)[..] else {
        panic!("the demo has three small objects");
    };
    let key: ObjKey = world.objects.get(root).expect("root").key;
    for child in [a, b] {
        let c = world.objects.get_mut(child).expect("child");
        c.parent_id = key.local_id;
        c.parent_region = key.region;
    }
    set_text(&mut world, root, "Vendor", 255);
    says(&mut world, a, now);
    says(&mut world, b, now);
    let eye = eye_near(&world, root, 3.0, now);
    let spots = object_bubble_spots(&world, eye, &settings, true, None, now);
    assert_eq!(spots.len(), 2);
    assert!(spots.iter().all(|s| s.anchor == root));
}
