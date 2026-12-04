//! Advanced Deformation: the catalogue against the skeleton, the overrides
//! (single, combined, symmetric, hierarchy, limits, threshold), the mesh and
//! its round trip through the encoder and decoder, the preview against the
//! asset, the save's plan and steps against fake replies, the record.

use super::{
    Values, catalog, conflicts, engine,
    engine::{Base, Resolved},
    mesh,
    save::{self, Out, Plan, PlanInputs, Saver},
    session::Session,
    store::{Deformer, Store},
};
use crate::scene::{anim::Rig, avatar::AvatarLibrary, joint_overrides::JointOverrides};
use aurora_net::{
    NetCommand,
    inventory::{
        InvItem,
        mesh_upload::Quote,
        operations::Reply,
        upload::{Error, Receipt},
    },
};
use glam::Vec3;
use std::{
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// The account of the tests.
const AGENT: Uuid = Uuid::from_u128(0xA6E1);

fn rig() -> Arc<Rig> {
    static LIB: OnceLock<AvatarLibrary> = OnceLock::new();
    LIB.get_or_init(AvatarLibrary::load).rig.clone()
}

fn resolve(rig: &Rig, values: &Values) -> Resolved {
    engine::resolve(
        rig,
        &Base {
            local_pos: &rig.local_pos,
            scale: &rig.scale,
        },
        values,
    )
}

fn values(list: &[(&str, f32)]) -> Values {
    let mut v = Values::default();
    for (id, value) in list {
        v.set(id, 0, *value, true);
    }
    v
}

fn joint(rig: &Rig, name: &str) -> usize {
    *rig.names.get(name).unwrap_or_else(|| panic!("{name} in the skeleton"))
}

fn position(resolved: &Resolved, joint: usize) -> Option<Vec3> {
    resolved.joints.iter().find(|(j, _)| *j == joint).map(|(_, p)| *p)
}

// ---------------------------------------------------------------- catalogue

#[test]
fn catalogue_joints_exist_in_the_skeleton() {
    let rig = rig();
    for slider in catalog::SLIDERS {
        assert!(!slider.effects.is_empty(), "{}", slider.id);
        for effect in slider.effects {
            assert!(rig.names.contains_key(effect.joint), "{}: {}", slider.id, effect.joint);
            assert_ne!(effect.joint, "mPelvis", "the pelvis is never overridden");
            if slider.sided {
                let right = catalog::mirror(effect.joint).unwrap_or_else(|| panic!("{} mirrors", effect.joint));
                assert!(rig.names.contains_key(&right), "{}: {right}", slider.id);
            }
        }
        assert!(!(slider.label)().is_empty() && !(slider.tip)().is_empty(), "{}", slider.id);
    }
}

#[test]
fn slider_ids_are_unique_and_every_category_with_sliders_is_a_studio_category() {
    let mut ids: Vec<_> = catalog::SLIDERS.iter().map(|s| s.id).collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);
    assert!(count >= 70, "the full catalogue, not only the proof of concept: {count}");
    for cat in crate::shape_editor::studio::Cat::ALL {
        assert!(!catalog::of(cat).is_empty(), "{cat:?} has an Advanced tab");
    }
}

#[test]
fn mirror_names_follow_the_skeleton_conventions() {
    assert_eq!(catalog::mirror("mCollarLeft").as_deref(), Some("mCollarRight"));
    assert_eq!(catalog::mirror("LEFT_PEC").as_deref(), Some("RIGHT_PEC"));
    assert_eq!(catalog::mirror("L_HAND").as_deref(), Some("R_HAND"));
    assert_eq!(catalog::mirror("mHead"), None);
}

// ---------------------------------------------------------------- engine

#[test]
fn neutral_values_override_nothing() {
    assert!(resolve(&rig(), &Values::default()).is_empty());
    assert!(resolve(&rig(), &values(&[("shoulder_width", 0.0)])).is_empty());
}

#[test]
fn shoulder_width_moves_both_collars_outward_only() {
    let rig = rig();
    let r = resolve(&rig, &values(&[("shoulder_width", 100.0)]));
    let (left, right) = (joint(&rig, "mCollarLeft"), joint(&rig, "mCollarRight"));
    assert_eq!(r.joints.len(), 2, "{:?}", r.joints);
    let dl = position(&r, left).expect("left") - rig.local_pos[left];
    let dr = position(&r, right).expect("right") - rig.local_pos[right];
    assert!(dl.y > 0.05 && dr.y < -0.05, "{dl} {dr}");
    assert!((dl.y + dr.y).abs() < 1e-5, "symmetric");
    assert!(dl.x.abs() < 1e-6 && dl.z.abs() < 1e-6);
}

#[test]
fn arm_and_leg_length_stretch_along_the_bone() {
    let rig = rig();
    let r = resolve(&rig, &values(&[("arm_length", 100.0), ("leg_length", -100.0)]));
    for name in ["mElbowLeft", "mWristRight"] {
        let j = joint(&rig, name);
        let p = position(&r, j).expect(name);
        assert!((p.length() / rig.local_pos[j].length() - 1.5).abs() < 1e-4, "{name}");
        assert!(p.normalize().dot(rig.local_pos[j].normalize()) > 0.9999, "same direction");
    }
    for name in ["mKneeLeft", "mAnkleRight"] {
        let j = joint(&rig, name);
        let p = position(&r, j).expect(name);
        assert!((p.length() / rig.local_pos[j].length() - 0.5).abs() < 1e-4, "{name}");
    }
}

#[test]
fn several_areas_combine_into_one_deformer() {
    let rig = rig();
    let all = values(&[("shoulder_width", 50.0), ("arm_length", 40.0), ("leg_length", 30.0)]);
    let r = resolve(&rig, &all);
    assert_eq!(r.joints.len(), 2 + 4 + 4);
    // the same as each part alone, joint by joint
    for part in [("shoulder_width", 50.0), ("arm_length", 40.0), ("leg_length", 30.0)] {
        for (j, p) in resolve(&rig, &values(&[part])).joints {
            assert!(position(&r, j).expect("combined").distance(p) < 1e-6);
        }
    }
    // parents first
    let order: Vec<_> = r.joints.iter().map(|(j, _)| rig.order.iter().position(|o| o == j)).collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn sliders_on_one_joint_add_up_and_children_are_not_moved_twice() {
    let rig = rig();
    let r = resolve(&rig, &values(&[("arm_length", 20.0), ("upper_arm_length", 20.0)]));
    let elbow = joint(&rig, "mElbowLeft");
    let p = position(&r, elbow).expect("elbow");
    assert!((p.length() / rig.local_pos[elbow].length() - 1.2).abs() < 1e-4);
    // the hand follows the moved elbow through the hierarchy, unlisted
    assert!(position(&r, joint(&rig, "mHandIndex1Left")).is_none());
    let mut local = rig.local_pos.clone();
    for (j, p) in &r.joints {
        local[*j] = *p;
    }
    let before = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
    let after = rig.world_with(&rig.local_rot, Vec3::ZERO, &local, &rig.scale);
    let finger = joint(&rig, "mHandIndex1Left");
    let wrist = joint(&rig, "mWristLeft");
    let moved = after[wrist].w_axis.truncate() - before[wrist].w_axis.truncate();
    let finger_moved = after[finger].w_axis.truncate() - before[finger].w_axis.truncate();
    assert!(moved.length() > 0.02, "{moved}");
    assert!(finger_moved.distance(moved) < 1e-5, "children move with their parent, once");
}

#[test]
fn asymmetric_sides_and_symmetry_join() {
    let rig = rig();
    let mut v = Values::default();
    v.set("arm_length", 0, 60.0, false);
    v.set("arm_length", 1, -20.0, false);
    assert!(v.asymmetric("arm_length"));
    let r = resolve(&rig, &v);
    let (l, rr) = (joint(&rig, "mElbowLeft"), joint(&rig, "mElbowRight"));
    assert!(position(&r, l).expect("l").length() > rig.local_pos[l].length());
    assert!(position(&r, rr).expect("r").length() < rig.local_pos[rr].length());
    // a centre slider never splits
    v.set("spine_length", 1, 40.0, false);
    assert_eq!(v.get("spine_length"), Some([40.0, 40.0]));
}

#[test]
fn extreme_values_stay_within_the_safe_limits() {
    let rig = rig();
    for extreme in [100.0, -100.0] {
        let mut v = Values::default();
        for s in catalog::SLIDERS {
            v.set(s.id, 0, extreme, true);
        }
        let r = resolve(&rig, &v);
        assert!(!r.is_empty() && r.joints.len() <= engine::MAX_JOINTS);
        for (j, p) in &r.joints {
            assert!(p.is_finite());
            let rest = rig.local_pos[*j];
            assert!(p.distance(rest) <= engine::MAX_OFFSET * 2.6 + 1e-4, "{}", rig.canonical_names[*j]);
            if rest.length() > 0.001 {
                let stretch = p.length() / rest.length();
                assert!(
                    (engine::MIN_STRETCH - 1e-3..=engine::MAX_STRETCH + 1e-3).contains(&stretch),
                    "{} {stretch}",
                    rig.canonical_names[*j]
                );
            }
        }
        // out of range values are clamped, never extrapolated
        let mut beyond = Values::default();
        beyond.set("shoulder_width", 0, extreme * 5.0, true);
        assert_eq!(beyond.value("shoulder_width", 0), extreme);
    }
}

#[test]
fn an_override_at_the_file_position_is_pushed_past_the_viewers_threshold() {
    let rig = rig();
    let collar = joint(&rig, "mCollarLeft");
    // a shape that moved the collar 1 cm in: +1 cm of Advanced lands exactly
    // on the file position, which viewers would ignore
    let mut shaped = rig.local_pos.clone();
    shaped[collar].y -= 0.01;
    let mirrored = joint(&rig, "mCollarRight");
    shaped[mirrored].y += 0.01;
    let v = values(&[("shoulder_width", 100.0 / 8.4)]);
    let r = engine::resolve(
        &rig,
        &Base {
            local_pos: &shaped,
            scale: &rig.scale,
        },
        &v,
    );
    let p = position(&r, collar).expect("collar");
    assert!(p.distance(rig.local_pos[collar]) > engine::VIEWER_THRESHOLD);
    assert!(p.distance(rig.local_pos[collar]) < 0.001);
}

#[test]
fn fingerprint_is_stable_and_follows_the_content() {
    let rig = rig();
    let a = resolve(&rig, &values(&[("shoulder_width", 50.0)]));
    let b = resolve(&rig, &values(&[("shoulder_width", 50.0)]));
    let c = resolve(&rig, &values(&[("shoulder_width", 51.0)]));
    assert_eq!(engine::fingerprint(&rig, &a), engine::fingerprint(&rig, &b));
    assert_ne!(engine::fingerprint(&rig, &a), engine::fingerprint(&rig, &c));
    assert_eq!(engine::fingerprint(&rig, &a).len(), 16);
}

#[test]
fn values_come_back_from_a_deformer_s_overrides() {
    let rig = rig();
    let base = Base {
        local_pos: &rig.local_pos,
        scale: &rig.scale,
    };
    // a slider alone on its joints comes back as it was
    for (id, value) in [
        ("shoulder_width", 60.0),
        ("neck_length", 25.0),
        ("chin_height", 80.0),
        ("thigh_length", -40.0),
    ] {
        let r = resolve(&rig, &values(&[(id, value)]));
        let back = engine::recover(&rig, &base, &r.joints);
        assert_eq!(back.value(id, 0), value, "{id}");
        assert_eq!(
            engine::fingerprint(&rig, &resolve(&rig, &back)),
            engine::fingerprint(&rig, &r),
            "{id}"
        );
    }
    // shared joints: other sliders, the same deformer
    let mixed = values(&[
        ("leg_length", -40.0),
        ("arm_length", 30.0),
        ("shoulder_width", 20.0),
        ("eye_spacing", 50.0),
    ]);
    let r = resolve(&rig, &mixed);
    let back = engine::recover(&rig, &base, &r.joints);
    let again = resolve(&rig, &back);
    assert_eq!(again.joints.len(), r.joints.len());
    for ((a, pa), (b, pb)) in again.joints.iter().zip(&r.joints) {
        assert_eq!(a, b);
        assert!(pa.distance(*pb) < 0.0005, "{} {pa} {pb}", rig.canonical_names[*a]);
    }
}

// ---------------------------------------------------------------- mesh

fn poc() -> (Arc<Rig>, Resolved) {
    let rig = rig();
    let r = resolve(
        &rig,
        &values(&[("shoulder_width", 70.0), ("arm_length", 30.0), ("leg_length", 20.0)]),
    );
    (rig, r)
}

#[test]
fn the_deformer_mesh_is_valid_tiny_and_weighted_to_every_joint() {
    let (rig, r) = poc();
    let model = mesh::model(&rig, &r).expect("model");
    let skin = model.skin.as_ref().expect("skin");
    assert_eq!(skin.names.len(), r.joints.len());
    assert_eq!(model.faces.len(), 1);
    assert_eq!(model.triangles(), r.joints.len());
    assert!(model.size.max_element() <= 0.0101, "a 1 cm cluster: {}", model.size);
    let mut weighted = vec![false; skin.names.len()];
    for v in &model.faces[0].vertices {
        assert_eq!(v.weights, [1.0, 0.0, 0.0, 0.0]);
        weighted[v.joints[0] as usize] = true;
    }
    assert!(weighted.iter().all(|w| *w));
    assert!(mesh::model(&rig, &Resolved::default()).is_err(), "no neutral deformer");
}

#[test]
fn the_asset_carries_exactly_the_overrides_and_upload_matches_preview() {
    let (rig, r) = poc();
    let model = mesh::model(&rig, &r).expect("model");
    let local = mesh::local_asset(&model).expect("local");
    let skin = mesh::validate(&rig, &r, &local).expect("valid");
    assert!(!skin.lock_scale_if_joint_position && skin.pelvis_offset == 0.0);
    let request = mesh::request(&model, Uuid::from_u128(7), &mesh::item_name("My Shape"), "d").expect("request");
    // the upload's mesh (best compression) decodes to the same skin
    let resources = aurora_llsd::from_xml(&request.resources).expect("resources");
    let aurora_llsd::Llsd::Binary(uploaded) = &resources["mesh_list"][0] else {
        panic!("mesh bytes");
    };
    let uploaded_skin = mesh::read_skin(uploaded).expect("uploaded skin");
    assert_eq!(uploaded_skin.joint_names, skin.joint_names);
    assert_eq!(uploaded_skin.alt_inverse_bind, skin.alt_inverse_bind);
    assert_eq!(
        resources["instance_list"][0]["face_list"][0]["diffuse_color"][3].as_f64(),
        0.0,
        "invisible"
    );
    let query = aurora_llsd::from_xml(&request.query).expect("query");
    assert_eq!(query["asset_type"].as_str(), "mesh");
    assert_eq!(query["inventory_type"].as_str(), "object");
}

#[test]
fn the_preview_applies_the_same_positions_as_a_worn_deformer() {
    let (rig, r) = poc();
    let model = mesh::model(&rig, &r).expect("model");
    let skin = mesh::validate(&rig, &r, &mesh::local_asset(&model).expect("asset")).expect("skin");
    let mut overrides = JointOverrides::new(&rig);
    overrides.add(&rig, Uuid::from_u128(1), &skin);
    let mut local = rig.local_pos.clone();
    let mut scale = rig.scale.clone();
    overrides.apply(&rig, &mut local, &mut scale);
    for (j, p) in &r.joints {
        assert!(local[*j].distance(*p) < 1e-6, "{}", rig.canonical_names[*j]);
    }
    assert_eq!(scale, rig.scale, "scales are not locked");
    let untouched = joint(&rig, "mHead");
    assert_eq!(local[untouched], rig.local_pos[untouched]);
}

#[test]
fn item_names_fit_an_inventory_name() {
    let long = "x".repeat(200);
    let name = mesh::item_name(&long);
    assert!(name.len() <= 63 && name.starts_with("Aurora Body Deformer"));
    assert_eq!(mesh::item_name("  "), "Aurora Body Deformer");
    let accents = mesh::item_name(&"é".repeat(60));
    assert!(accents.len() <= 63);
}

// ---------------------------------------------------------------- conflicts

#[test]
fn shared_joints_are_found_and_others_ignored() {
    let (rig, r) = poc();
    let mine = mesh::model(&rig, &r).expect("model");
    let mine = mesh::validate(&rig, &r, &mesh::local_asset(&mine).expect("a")).expect("s");
    let other = resolve(&rig, &values(&[("shoulder_width", -30.0), ("neck_length", 50.0)]));
    let other = mesh::model(&rig, &other).expect("other");
    let other_skin = mesh::read_skin(&mesh::local_asset(&other).expect("a")).expect("s");
    let shared = conflicts::shared_joints(&rig, &r.joints, &[(Uuid::from_u128(9), Arc::new(other_skin))]);
    let collars = [joint(&rig, "mCollarLeft"), joint(&rig, "mCollarRight")];
    assert_eq!(shared.len(), 2);
    assert!(collars.iter().all(|c| shared.contains(c)));
    assert!(conflicts::shared_joints(&rig, &r.joints, &[]).is_empty());
    let _ = mine;
}

// ---------------------------------------------------------------- plan

fn deformer(item: u128, fingerprint: &str) -> Deformer {
    Deformer {
        item: Uuid::from_u128(item),
        asset: Uuid::from_u128(item + 1000),
        fingerprint: fingerprint.into(),
        shape: Uuid::from_u128(5),
        name: "Aurora Body Deformer – Test".into(),
        values: Values::default(),
        config_version: 1,
        created: 0,
        cost: 10,
        uploader: Uuid::nil(),
    }
}

fn inputs<'a>(
    store: &'a Store,
    worn: &'a [Uuid],
    fingerprint: &'a str,
    neutral: bool,
    exists: &'a dyn Fn(&Uuid) -> bool,
) -> PlanInputs<'a> {
    PlanInputs {
        store,
        enabled: true,
        neutral,
        fingerprint,
        worn_ours: worn,
        exists,
        attachments: 3,
        attachment_limit: 38,
    }
}

#[test]
fn the_plan_uploads_only_when_no_deformer_has_these_overrides() {
    let mut store = Store::default();
    let all = |_: &Uuid| true;
    // nothing made yet: upload
    assert!(matches!(save::plan(&inputs(&store, &[], "aa", false, &all)), Plan::Upload { .. }));
    // the worn one already matches: nothing but the shape
    store.record(deformer(1, "aa"), AGENT);
    let worn = [Uuid::from_u128(1)];
    assert_eq!(save::plan(&inputs(&store, &worn, "aa", false, &all)), Plan::ShapeOnly);
    // an earlier deformer matches: reuse it, the worn one comes off
    store.record(deformer(2, "bb"), AGENT);
    assert_eq!(
        save::plan(&inputs(&store, &worn, "bb", false, &all)),
        Plan::Reuse {
            item: Uuid::from_u128(2),
            detach: vec![Uuid::from_u128(1)]
        }
    );
    // but not when its item was deleted
    let gone = |i: &Uuid| *i != Uuid::from_u128(2);
    assert!(matches!(
        save::plan(&inputs(&store, &worn, "bb", false, &gone)),
        Plan::Upload { .. }
    ));
    // neutral: no neutral deformer, ours comes off
    assert_eq!(
        save::plan(&inputs(&store, &worn, "", true, &all)),
        Plan::Remove { detach: worn.to_vec() }
    );
    assert_eq!(save::plan(&inputs(&store, &[], "", true, &all)), Plan::ShapeOnly);
    // turned off: ours comes off, the values stay in the record
    let mut off = inputs(&store, &worn, "aa", false, &all);
    off.enabled = false;
    assert_eq!(save::plan(&off), Plan::Remove { detach: worn.to_vec() });
}

#[test]
fn a_full_attachment_list_is_refused_before_paying() {
    let store = Store::default();
    let all = |_: &Uuid| true;
    let mut full = inputs(&store, &[], "aa", false, &all);
    full.attachments = 38;
    assert!(matches!(save::plan(&full), Plan::Refuse(_)));
    // replacing our own worn one needs no free slot
    let worn = [Uuid::from_u128(1)];
    let mut swap = inputs(&store, &worn, "aa", false, &all);
    swap.attachments = 38;
    assert!(matches!(save::plan(&swap), Plan::Upload { .. }));
}

// ---------------------------------------------------------------- the save's steps

fn job(rig: &Rig, r: &Resolved) -> save::Job {
    let model = mesh::model(rig, r).expect("model");
    save::Job {
        request: mesh::request(&model, Uuid::from_u128(77), "Aurora Body Deformer – T", "d").expect("request"),
        fingerprint: engine::fingerprint(rig, r),
        values: Values::default(),
        shape: Uuid::from_u128(5),
        detach: Vec::new(),
    }
}

fn reply(created: Option<(Uuid, Uuid)>) -> Result<Reply, String> {
    Ok(Reply {
        contents: Vec::new(),
        folders: Vec::new(),
        moves_queued: false,
        refresh: Vec::new(),
        copies: Vec::new(),
        removed: Vec::new(),
        created: created.into_iter().collect(),
    })
}

fn sent(outs: &[Out]) -> Vec<&NetCommand> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Send(c) => Some(c),
            _ => None,
        })
        .collect()
}

fn receipt(item: u128) -> Receipt {
    Receipt {
        item: InvItem {
            id: Uuid::from_u128(item),
            asset_id: Uuid::from_u128(item + 1),
            name: "Aurora Body Deformer – T".into(),
            ..Default::default()
        },
        cost: 10,
    }
}

/// Drives a saver from the start to the fee: three folders made, quoted.
fn to_fee(saver: &mut Saver, old: Vec<Uuid>) -> Uuid {
    let (rig, r) = poc();
    let now = Instant::now();
    let root = Uuid::from_u128(100);
    let outs = saver.start(Plan::Upload { detach: old }, Some(job(&rig, &r)), (root, 0), now);
    let mut outs = outs;
    for depth in 0..3 {
        let commands = sent(&outs);
        let Some(NetCommand::EditInventory { request, change }) = commands.first() else {
            panic!("folder {depth}: {outs:?}");
        };
        let aurora_net::inventory::operations::Operation::Folder { id, name, .. } = &change.operations[0] else {
            panic!("a folder");
        };
        assert_eq!(name, save::FOLDERS[depth]);
        let request = *request;
        let id = *id;
        outs = saver
            .folder_created(request, &reply(Some((id, Uuid::from_u128(200 + depth as u128)))))
            .expect("ours");
    }
    let commands = sent(&outs);
    let Some(NetCommand::QuoteMesh { request, upload }) = commands.first() else {
        panic!("quote: {outs:?}");
    };
    assert_eq!(upload.folder, Uuid::from_u128(202), "the deepest folder");
    let query = aurora_llsd::from_xml(&upload.query).expect("query");
    assert_eq!(query["folder_id"].as_uuid(), Uuid::from_u128(202));
    let request = *request;
    let outs = saver
        .quoted(
            request,
            Ok(Quote {
                token: Uuid::from_u128(300),
                cost: 12,
                data: aurora_llsd::Llsd::new_map(),
            }),
        )
        .expect("ours");
    assert!(outs.is_empty());
    assert_eq!(saver.fee(), Some(12), "the server's fee, as asked");
    request
}

#[test]
fn a_new_deformer_goes_folder_fee_yes_upload_wear_detach_shape() {
    let mut saver = Saver::default();
    let old = Uuid::from_u128(1);
    let request = to_fee(&mut saver, vec![old]);
    // nothing is uploaded before the yes
    let outs = saver.confirm(true);
    assert!(matches!(sent(&outs)[..], [NetCommand::UploadMesh { token, .. }] if *token == Uuid::from_u128(300)));
    let now = Instant::now();
    let outs = saver.uploaded(request, Ok(receipt(50)), now, 1000).expect("ours");
    assert!(matches!(&outs[0], Out::Record(d) if d.item == Uuid::from_u128(50) && d.asset == Uuid::from_u128(51)));
    assert!(matches!(&outs[1], Out::Wear(i) if *i == Uuid::from_u128(50)));
    // the old one stays on until the new one is worn
    assert!(saver.poll(&|_| false, now).is_empty());
    let outs = saver.poll(&|i| *i == Uuid::from_u128(50), now);
    assert!(matches!(&outs[..], [Out::Detach(d), Out::SaveShape] if d == &vec![old]));
    assert!(!saver.busy());
}

#[test]
fn cancelling_the_fee_uploads_nothing_and_keeps_the_values() {
    let mut saver = Saver::default();
    to_fee(&mut saver, Vec::new());
    let outs = saver.confirm(false);
    assert!(matches!(sent(&outs)[..], [NetCommand::DiscardMeshQuote(t)] if *t == Uuid::from_u128(300)));
    assert!(!outs.iter().any(|o| matches!(
        o,
        Out::Send(NetCommand::UploadMesh { .. }) | Out::Wear(_) | Out::Detach(_) | Out::SaveShape
    )));
    assert!(matches!(outs.last(), Some(Out::Failed(_))));
    assert!(!saver.busy());
    // a later yes without a new fee query does nothing
    assert!(saver.confirm(true).is_empty());
}

#[test]
fn a_failed_upload_changes_nothing_and_can_be_tried_again() {
    let mut saver = Saver::default();
    let request = to_fee(&mut saver, vec![Uuid::from_u128(1)]);
    saver.confirm(true);
    let outs = saver.uploaded(request, Err(Error::Rejected), Instant::now(), 1000).expect("ours");
    assert!(matches!(&outs[..], [Out::Failed(_)]), "no wear, no detach, no record: {outs:?}");
    assert!(!saver.busy());
    assert!(saver.uncertain.is_none(), "a clear refusal was not paid");
    // a second save starts again from the fee query
    to_fee(&mut saver, Vec::new());
}

#[test]
fn an_unconfirmed_upload_is_found_in_the_inventory_and_not_paid_twice() {
    let mut saver = Saver::default();
    let request = to_fee(&mut saver, Vec::new());
    saver.confirm(true);
    saver.uploaded(request, Err(Error::Unknown), Instant::now(), 1000);
    let uncertain = saver.uncertain.clone().expect("remembered");
    // the inventory, as fetched after: the folders and the item made
    let mut inv = crate::world::inventory::Inventory {
        root: Uuid::from_u128(100),
        ..Default::default()
    };
    let mut parent = inv.root;
    let mut folders = vec![aurora_net::inventory::InvFolder {
        id: inv.root,
        name: "My Inventory".into(),
        ..Default::default()
    }];
    for (i, name) in save::FOLDERS.iter().enumerate() {
        let id = Uuid::from_u128(200 + i as u128);
        folders.push(aurora_net::inventory::InvFolder {
            id,
            parent,
            name: (*name).into(),
            ..Default::default()
        });
        parent = id;
    }
    inv.created_folders(folders);
    inv.items.insert(
        Uuid::from_u128(60),
        InvItem {
            id: Uuid::from_u128(60),
            asset_id: Uuid::from_u128(61),
            parent,
            name: uncertain.name.clone(),
            inv_type: 6,
            created_at: 1001,
            ..Default::default()
        },
    );
    assert!(saver.adopt_uncertain(&inv, "other").is_none(), "only the same deformer");
    let adopted = saver.adopt_uncertain(&inv, &uncertain.fingerprint).expect("found");
    assert_eq!(adopted.item, Uuid::from_u128(60));
    assert_eq!(adopted.asset, Uuid::from_u128(61));
    assert!(saver.uncertain.is_none());
}

#[test]
fn a_wear_that_never_comes_stops_the_save_but_keeps_the_paid_deformer() {
    let mut saver = Saver::default();
    let request = to_fee(&mut saver, Vec::new());
    saver.confirm(true);
    let start = Instant::now();
    let outs = saver.uploaded(request, Ok(receipt(50)), start, 1000).expect("ours");
    assert!(matches!(&outs[0], Out::Record(_)), "recorded before the wear");
    let outs = saver.poll(&|_| false, start + save::WEAR_TIMEOUT + Duration::from_secs(1));
    assert!(matches!(&outs[..], [Out::Failed(_)]));
    assert!(!saver.busy());
}

#[test]
fn replies_of_other_requests_are_left_to_their_owners() {
    let mut saver = Saver::default();
    assert!(saver.folder_created(Uuid::from_u128(1), &reply(None)).is_none());
    assert!(saver.quoted(Uuid::from_u128(1), Err(Error::Rejected)).is_none());
    assert!(
        saver
            .uploaded(Uuid::from_u128(1), Err(Error::Rejected), Instant::now(), 0)
            .is_none()
    );
    let request = to_fee(&mut saver, Vec::new());
    assert!(saver.quoted(request, Err(Error::Rejected)).is_none(), "already quoted");
    // a second save while one runs does nothing
    assert!(saver.start(Plan::ShapeOnly, None, (Uuid::nil(), 0), Instant::now()).is_empty());
}

#[test]
fn reuse_wears_without_paying_and_remove_only_takes_ours_off() {
    let mut saver = Saver::default();
    let now = Instant::now();
    let outs = saver.start(
        Plan::Reuse {
            item: Uuid::from_u128(2),
            detach: vec![Uuid::from_u128(1)],
        },
        None,
        (Uuid::nil(), 0),
        now,
    );
    assert!(matches!(&outs[..], [Out::Wear(i)] if *i == Uuid::from_u128(2)));
    assert!(sent(&outs).is_empty(), "no upload");
    let outs = saver.poll(&|i| *i == Uuid::from_u128(2), now);
    assert!(matches!(&outs[..], [Out::Detach(d), Out::SaveShape] if d == &vec![Uuid::from_u128(1)]));
    let mut saver = Saver::default();
    let outs = saver.start(
        Plan::Remove {
            detach: vec![Uuid::from_u128(1)],
        },
        None,
        (Uuid::nil(), 0),
        now,
    );
    assert!(matches!(&outs[..], [Out::Detach(_), Out::SaveShape]));
}

#[test]
fn mesh_permission_and_funds_refusals_stop_before_the_upload() {
    let mut saver = Saver::default();
    let (rig, r) = poc();
    let mut outs = saver.start(
        Plan::Upload { detach: vec![] },
        Some(job(&rig, &r)),
        (Uuid::from_u128(5), 3),
        Instant::now(),
    );
    let Some(NetCommand::QuoteMesh { request, .. }) = sent(&outs).first().copied() else {
        panic!("quote at once when the folders exist: {outs:?}");
    };
    let request = *request;
    outs = saver.quoted(request, Err(Error::MeshPermission)).expect("ours");
    assert!(matches!(&outs[..], [Out::Failed(_)]));
    assert!(!saver.busy());
}

// ---------------------------------------------------------------- record and session

#[test]
fn the_record_round_trips_and_drops_unknown_sliders() {
    let dir = std::env::temp_dir().join(format!("aurora-deform-{}", Uuid::new_v4()));
    let path = dir.join(super::store::FILE);
    let mut store = Store {
        unlocked: true,
        enabled: true,
        ..Default::default()
    };
    store.values.insert(Uuid::from_u128(5), values(&[("shoulder_width", 40.0)]));
    store.record(deformer(1, "aa"), AGENT);
    store.save(&path);
    let back = Store::load(&path);
    assert_eq!(back, store);
    let text = std::fs::read_to_string(&path).expect("file");
    std::fs::write(&path, text.replace("shoulder_width", "removed_slider")).expect("write");
    assert!(Store::load(&path).values[&Uuid::from_u128(5)].is_neutral());
    std::fs::write(&path, "not json").expect("write");
    assert_eq!(Store::load(&path), Store::default());
    let _ = std::fs::remove_dir_all(dir);
    assert!(store.forget_missing(|_| false));
    assert!(store.deformers.is_empty());
}

#[test]
fn closing_without_saving_restores_the_values() {
    let mut session = Session::default();
    session.store.values.insert(Uuid::from_u128(5), values(&[("arm_length", 10.0)]));
    session.open(Uuid::from_u128(5), || None);
    assert!(!session.dirty());
    session.values.set("arm_length", 0, 90.0, true);
    session.enabled = true;
    assert!(session.dirty());
    session.close();
    assert_eq!(session.values.value("arm_length", 0), 10.0);
    assert!(!session.active);
    // a shape without a record takes the values of the worn deformer
    let mut session = Session::default();
    session.open(Uuid::from_u128(6), || Some(values(&[("leg_length", 30.0)])));
    assert_eq!(session.values.value("leg_length", 0), 30.0);
}

#[test]
fn symmetry_on_joins_a_split_pair_on_its_left_value() {
    let mut session = Session::default();
    session.store.symmetry = false;
    session.values.set("arm_length", 0, 50.0, false);
    session.values.set("arm_length", 1, -10.0, false);
    session.set_symmetry(true);
    assert_eq!(session.values.get("arm_length"), Some([50.0, 50.0]));
}

#[test]
fn undo_and_redo_step_through_whole_edits() {
    let mut session = Session::default();
    session.open(Uuid::from_u128(5), || None);
    for value in [10.0, 20.0, 30.0] {
        let before = session.values.clone();
        session.values.set("leg_length", 0, value, true);
        session.begin_edit(&before);
    }
    session.end_edit();
    let before = session.values.clone();
    session.values.set("arm_length", 0, 50.0, true);
    session.begin_edit(&before);
    assert!(session.undo(), "the open edit is a step too");
    assert_eq!(session.values.value("arm_length", 0), 0.0);
    assert_eq!(session.values.value("leg_length", 0), 30.0);
    assert!(session.undo(), "the drag 10 → 30 is one step");
    assert!(session.values.is_neutral());
    assert!(!session.undo());
    assert!(session.redo() && session.redo());
    assert_eq!(session.values.value("arm_length", 0), 50.0);
    assert!(!session.redo());
}

#[test]
fn fitted_sliders_move_only_collision_volumes_and_fullness_goes_both_ways() {
    let rig = rig();
    // The Fitted Mesh tag is all or nothing: a slider that mixed bones and
    // collision volumes would half work on a non-Fitted body.
    for slider in catalog::SLIDERS {
        let volumes = slider.effects.iter().filter(|e| catalog::is_collision_volume(e.joint)).count();
        assert!(volumes == 0 || slider.fitted(), "{} mixes bones and collision volumes", slider.id);
    }
    for id in [
        "body_fullness",
        "belly_size",
        "bust_size",
        "butt_size",
        "torso_muscles",
        "leg_muscles",
    ] {
        assert!(catalog::find(id).expect(id).fitted(), "{id}");
    }
    let belly = joint(&rig, "BELLY");
    let handles = [joint(&rig, "LEFT_HANDLE"), joint(&rig, "RIGHT_HANDLE")];
    for (value, sign) in [(100.0, 1.0), (-100.0, -1.0)] {
        let r = resolve(&rig, &values(&[("body_fullness", value)]));
        let forward = position(&r, belly).expect("belly moved").x - rig.local_pos[belly].x;
        assert!(forward * sign > 0.02, "belly {forward} at {value}");
        for h in handles {
            let out = position(&r, h).expect("handle moved").y.abs() - rig.local_pos[h].y.abs();
            assert!(out * sign > 0.02, "handle {out} at {value}");
        }
    }
}

/// A body rigged to the main bones only (no collision volumes, no face
/// bones, like a classic mesh body): the Fitted Mesh and face sliders are
/// greyed out, those that move its bones are not.
#[test]
fn sliders_the_worn_body_does_not_follow_are_found() {
    let rig = rig();
    let bound: Vec<usize> = (0..rig.len())
        .filter(|&j| {
            let name = &rig.canonical_names[j];
            !catalog::is_collision_volume(name) && !name.starts_with("mFace") && name.starts_with('m')
        })
        .filter(|&j| {
            // the face's own bones hang under mFaceRoot
            let mut at = Some(j);
            while let Some(i) = at {
                if rig.canonical_names[i] == "mFaceRoot" {
                    return false;
                }
                at = rig.parent[i];
            }
            true
        })
        .collect();
    let ignored = conflicts::ignored_sliders(&rig, &bound);
    assert!(ignored.contains(&"belly_size"), "a Fitted Mesh slider: {ignored:?}");
    assert!(ignored.contains(&"jaw_width"), "a face slider");
    assert!(!ignored.contains(&"leg_length") && !ignored.contains(&"arm_length"));
    // a Fitted Mesh body follows the collision volumes too
    let all: Vec<usize> = (0..rig.len()).collect();
    assert!(conflicts::ignored_sliders(&rig, &all).is_empty());
    // a parent's position moves its children: bound to a hand only, the
    // arm length still shows
    let hand = *rig.names.get("mWristLeft").expect("wrist");
    assert!(!conflicts::ignored_sliders(&rig, &[hand]).contains(&"arm_length"));
}

/// A worn mesh body holding the left knee and ankle (the Legacy body's own
/// rigging, the author's grid test of 2026-12-04): the leg length moves the
/// hips instead, on both sides alike, and never the held joints; a finger
/// or a collision volume keeps its own joint.
#[test]
fn joints_held_by_the_body_move_a_free_bone_above_on_both_sides() {
    let rig = rig();
    let base = Base {
        local_pos: &rig.local_pos,
        scale: &rig.scale,
    };
    let taken = [joint(&rig, "mKneeLeft"), joint(&rig, "mAnkleLeft")];
    let leg = values(&[("leg_length", 60.0)]);
    let free = engine::resolve(&rig, &base, &leg);
    let held = engine::resolve_avoiding(&rig, &base, &leg, &taken);
    for name in ["mKneeLeft", "mKneeRight", "mAnkleLeft", "mAnkleRight"] {
        assert!(position(&held, joint(&rig, name)).is_none(), "{name} left to the body");
    }
    let (hl, hr) = (joint(&rig, "mHipLeft"), joint(&rig, "mHipRight"));
    let (dl, dr) = (
        position(&held, hl).expect("left hip") - rig.local_pos[hl],
        position(&held, hr).expect("right hip") - rig.local_pos[hr],
    );
    assert!(dl.z < -0.05, "the leg goes down: {dl}");
    // the SL skeleton itself differs left to right by a few millimetres
    assert!(
        (dl.z - dr.z).abs() < 0.006 && (dl.y + dr.y).abs() < 0.006,
        "both sides alike: {dl} {dr}"
    );
    // the whole leg grows by what the knee and ankle would have moved
    let grown = |r: &Resolved, a: &str| position(r, joint(&rig, a)).map_or(0.0, |p| (p - rig.local_pos[joint(&rig, a)]).length());
    let free_total = grown(&free, "mKneeLeft") + grown(&free, "mAnkleLeft");
    assert!((dl.length() - free_total).abs() < 0.01, "{} vs {free_total}", dl.length());
    // only the knee held: the thigh's part goes to the hip, the shin's stays
    let knee_only = engine::resolve_avoiding(&rig, &base, &leg, &taken[..1]);
    assert!(position(&knee_only, hl).is_some() && position(&knee_only, joint(&rig, "mAnkleRight")).is_some());
    assert!(position(&knee_only, joint(&rig, "mKneeRight")).is_none());
    // a held collision volume and a held finger keep their own joint
    let arm = values(&[("upper_arm_bulk", 50.0), ("thumb_length", 50.0)]);
    let cv_taken = [
        joint(&rig, "L_UPPER_ARM"),
        joint(&rig, "mHandThumb2Left"),
        joint(&rig, "mHandThumb3Left"),
    ];
    assert_eq!(
        engine::resolve_avoiding(&rig, &base, &arm, &cv_taken),
        engine::resolve(&rig, &base, &arm)
    );
}

// ------------------------------------------------- creator and permissions

/// Someone else: another creator, another account on the same PC.
const OTHER: Uuid = Uuid::from_u128(0x0B0B);
/// The shape item `deformer()` records its deformers for.
const SHAPE: Uuid = Uuid::from_u128(5);

/// A deformer's inventory item: the mesh object `creator` made, `owner` holds.
fn deformer_item(item: u128, creator: Uuid, owner: Uuid) -> InvItem {
    InvItem {
        id: Uuid::from_u128(item),
        asset_id: Uuid::from_u128(item + 1000),
        name: "Aurora Body Deformer – Test".into(),
        asset_type: 6,
        inv_type: 6,
        creator,
        owner,
        owner_mask: crate::world::inventory::actions::FULL,
        ..Default::default()
    }
}

/// The shape item `SHAPE`, made by someone else, held by `owner`.
fn shape_item(owner: Uuid, owner_mask: u32, everyone_mask: u32, group_owned: bool) -> InvItem {
    InvItem {
        id: SHAPE,
        asset_id: Uuid::from_u128(0x5A5E),
        name: "Shape".into(),
        asset_type: 13,
        inv_type: 18,
        flags: 0,
        creator: OTHER,
        owner,
        owner_mask,
        everyone_mask,
        group_owned,
        group_id: if group_owned { Uuid::from_u128(0x6E0) } else { Uuid::nil() },
        ..Default::default()
    }
}

/// A world where our avatar (the demo's) wears the objects of the items
/// `worn` and, linked in the Current Outfit, `shape`; `items` are in the
/// inventory too.
fn wearing(worn: &[Uuid], shape: Option<&InvItem>, items: Vec<InvItem>) -> crate::world::World {
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::{NetEvent, inventory::InvFolder};
    static LIB: OnceLock<Arc<AvatarLibrary>> = OnceLock::new();
    let mut world = crate::world::World::new(LIB.get_or_init(|| Arc::new(AvatarLibrary::load())).clone());
    let me = crate::demo::DEMO_AGENT;
    world.agent_id = me;
    let (handle, avatar) = crate::demo::events()
        .into_iter()
        .find_map(|ev| match ev {
            NetEvent::ObjectUpdates { handle, objects } => objects.into_iter().find(|o| o.full_id == me).map(|o| (handle, o)),
            _ => None,
        })
        .expect("the demo has our avatar");
    world.objects.upsert(handle, avatar.clone());
    for (n, item) in worn.iter().enumerate() {
        let mut o = avatar.clone();
        o.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        o.local_id = avatar.local_id + 1 + n as u32;
        o.full_id = Uuid::from_u128(0xA770 + n as u128);
        o.parent_id = avatar.local_id;
        o.state = 0x20;
        o.name_values = format!("AttachItemID STRING RW SV {item}");
        world.objects.upsert(handle, o);
    }
    let (root, cof, link) = (Uuid::from_u128(0x700), Uuid::from_u128(0x701), Uuid::from_u128(0x702));
    world.inventory.root = root;
    let folder = |id, parent, name: &str, type_default, children, items| Folder {
        info: InvFolder {
            id,
            parent,
            name: name.into(),
            type_default,
            version: 1,
            ..Default::default()
        },
        children,
        items,
        state: FetchState::Fetched,
        library: false,
    };
    let links = shape.map(|_| vec![link]).unwrap_or_default();
    world
        .inventory
        .folders
        .insert(root, folder(root, Uuid::nil(), "My Inventory", 8, vec![cof], Vec::new()));
    world.inventory.folders.insert(
        cof,
        folder(
            cof,
            root,
            "Current Outfit",
            crate::world::outfit::FT_CURRENT_OUTFIT,
            Vec::new(),
            links,
        ),
    );
    if let Some(shape) = shape {
        world.inventory.items.insert(
            link,
            InvItem {
                id: link,
                parent: cof,
                asset_type: 24,
                inv_type: 18,
                asset_id: shape.id,
                ..Default::default()
            },
        );
        world.inventory.items.insert(shape.id, shape.clone());
    }
    for item in items {
        world.inventory.items.insert(item.id, item);
    }
    world
}

/// The record alone never makes a deformer ours: its inventory item must
/// name this account as its creator, and the record must say this account
/// uploaded it. Anything not known refuses.
#[test]
fn only_a_deformer_this_account_uploaded_and_created_is_ours() {
    let mut store = Store::default();
    store.record(deformer(1, "aa"), AGENT);
    let mine = deformer_item(1, AGENT, AGENT);
    assert!(store.verified(Some(&mine), AGENT));
    // the record names it, but another creator made it: bought, given,
    // passed on, or a record edited by hand
    assert!(!store.verified(Some(&deformer_item(1, OTHER, AGENT)), AGENT));
    // creator not known
    assert!(!store.verified(Some(&deformer_item(1, Uuid::nil(), AGENT)), AGENT));
    // no inventory item, no account
    assert!(!store.verified(None, AGENT));
    assert!(!store.verified(Some(&mine), Uuid::nil()));
    // our creation, but no record of its upload
    assert!(!store.verified(Some(&deformer_item(2, AGENT, AGENT)), AGENT));
    // a record another account of this PC wrote
    let mut theirs = Store::default();
    theirs.record(deformer(1, "aa"), OTHER);
    assert!(!theirs.verified(Some(&mine), AGENT));
    // logged in as that other account, our deformer is not theirs either
    assert!(!store.verified(Some(&deformer_item(1, AGENT, OTHER)), OTHER));
}

/// A record of an earlier version (no uploader) and a record file edited to
/// claim someone else's deformer verify nothing.
#[test]
fn a_record_without_its_uploader_or_edited_by_hand_verifies_nothing() {
    let dir = std::env::temp_dir().join(format!("aurora-deform-{}", Uuid::new_v4()));
    let path = dir.join(super::store::FILE);
    let mut store = Store::default();
    store.record(deformer(1, "aa"), AGENT);
    store.save(&path);
    let edit = |change: &dyn Fn(&mut serde_json::Map<String, serde_json::Value>)| {
        let text = std::fs::read_to_string(&path).expect("file");
        let mut json: serde_json::Value = serde_json::from_str(&text).expect("json");
        for d in json["deformers"].as_array_mut().expect("deformers") {
            change(d.as_object_mut().expect("a deformer"));
        }
        std::fs::write(&path, serde_json::to_string(&json).expect("json")).expect("write");
        Store::load(&path)
    };
    let older = edit(&|d| {
        d.remove("uploader");
    });
    assert_eq!(older.deformers.len(), 1);
    assert!(older.deformers[0].uploader.is_nil());
    assert!(!older.verified(Some(&deformer_item(1, AGENT, AGENT)), AGENT));
    // the record made to name a foreign deformer: its creator says no
    let forged = edit(&|d| {
        d.insert("item".into(), serde_json::json!(Uuid::from_u128(7)));
        d.insert("uploader".into(), serde_json::json!(AGENT));
    });
    assert_eq!(forged.deformers[0].item, Uuid::from_u128(7));
    assert!(!forged.verified(Some(&deformer_item(7, OTHER, AGENT)), AGENT));
    let _ = std::fs::remove_dir_all(dir);
}

/// Worn deformers: only those this account made count as ours (to read
/// back, reuse or take off), and only they are read back into the sliders:
/// another creator's mesh is not even read.
#[test]
fn a_worn_deformer_is_read_back_only_when_this_account_made_it() {
    let me = crate::demo::DEMO_AGENT;
    let rig = rig();
    let r = resolve(&rig, &values(&[("shoulder_width", 40.0)]));
    let skin = Arc::new(mesh::read_skin(&mesh::local_asset(&mesh::model(&rig, &r).expect("model")).expect("asset")).expect("skin"));
    let item = Uuid::from_u128(1);
    let cases = [
        ("made by this account", deformer_item(1, me, me), true),
        ("another creator", deformer_item(1, OTHER, me), false),
        ("creator not known", deformer_item(1, Uuid::nil(), me), false),
    ];
    for (case, inv_item, ours) in cases {
        let world = wearing(&[item], None, vec![inv_item]);
        let mut session = Session::default();
        session.store.record(deformer(1, "aa"), me);
        let read = std::cell::Cell::new(false);
        let recovered = session.recover_worn(&world, |_| {
            read.set(true);
            Some(skin.clone())
        });
        assert_eq!(recovered.is_some(), ours, "{case}");
        assert_eq!(read.get(), ours, "{case}: the mesh read");
        assert_eq!(session.worn_ours(&world), if ours { vec![item] } else { Vec::new() }, "{case}");
        // what open() restores: the recovered values, or nothing
        session.open(SHAPE, || recovered.clone());
        assert_eq!(session.values.is_neutral(), !ours, "{case}");
    }
    // ours, but no record of its upload on this PC: refused
    let world = wearing(&[item], None, vec![deformer_item(1, me, me)]);
    let session = Session::default();
    assert!(session.recover_worn(&world, |_| panic!("the mesh is not read")).is_none());
    assert!(session.worn_ours(&world).is_empty());
}

/// The save's own check: the shape being saved must be the worn shape and
/// grant this account modify, whatever the interface showed. Copy alone,
/// someone else's, a group's or a Library shape refuse; anything unknown
/// refuses.
#[test]
fn the_save_needs_modify_on_the_worn_shape() {
    use crate::world::inventory::actions::{COPY, FULL, MODIFY, TRANSFER};
    use save::Refusal::{NoModify, NotWorn, Unknown};
    let me = crate::demo::DEMO_AGENT;
    let library = Uuid::from_u128(0x11B);
    let cases = [
        ("own, full", shape_item(me, FULL, 0, false), Ok(())),
        ("own, modify only", shape_item(me, MODIFY, 0, false), Ok(())),
        ("own, copy only", shape_item(me, COPY, 0, false), Err(NoModify)),
        ("own, copy and transfer", shape_item(me, COPY | TRANSFER, 0, false), Err(NoModify)),
        ("own, transfer only", shape_item(me, TRANSFER, 0, false), Err(NoModify)),
        ("own, no rights", shape_item(me, 0, 0, false), Err(NoModify)),
        ("group-owned", shape_item(Uuid::from_u128(0x6E0), FULL, COPY, true), Err(NoModify)),
        ("someone else's", shape_item(OTHER, FULL, COPY, false), Err(NoModify)),
        ("Library", shape_item(library, FULL, COPY | TRANSFER, false), Err(NoModify)),
    ];
    let mut session = Session::default();
    session.open(SHAPE, || None);
    for (case, shape, expected) in cases {
        let world = wearing(&[], Some(&shape), Vec::new());
        assert_eq!(session.save_permission(&world, Some(SHAPE)), expected, "{case}");
        assert_eq!(
            save::shape_permission(world.inventory.items.get(&SHAPE), me, Some(SHAPE)),
            expected,
            "{case}"
        );
    }
    let mine = shape_item(me, FULL, 0, false);
    // in the inventory but not worn
    let world = wearing(&[], None, vec![mine.clone()]);
    assert_eq!(session.save_permission(&world, Some(SHAPE)), Err(NotWorn));
    // not in the inventory: its rights are not known
    let world = wearing(&[], None, Vec::new());
    assert_eq!(session.save_permission(&world, Some(SHAPE)), Err(Unknown));
    // the Studio edits another shape than the values belong to, or none
    let mut world = wearing(&[], Some(&mine), Vec::new());
    assert_eq!(session.save_permission(&world, Some(Uuid::from_u128(6))), Err(Unknown));
    assert_eq!(session.save_permission(&world, None), Err(Unknown));
    assert_eq!(session.save_permission(&world, Some(SHAPE)), Ok(()));
    // values restored or recovered change nothing: the shape decides
    session.values.set("arm_length", 0, 90.0, true);
    let no_modify = wearing(&[], Some(&shape_item(me, COPY, 0, false)), Vec::new());
    assert_eq!(session.save_permission(&no_modify, Some(SHAPE)), Err(NoModify));
    // no account (before the login)
    world.agent_id = Uuid::nil();
    assert_eq!(session.save_permission(&world, Some(SHAPE)), Err(Unknown));
}

/// Another creator's mesh gives which joints it binds or moves, never how
/// far: what the warnings and the greyed-out sliders need.
#[test]
fn a_foreign_mesh_gives_joints_only() {
    let rig = rig();
    let other = resolve(&rig, &values(&[("belly_size", 60.0)]));
    let skin = mesh::read_skin(&mesh::local_asset(&mesh::model(&rig, &other).expect("model")).expect("asset")).expect("skin");
    let joints = mesh::overridden_joints(&rig, &skin);
    let expected: Vec<usize> = mesh::overrides_of(&rig, &skin).into_iter().map(|(j, _)| j).collect();
    assert_eq!(joints, expected);
    assert!(!joints.is_empty());
    assert!(joints.iter().all(|j| *j < rig.local_pos.len()));
    // the joints it moves are taken away from our own sliders' overrides
    let mine = resolve(&rig, &values(&[("belly_size", 30.0), ("shoulder_width", 40.0)]));
    let others = [(Uuid::from_u128(9), Arc::new(skin))];
    let shared = conflicts::shared_joints(&rig, &mine.joints, &others);
    assert!(!shared.is_empty());
    assert!(shared.iter().all(|j| joints.contains(j)));
    let mut sorted = joints.clone();
    sorted.sort_unstable();
    assert_eq!(conflicts::taken_joints(&rig, &others), sorted);
}

// ------------------------------------------- the save, as the app runs it

/// A session open on `SHAPE` with an Advanced value set, unlocked and on:
/// what the Studio holds when Save is pressed.
fn edited_session() -> Session {
    let mut session = Session::default();
    session.store.unlocked = true;
    session.open(SHAPE, || None);
    session.enabled = true;
    session.values.set("arm_length", 0, 30.0, true);
    session
}

/// What `deform_save` hands the app, Save (`None`) or Save As (a name).
fn press_save(session: &mut Session, world: &crate::world::World, name: Option<&str>) -> Option<Vec<Out>> {
    match session.begin_save(world, Some(SHAPE), name.map(String::from), 38) {
        super::session::Begin::Regular => None,
        super::session::Begin::Handled(outs) => Some(outs),
    }
}

/// Whether any output asks the server for a fee or an upload, or wears or
/// takes something off.
fn reaches_the_grid(outs: &[Out]) -> bool {
    outs.iter().any(|o| match o {
        Out::Send(NetCommand::QuoteMesh { .. } | NetCommand::UploadMesh { .. }) => true,
        Out::Send(_) => false,
        Out::Wear(_) | Out::Detach(_) | Out::Record(_) => true,
        _ => false,
    })
}

/// Answers the saver's folder and fee requests until it waits for the
/// user's answer to the fee.
fn drive_to_fee(saver: &mut Saver, mut outs: Vec<Out>) {
    for depth in 0..3 {
        let commands = sent(&outs);
        let Some(NetCommand::EditInventory { request, change }) = commands.first() else {
            panic!("folder {depth}: {outs:?}");
        };
        let aurora_net::inventory::operations::Operation::Folder { id, .. } = &change.operations[0] else {
            panic!("a folder");
        };
        let (request, id) = (*request, *id);
        outs = saver
            .folder_created(request, &reply(Some((id, Uuid::from_u128(200 + depth as u128)))))
            .expect("ours");
    }
    let commands = sent(&outs);
    let Some(NetCommand::QuoteMesh { request, .. }) = commands.first() else {
        panic!("quote: {outs:?}");
    };
    let request = *request;
    let quote = Quote {
        token: Uuid::from_u128(300),
        cost: 12,
        data: aurora_llsd::Llsd::new_map(),
    };
    assert!(saver.quoted(request, Ok(quote)).expect("ours").is_empty());
    assert_eq!(saver.fee(), Some(12));
}

/// Save and Save As on a shape without modify: refused by the save itself,
/// with a message, and nothing at all is sent; with modify, the same press
/// starts the deformer's steps.
#[test]
fn save_and_save_as_without_modify_send_nothing() {
    use crate::world::inventory::actions::{COPY, FULL, TRANSFER};
    let me = crate::demo::DEMO_AGENT;
    for rights in [COPY, COPY | TRANSFER, 0] {
        let world = wearing(&[], Some(&shape_item(me, rights, 0, false)), Vec::new());
        for name in [None, Some("Copy of my shape")] {
            let mut session = edited_session();
            let outs = press_save(&mut session, &world, name).expect("the deformer's save, refused");
            assert!(outs.is_empty(), "{rights:#x} {name:?}: {outs:?}");
            assert!(!session.saver.busy());
            assert!(session.pending.is_none() && session.save_as.is_none());
            let (text, error) = session.status.clone().expect("a message");
            assert!(error, "{text}");
            assert_eq!(text, aurora_i18n::tr!("shape-deform-error-no-modify"));
        }
    }
    // values restored from the record (not edited now) change nothing
    let world = wearing(&[], Some(&shape_item(me, COPY, 0, false)), Vec::new());
    let mut session = Session::default();
    session.store.unlocked = true;
    session.store.enabled = true;
    session.store.values.insert(SHAPE, values(&[("arm_length", 30.0)]));
    session.open(SHAPE, || None);
    assert!(!session.dirty());
    let outs = press_save(&mut session, &world, None).expect("refused");
    assert!(outs.is_empty() && !session.saver.busy());
    // not worn, or another shape than the values': refused the same way
    let elsewhere = wearing(&[], None, vec![shape_item(me, FULL, 0, false)]);
    let mut session = edited_session();
    assert!(press_save(&mut session, &elsewhere, None).expect("refused").is_empty());
    let mut session = edited_session();
    let world = wearing(&[], Some(&shape_item(me, FULL, 0, false)), Vec::new());
    let other = session.begin_save(&world, Some(Uuid::from_u128(6)), None, 38);
    assert!(
        matches!(other, super::session::Begin::Handled(ref outs) if outs.is_empty()),
        "{other:?}"
    );
    // with modify: the same press starts the save (its first folder)
    for name in [None, Some("Copy of my shape")] {
        let mut session = edited_session();
        let outs = press_save(&mut session, &world, name).expect("the deformer's save");
        assert!(matches!(sent(&outs).first(), Some(NetCommand::EditInventory { .. })), "{outs:?}");
        assert!(session.saver.busy());
    }
}

/// The rights asked again when the fee is accepted: the shape's rights
/// lowered, the shape taken off or another shape put on while the dialog is
/// shown turn Upload into Cancel; the fee offer is released and nothing is
/// uploaded.
#[test]
fn a_change_while_the_fee_is_shown_uploads_nothing() {
    use super::session::FeeAnswer;
    use crate::world::inventory::actions::{COPY, FULL};
    let me = crate::demo::DEMO_AGENT;
    let link = Uuid::from_u128(0x702);
    let changes: [(&str, &dyn Fn(&mut crate::world::World)); 3] = [
        ("rights lowered", &|w| {
            w.inventory.items.get_mut(&SHAPE).expect("shape").owner_mask = COPY;
        }),
        ("taken off", &|w| {
            w.inventory.items.remove(&link);
        }),
        ("another shape put on", &|w| {
            let mut other = shape_item(me, FULL, 0, false);
            other.id = Uuid::from_u128(0x5B);
            w.inventory.items.get_mut(&link).expect("link").asset_id = other.id;
            w.inventory.items.insert(other.id, other);
        }),
    ];
    for (case, change) in changes {
        let mut world = wearing(&[], Some(&shape_item(me, FULL, 0, false)), Vec::new());
        let mut session = edited_session();
        let outs = press_save(&mut session, &world, None).expect("started");
        drive_to_fee(&mut session.saver, outs);
        change(&mut world);
        let (answer, outs) = session.answer_fee(&world, Some(SHAPE), FeeAnswer::Upload);
        assert_eq!(answer, FeeAnswer::Cancel, "{case}");
        assert!(!reaches_the_grid(&outs), "{case}: {outs:?}");
        assert!(sent(&outs).iter().any(|c| matches!(c, NetCommand::DiscardMeshQuote(_))), "{case}");
        assert!(!session.saver.busy(), "{case}");
        assert!(session.status.as_ref().is_some_and(|(_, error)| *error), "{case}");
    }
    // nothing changed: the upload goes
    let world = wearing(&[], Some(&shape_item(me, FULL, 0, false)), Vec::new());
    let mut session = edited_session();
    let outs = press_save(&mut session, &world, None).expect("started");
    drive_to_fee(&mut session.saver, outs);
    let (answer, outs) = session.answer_fee(&world, Some(SHAPE), FeeAnswer::Upload);
    assert_eq!(answer, FeeAnswer::Upload);
    assert!(sent(&outs).iter().any(|c| matches!(c, NetCommand::UploadMesh { .. })));
}
