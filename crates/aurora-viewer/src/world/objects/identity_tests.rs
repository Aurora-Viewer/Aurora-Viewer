//! An object is its UUID, its local id only says where the region's messages
//! find it: what an avatar wears must follow the avatar whatever the order
//! of the messages and whoever had the local id before. The store is compared
//! with a plain model of it, over random sequences of messages.

use super::tests::update;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const AVATAR: u8 = aurora_prim::params::LL_PCODE_LEGACY_AVATAR;
const PRIM: u8 = aurora_prim::params::LL_PCODE_VOLUME;
const R: RegionHandle = 1;

fn object(id: u128, local_id: u32, parent_id: u32) -> ObjectUpdate {
    let mut u = update(local_id, if id < 100 { AVATAR } else { PRIM }, "");
    u.full_id = Uuid::from_u128(id);
    u.parent_id = parent_id;
    u
}

/// The ids of what hangs from the avatar, as the scene finds them.
fn worn(s: &ObjectStore, avatar: u128) -> BTreeSet<u128> {
    s.index_of_uuid(&Uuid::from_u128(avatar))
        .and_then(|i| s.get(i))
        .map(|o| {
            s.children_of(&o.key)
                .iter()
                .filter_map(|&c| s.get(c))
                .map(|c| c.full_id.as_u128())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn an_avatar_keeps_what_it_wears_under_a_new_local_id() {
    let mut s = ObjectStore::default();
    s.upsert(R, object(1, 10, 0));
    s.upsert(R, object(101, 20, 10));
    s.upsert(R, object(1, 11, 0));
    assert_eq!(worn(&s, 1), [101].into());
}

/// A local id that had another object: both stay, each with its own.
#[test]
fn an_avatar_keeps_what_it_wears_under_the_local_id_of_another() {
    let mut s = ObjectStore::default();
    s.upsert(R, object(1, 10, 0));
    s.upsert(R, object(101, 20, 10));
    s.upsert(R, object(2, 11, 0));
    s.upsert(R, object(102, 21, 11));
    s.upsert(R, object(1, 11, 0));
    assert_eq!(worn(&s, 1), [101].into(), "the one that took the id");
    assert_eq!(worn(&s, 2), [102].into(), "the one that had it");
    s.upsert(R, object(2, 12, 0));
    assert_eq!(worn(&s, 1), [101].into());
    assert_eq!(worn(&s, 2), [102].into(), "once it has its new id");
}

#[test]
fn a_worn_object_under_the_local_id_of_another_leaves_the_other_worn() {
    let mut s = ObjectStore::default();
    s.upsert(R, object(1, 10, 0));
    s.upsert(R, object(101, 20, 10));
    s.upsert(R, object(102, 21, 10));
    s.upsert(R, object(101, 21, 10));
    assert_eq!(worn(&s, 1), [101, 102].into());
    s.upsert(R, object(102, 20, 10));
    assert_eq!(worn(&s, 1), [101, 102].into());
}

/// The model: objects by UUID, the local ids a table beside them
/// (LLViewerObjectList's), children following their parent.
#[derive(Default)]
struct Model {
    /// id -> (local id, parent's id, the local id of a parent not here yet)
    objects: BTreeMap<u128, (u32, Option<u128>, u32)>,
    table: BTreeMap<u32, u128>,
}

impl Model {
    fn upsert(&mut self, id: u128, local: u32, parent_local: u32) {
        if let Some((old, _, _)) = self.objects.get(&id).copied()
            && old != local
            && self.table.get(&old) == Some(&id)
        {
            self.table.remove(&old);
        }
        self.table.insert(local, id);
        let parent = self.table.get(&parent_local).copied().filter(|_| parent_local != 0);
        self.objects.insert(id, (local, parent, parent_local));
        for (child, (_, parent, wanted)) in &mut self.objects {
            if parent.is_none() && *wanted == local && *child != id {
                *parent = Some(id);
            }
        }
    }

    fn kill(&mut self, local: u32) {
        let Some(id) = self.table.get(&local).copied() else { return };
        self.drop_id(id);
    }

    fn drop_id(&mut self, id: u128) {
        if let Some((local, _, _)) = self.objects.remove(&id)
            && self.table.get(&local) == Some(&id)
        {
            self.table.remove(&local);
        }
        let kids: Vec<u128> = self.objects.iter().filter(|(_, o)| o.1 == Some(id)).map(|(k, _)| *k).collect();
        for k in kids {
            self.drop_id(k);
        }
    }

    fn worn(&self, avatar: u128) -> BTreeSet<u128> {
        self.objects.iter().filter(|(_, o)| o.1 == Some(avatar)).map(|(k, _)| *k).collect()
    }
}

/// Random messages: avatars and worn objects come (in any order), change
/// local id, are killed. `taken`: a new local id may be one in use.
fn compare(seed: u64, taken: bool) -> Result<(), String> {
    let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = |n: u64| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng % n
    };
    let (mut s, mut m) = (ObjectStore::default(), Model::default());
    let mut log = Vec::new();
    let mut fresh = 1000u32;
    for step in 0..60 {
        let avatar = 1 + u128::from(next(3));
        let mut local = |m: &Model, id: u128, rnd: u64, pick: u64| {
            let here = m.objects.get(&id).map(|o| o.0);
            match (here, rnd) {
                (Some(l), 0..=5) => l,
                (_, 9) if taken && !m.table.is_empty() => {
                    let all: Vec<u32> = m.table.keys().copied().collect();
                    all[pick as usize % all.len()]
                }
                _ => {
                    fresh += 1;
                    fresh
                }
            }
        };
        match next(10) {
            0..=2 => {
                let l = local(&m, avatar, next(10), next(1000));
                log.push(format!("{step}: avatar {avatar} as {l}"));
                s.upsert(R, object(avatar, l, 0));
                m.upsert(avatar, l, 0);
            }
            3..=8 => {
                // (an object worn by the avatar it belongs to)
                let Some(parent) = m.objects.get(&avatar).map(|o| o.0) else {
                    continue;
                };
                if m.table.get(&parent) != Some(&avatar) {
                    continue;
                }
                let id = avatar * 100 + u128::from(next(3)) + 100;
                let l = local(&m, id, next(10), next(1000));
                if l == parent {
                    continue;
                }
                log.push(format!("{step}: object {id} as {l} on {parent}"));
                s.upsert(R, object(id, l, parent));
                m.upsert(id, l, parent);
            }
            _ => {
                let Some(l) = m.table.keys().nth(next(8) as usize).copied() else {
                    continue;
                };
                log.push(format!("{step}: kill {l}"));
                s.remove(&ObjKey { region: R, local_id: l });
                m.kill(l);
            }
        }
        for a in 1..=3 {
            if m.objects.contains_key(&a) && worn(&s, a) != m.worn(a) {
                return Err(format!(
                    "seed {seed}: avatar {a} wears {:?}, {:?} expected\n{}",
                    worn(&s, a),
                    m.worn(a),
                    log.join("\n")
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn random_messages_with_new_local_ids_undress_nobody() {
    for seed in 1..4000 {
        compare(seed, false).unwrap();
    }
}

#[test]
fn random_messages_with_local_ids_in_use_undress_nobody() {
    for seed in 1..4000 {
        compare(seed, true).unwrap();
    }
}
