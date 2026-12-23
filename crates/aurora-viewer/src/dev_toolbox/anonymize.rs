//! "Hide residents’ names": before a copy leaves the viewer, every name and
//! id of the residents it mentions becomes "Avatar 1", "Avatar 2"… in the
//! order they first appear, and ours becomes "Me". Object names and ids
//! stay: they are what the copy is for. Asset ids are already written by
//! the asset id rule (`world::inventory::asset_ids`).
//!
//! The residents are every one the session knows, not only the avatars in
//! the scene: `known_residents` gathers the name cache (names it forgot too),
//! the avatars seen this session, the coarse locations of the regions
//! connected, the friends, the open conversations, the contact sets'
//! aliases, the blocked residents and the recent people, so that a copy
//! meant for a public issue never names a resident who is not in front of
//! us (issue #5837).

use crate::dev_toolbox::legend;
use crate::world::World;
use crate::world::contact_sets::DN_REMOVED;
use crate::world::names::{AvatarName, NameOptions};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use uuid::Uuid;

/// A resident the copy may mention: their id and every name the log can
/// show for them (complete "Display (user.name)", display name, user name,
/// legacy "First Last").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resident {
    pub id: Uuid,
    pub names: Vec<String>,
}

/// Names shorter than this are left alone: they would match inside words.
const MIN_NAME: usize = 3;

/// The residents a copy may name, merged as the session's stores give them:
/// one entry per id, every name deduplicated, in id order so that a copy
/// reads the same whatever order its sources answer in.
#[derive(Default)]
pub struct Residents {
    by_id: BTreeMap<Uuid, BTreeSet<String>>,
}

impl Residents {
    /// The resident is known, even with no name yet: their id alone makes
    /// the copy hide them.
    pub fn id(&mut self, id: Uuid) {
        if !id.is_nil() {
            self.by_id.entry(id).or_default();
        }
    }

    /// Their names as the viewer writes them: complete, display, user,
    /// account and legacy, the chat header's username too.
    pub fn name(&mut self, id: Uuid, n: &AvatarName, o: &NameOptions) {
        if id.is_nil() {
            return;
        }
        let names = self.by_id.entry(id).or_default();
        for name in [
            n.complete(o),
            n.display(o),
            n.user_name_for_display(o),
            n.user_name(),
            n.legacy_name(),
            n.username.clone(),
            n.display_name.clone(),
        ] {
            insert_name(names, &name);
        }
        if let Some(user) = n.chat_username(o) {
            insert_name(names, &user);
        }
    }

    /// A name a store of its own wrote: an object update's name, a friend's
    /// legacy name, a contact set's alias.
    pub fn add(&mut self, id: Uuid, name: &str) {
        if !id.is_nil() {
            insert_name(self.by_id.entry(id).or_default(), name);
        }
    }

    /// The list, in id order.
    pub fn finish(self) -> Vec<Resident> {
        self.by_id
            .into_iter()
            .map(|(id, names)| Resident {
                id,
                names: names.into_iter().collect(),
            })
            .collect()
    }
}

/// A name the anonymiser can replace: an empty one and the "…" of a name
/// not received yet would hide everything.
fn insert_name(names: &mut BTreeSet<String>, name: &str) {
    let name = name.trim();
    if !name.is_empty() && name != "…" && name.chars().count() >= MIN_NAME {
        names.insert(name.to_owned());
    }
}

/// Every resident the session knows, for `anonymize`: the avatars of the
/// regions loaded, everyone the name cache holds or forgot this session,
/// every avatar seen in an update or a coarse location, the open IM, group
/// and conference sessions, the contact sets' pseudonyms, the blocked
/// residents and the recent people.
pub fn known_residents(world: &World) -> Vec<Resident> {
    let social = &world.social;
    let options = &social.avatar_names.options;
    let mut out = Residents::default();
    // ours: the copy names us "Me"
    out.id(world.agent_id);
    // the avatars of the regions loaded, and the name their update gave
    for (_, o) in world.objects.avatars() {
        out.id(o.full_id);
        if let Some(legacy) = o.display_name() {
            out.add(o.full_id, &legacy);
        }
    }
    // every avatar seen this session: one who left the region or was only
    // met in a coarse location can still be named in a warning (#5837)
    for (id, name) in world.objects.seen_avatars() {
        out.id(id);
        if !name.is_empty() {
            out.add(id, name);
        }
    }
    for locations in world.coarse.values() {
        for (id, _) in locations {
            out.id(*id);
        }
    }
    // the name cache: a friend, an IM partner and a resident met earlier
    // are known even when they are no longer in the scene, and the names
    // it forgot this session stay (AvatarNames::known)
    for (id, n) in social.avatar_names.known() {
        out.name(id, n, options);
    }
    // the friends list: one whose name has not come yet is still hidden by
    // their id
    for friend in &social.friends {
        out.id(friend.id);
    }
    // the legacy names the grid and the IM headers gave (UUIDNameReply)
    for (id, name) in &social.names {
        out.add(*id, name);
    }
    // the open conversations: an IM partner, and the participants of a
    // group chat or a conference (those who left too, they are in its log)
    for im in &social.ims {
        out.id(im.other);
    }
    for session in world.groups.sessions.values() {
        for id in session.participants.iter().chain(&session.left).chain(&session.moderators) {
            out.id(*id);
        }
    }
    // a contact set's alias is what its windows and the copy show
    for (id, alias) in world.contact_sets.pseudonyms() {
        if alias != DN_REMOVED {
            out.add(*id, alias);
        }
    }
    // blocked residents and the ones dealt with lately: a J3 or J5 line can
    // name them without their ever standing here
    for id in world.mutes.blocked_ids() {
        out.id(id);
        if let Some(mute) = world.mutes.get(&id) {
            out.add(id, &mute.name);
        }
    }
    for met in world.recent.list() {
        out.id(met.id);
    }
    out.finish()
}

/// A number that changes whenever a resident or a name `known_residents`
/// yields may have: the name cache's, contact sets' and mute list's
/// generations, the recent people's membership and the avatars seen this
/// session, and the friends, legacy names and sessions hashed. The Dev
/// Toolbox builds the resident list only when it changes, and composes its
/// preview again then (#5837).
pub fn residents_generation(world: &World) -> u64 {
    let mut h = DefaultHasher::new();
    world.agent_id.hash(&mut h);
    world.social.avatar_names.generation.hash(&mut h);
    world.contact_sets.generation.hash(&mut h);
    world.mutes.version.hash(&mut h);
    world.recent.membership_revision().hash(&mut h);
    world.objects.seen_revision().hash(&mut h);
    world.social.friends.len().hash(&mut h);
    for friend in &world.social.friends {
        friend.id.hash(&mut h);
    }
    world.social.names.len().hash(&mut h);
    for (id, name) in &world.social.names {
        id.hash(&mut h);
        name.hash(&mut h);
    }
    world.social.ims.len().hash(&mut h);
    for im in &world.social.ims {
        im.other.hash(&mut h);
    }
    world.groups.sessions.len().hash(&mut h);
    for (session, info) in &world.groups.sessions {
        session.hash(&mut h);
        info.participants.hash(&mut h);
        info.left.hash(&mut h);
        let mut moderators: Vec<&Uuid> = info.moderators.iter().collect();
        moderators.sort();
        for id in moderators {
            id.hash(&mut h);
        }
    }
    h.finish()
}

/// `text` with the names and ids of `residents` replaced; `me` is our own
/// avatar. A UUID is one token: a known resident's becomes a label, any
/// other is copied whole, so a name such as "face" never rewrites the hex
/// of an object or an asset id. A name matches as a whole word and never
/// the state after an arrow (`-> Blend`, a report's own token).
pub fn anonymize(text: &str, residents: &[Resident], me: Option<Uuid>) -> String {
    let mut ids: HashMap<Uuid, usize> = HashMap::with_capacity(residents.len());
    // Each name is kept with the character it starts with: the text is
    // scanned once and only the names of the character met are tried. In
    // one bucket the longest comes first so that a complete name is
    // replaced before the display name it contains.
    let mut names: HashMap<char, Vec<(&str, usize)>> = HashMap::new();
    for (i, r) in residents.iter().enumerate() {
        if !r.id.is_nil() {
            ids.entry(r.id).or_insert(i);
        }
        for name in &r.names {
            if name.chars().count() >= MIN_NAME
                && let Some(first) = name.chars().next()
            {
                names.entry(first).or_default().push((name.as_str(), i));
            }
        }
    }
    if ids.is_empty() && names.is_empty() {
        return text.to_owned();
    }
    for patterns in names.values_mut() {
        patterns.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(b.0)));
        patterns.dedup_by(|a, b| a.0 == b.0);
    }
    // numbers in the order the residents first appear
    let mut numbers: Vec<Option<usize>> = vec![None; residents.len()];
    let mut next = 1;
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut prev: Option<char> = None;
    'scan: while !rest.is_empty() {
        if legend::is_uuid(rest.as_bytes()) {
            let token = &rest[..legend::ID_LEN];
            if let Ok(id) = token.parse::<Uuid>()
                && let Some(&who) = ids.get(&id)
            {
                push_label(&mut out, residents, who, me, &mut numbers, &mut next);
            } else {
                out.push_str(token);
            }
            prev = token.chars().last();
            rest = &rest[legend::ID_LEN..];
            continue;
        }
        let c = rest.chars().next().unwrap_or_default();
        if let Some(patterns) = names.get(&c) {
            for (name, who) in patterns {
                if rest.starts_with(name) && word_bounds(prev, &rest[name.len()..], name) && !out.ends_with("-> ") {
                    push_label(&mut out, residents, *who, me, &mut numbers, &mut next);
                    prev = rest[..name.len()].chars().last();
                    rest = &rest[name.len()..];
                    continue 'scan;
                }
            }
        }
        out.push(c);
        prev = Some(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// A label for `residents[who]`: "Me" for ours, else "Avatar N" numbered
/// in the order the residents first appear.
fn push_label(out: &mut String, residents: &[Resident], who: usize, me: Option<Uuid>, numbers: &mut [Option<usize>], next: &mut usize) {
    if me == Some(residents[who].id) {
        out.push_str("Me");
    } else {
        let n = *numbers[who].get_or_insert_with(|| {
            *next += 1;
            *next - 1
        });
        let _ = write!(out, "Avatar {n}");
    }
}

/// A word character: an alphanumeric or an underscore (`\b` in a regex).
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `name` ends and starts on word boundaries in its text: an
/// alphanumeric end needs a non-word neighbour, so a name never matches
/// inside a longer word.
fn word_bounds(prev: Option<char>, after: &str, name: &str) -> bool {
    if name.chars().next().is_some_and(word) && prev.is_some_and(word) {
        return false;
    }
    !(name.chars().last().is_some_and(word) && after.chars().next().is_some_and(word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use crate::world::groups::SessionInfo;
    use crate::world::mutes::{Mute, MuteType};
    use crate::world::social::Friend;
    use aurora_net::AvatarNameData;
    use aurora_net::objects::ObjectUpdate;
    use aurora_prim::{ExtraParams, VolumeParams};
    use glam::{Quat, Vec3};
    use std::time::SystemTime;

    fn r(id: u128, names: &[&str]) -> Resident {
        Resident {
            id: Uuid::from_u128(id),
            names: names.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn world() -> World {
        World::new(std::sync::Arc::new(AvatarLibrary::load()))
    }

    /// The object update the simulator sends for an avatar, whose name is
    /// not in the name cache.
    fn avatar_update(local_id: u32, id: Uuid, first: &str, last: &str) -> ObjectUpdate {
        ObjectUpdate {
            local_id,
            full_id: id,
            parent_id: 0,
            pcode: aurora_prim::params::LL_PCODE_LEGACY_AVATAR,
            state: 0,
            crc: 0,
            material: 3,
            click_action: 0,
            scale: Vec3::ONE,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            update_flags: 0,
            owner_id: Uuid::nil(),
            volume: VolumeParams::default(),
            texture_entry: None,
            extra: ExtraParams::default(),
            name_values: format!("FirstName STRING RW SV {first}\nLastName STRING RW SV {last}"),
            text: String::new(),
            text_color: [255; 4],
            media_url: String::new(),
            tree_species: None,
            texture_anim: None,
            foot_plane: None,
            particles: Default::default(),
            sound: Default::default(),
        }
    }

    fn name(id: u128, display: &str, first: &str, last: &str, username: &str) -> AvatarNameData {
        AvatarNameData {
            id: Uuid::from_u128(id),
            display_name: display.into(),
            username: username.into(),
            legacy_first: first.into(),
            legacy_last: last.into(),
            is_default: false,
            next_update: 0.0,
        }
    }

    #[test]
    fn every_store_of_the_session_is_hidden() {
        let mut world = world();
        // a name only the object update gives: no cached name for that id
        let scene = Uuid::from_u128(0x10);
        world.objects.upsert(1, avatar_update(10, scene, "Scene", "Avatar"));
        world.objects.refresh_labelled();
        // the legacy names the grid gave (UUIDNameReply)
        let legacy = Uuid::from_u128(0x20);
        world.social.names.insert(legacy, "Legacy Name".into());
        // a contact set's alias
        let alias = Uuid::from_u128(0x30);
        world.contact_sets.set_pseudonym(&[alias], "The Alias", |_| true);
        // a blocked resident, and one met lately whose name is not cached
        let blocked = Uuid::from_u128(0x40);
        let mute = Mute {
            id: blocked,
            name: "Blocked Name".into(),
            kind: MuteType::Agent,
            flags: 0,
        };
        assert!(world.mutes.add(mute, 0).is_ok());
        let met = Uuid::from_u128(0x50);
        world.recent.add(world.agent_id, met, false, "", SystemTime::now());
        let text = format!(
            "scene 'Scene Avatar' {scene} · legacy 'Legacy Name' {legacy} · alias 'The Alias' {alias} · blocked 'Blocked Name' {blocked} · met {met}"
        );
        assert_eq!(
            anonymize(&text, &known_residents(&world), None),
            "scene 'Avatar 1' Avatar 1 · legacy 'Avatar 2' Avatar 2 · alias 'Avatar 3' Avatar 3 · blocked 'Avatar 4' Avatar 4 · met Avatar 5"
        );
    }

    #[test]
    fn names_become_numbers_in_order_of_appearance() {
        let orion = r(
            1,
            &["Orion Exemple (orion.exemple)", "Orion Exemple", "orion.exemple", "Loup Violet"],
        );
        let nova = r(2, &["Nova", "nova.exemple"]);
        let text = format!(
            "attachments of 'Nova' near 'Orion Exemple (orion.exemple)' (legacy name Loup Violet, {})",
            Uuid::from_u128(1)
        );
        assert_eq!(
            anonymize(&text, &[orion, nova], None),
            "attachments of 'Avatar 1' near 'Avatar 2' (legacy name Avatar 2, Avatar 2)"
        );
    }

    #[test]
    fn our_avatar_is_me_and_short_names_stay() {
        let me = r(7, &["Al", "Alice Doe"]);
        let out = anonymize("Alice Doe wears Al's hat; Al stays", &[me], Some(Uuid::from_u128(7)));
        assert_eq!(out, "Me wears Al's hat; Al stays");
    }

    #[test]
    fn text_without_residents_is_unchanged() {
        assert_eq!(anonymize("prim 3 face 0 -> Blend", &[], None), "prim 3 face 0 -> Blend");
    }

    #[test]
    fn a_friend_outside_the_scene_is_hidden_in_a_log_line() {
        let mut world = world();
        let friend = Uuid::from_u128(0x100);
        world.social.friends.push(Friend {
            id: friend,
            online: false,
            rights_given: 0,
            rights_has: 0,
        });
        world
            .social
            .avatar_names
            .on_display_names(&[name(0x100, "Nova Example", "Nova", "Example", "nova.example")], &[], None);
        // the warning names them only: no avatar of theirs is in the scene
        let text = format!("[demo WARN aurora_net] timeout of Nova Example ({friend})");
        let out = anonymize(&text, &known_residents(&world), Some(world.agent_id));
        assert_eq!(out, "[demo WARN aurora_net] timeout of Avatar 1 (Avatar 1)");
    }

    #[test]
    fn an_id_whose_name_never_came_is_still_hidden() {
        let mut residents = Residents::default();
        residents.id(Uuid::from_u128(5));
        let out = anonymize(&format!("owner {}", Uuid::from_u128(5)), &residents.finish(), None);
        assert_eq!(out, "owner Avatar 1");
        // the same id in capitals is the same resident
        let out = anonymize(&Uuid::from_u128(0xabc).to_string().to_uppercase(), &[r(0xabc, &[])], None);
        assert_eq!(out, "Avatar 1");
    }

    #[test]
    fn im_partners_and_session_participants_are_hidden() {
        let mut world = world();
        let partner = Uuid::from_u128(0x200);
        world.social.session_mut(partner);
        let mut session = SessionInfo::default();
        session.group = true;
        session.participants.insert(Uuid::from_u128(0x201));
        session.left.insert(Uuid::from_u128(0x202));
        session.moderators.insert(Uuid::from_u128(0x203));
        world.groups.sessions.insert(Uuid::from_u128(0x300), session);
        let text = format!(
            "im {} · session {} {} {}",
            Uuid::from_u128(0x200),
            Uuid::from_u128(0x201),
            Uuid::from_u128(0x202),
            Uuid::from_u128(0x203)
        );
        let out = anonymize(&text, &known_residents(&world), Some(world.agent_id));
        assert_eq!(out, "im Avatar 1 · session Avatar 2 Avatar 3 Avatar 4");
    }

    #[test]
    fn every_source_of_one_resident_merges_into_one_label() {
        let mut residents = Residents::default();
        residents.id(Uuid::from_u128(1));
        residents.add(Uuid::from_u128(1), "Nova Example");
        residents.add(Uuid::from_u128(1), "Nova Example");
        residents.add(Uuid::from_u128(1), "Loup Violet");
        let list = residents.finish();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].names, ["Loup Violet", "Nova Example"]);
        assert_eq!(anonymize("Nova Example (Loup Violet)", &list, None), "Avatar 1 (Avatar 1)");
    }

    #[test]
    fn a_contact_sets_alias_is_hidden_with_the_real_name() {
        let resident = r(1, &["Nova Example", "Orion the Great"]);
        assert_eq!(
            anonymize("'Orion the Great' is Nova Example", &[resident], None),
            "'Avatar 1' is Avatar 1"
        );
    }

    #[test]
    fn objects_and_unknown_ids_are_kept() {
        let text = format!("prim 3face {} -> Blend", Uuid::from_u128(0xdead));
        assert_eq!(
            anonymize(&text, &[r(1, &["Nova"])], None),
            format!("prim 3face {} -> Blend", Uuid::from_u128(0xdead))
        );
    }

    #[test]
    fn a_resident_who_left_the_scene_is_still_hidden() {
        let mut world = world();
        let gone = Uuid::from_u128(0x60);
        world.objects.upsert(1, avatar_update(60, gone, "Gone", "Away"));
        world.objects.refresh_labelled();
        world.objects.remove_region(1, &[]);
        assert!(world.objects.avatars().next().is_none(), "left the scene");
        // the warning the session keeps names them by id and by the name
        // their update gave
        let text = format!("avatar {gone} shown by the time limit");
        assert_eq!(
            anonymize(&text, &known_residents(&world), None),
            "avatar Avatar 1 shown by the time limit"
        );
        assert_eq!(
            anonymize("attachments of 'Gone Away'", &known_residents(&world), None),
            "attachments of 'Avatar 1'"
        );
    }

    #[test]
    fn a_coarse_location_resident_is_hidden() {
        let mut world = world();
        let far = Uuid::from_u128(0x70);
        world.coarse.insert(1, vec![(far, Vec3::new(1.0, 2.0, 3.0))]);
        assert_eq!(anonymize(&format!("radar {far}"), &known_residents(&world), None), "radar Avatar 1");
    }

    #[test]
    fn a_name_does_not_rewrite_uuid_hex_longer_words_or_report_states() {
        let resident = r(1, &["face", "Blend"]);
        let object = "a0e00000-face-0000-0000-000000000000";
        let text = format!("surface [{object} -> Blend] and face; {}", Uuid::from_u128(1));
        assert_eq!(
            anonymize(&text, &[resident], None),
            format!("surface [{object} -> Blend] and Avatar 1; Avatar 1")
        );
    }

    #[test]
    fn the_resident_list_changes_with_its_stores() {
        let mut world = world();
        let start = residents_generation(&world);
        world
            .social
            .avatar_names
            .on_display_names(&[name(0x90, "Nova Example", "Nova", "Example", "nova.example")], &[], None);
        let cached = residents_generation(&world);
        assert_ne!(start, cached);
        world.objects.note_coarse_avatars([Uuid::from_u128(0x91)]);
        let coarse = residents_generation(&world);
        assert_ne!(cached, coarse);
        world.social.friends.push(Friend {
            id: Uuid::from_u128(0x92),
            online: false,
            rights_given: 0,
            rights_has: 0,
        });
        assert_ne!(coarse, residents_generation(&world));
    }

    /// `cargo test --workspace dev_toolbox::anonymize::tests::cost_known_residents -- --ignored --nocapture`
    #[test]
    #[ignore = "measure"]
    fn cost_known_residents() {
        use std::time::Instant;
        let mut world = world();
        const N: u128 = 3_000;
        let names: Vec<AvatarNameData> = (0..N)
            .map(|i| {
                name(
                    0x1000 + i,
                    &format!("Display {i} Example"),
                    &format!("First{i}"),
                    "Resident",
                    &format!("first{i}.resident"),
                )
            })
            .collect();
        world.social.avatar_names.on_display_names(&names, &[], None);
        let mut text = String::new();
        for i in 0..400u128 {
            text.push_str(&format!(
                "attachments of 'Display {i} Example' (legacy name First{i} Resident, {}) (12.3 m away)\n",
                Uuid::from_u128(0x1000 + i % N)
            ));
        }
        let start = Instant::now();
        let list = known_residents(&world);
        let build = start.elapsed();
        let start = Instant::now();
        for _ in 0..1_000 {
            std::hint::black_box(residents_generation(&world));
        }
        let generation = start.elapsed() / 1_000;
        let start = Instant::now();
        for _ in 0..20 {
            std::hint::black_box(anonymize(&text, &list, None));
        }
        let anonymize = start.elapsed() / 20;
        println!(
            "{} residents, {} B text: build {:?}, generation {:?}, anonymize {:?}",
            list.len(),
            text.len(),
            build,
            generation,
            anonymize
        );
    }
}
