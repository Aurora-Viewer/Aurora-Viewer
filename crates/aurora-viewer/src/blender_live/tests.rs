use super::*;
use glam::Mat4;
use std::{
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};

pub(super) fn triangle() -> serde_json::Value {
    let vertices: Vec<_> = [[0.0,0.0,0.0], [0.2,0.0,0.0], [0.0,0.2,0.0]].into_iter().map(|position| {
        serde_json::json!({"position":position,"normal":[0.0,0.0,1.0],"uv":[0.0,0.0],"joints":[0,0,0,0],"weights":[2.0,0.0,0.0,0.0]})
    }).collect();
    serde_json::json!({"protocol":1,"revision":1,"meshes":[{
        "name":"Test garment","joints":["mPelvis"],"inverse_bind":[Mat4::IDENTITY.to_cols_array()],
        "faces":[{"color":[0.3,0.2,0.8,1.0],"vertices":vertices,"indices":[0,1,2]}]
    }]})
}
/// The key of the test servers, sent after the magic by `greeting`.
const TEST_KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn greeting() -> Vec<u8> {
    [b"AURBLD2\n".as_slice(), TEST_KEY.as_bytes()].concat()
}

fn supported() -> HashSet<String> {
    HashSet::from(["mPelvis".into()])
}

#[test]
fn blender_live_window_stays_steady_at_reported_ui_scales() {
    // Fluent's language is process-wide. Run the French layout alone so other
    // tests keep their own language, including when the suite runs in parallel.
    const ALONE: &str = "AURORA_TEST_LIVEMESH_SCALE_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let path = concat!(module_path!(), "::blender_live_window_stays_steady_at_reported_ui_scales");
        let (_, name) = path.split_once("::").expect("test module path");
        let result = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--test-threads=1"])
            .env(ALONE, "1")
            .output()
            .expect("the isolated UI test starts");
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    for language in ["en", "fr"] {
        aurora_i18n::select(language, None);
        assert_eq!(aurora_i18n::language(), language);
        let header = aurora_i18n::tr!("blender-live-connection");
        let label = aurora_i18n::tr!("blender-live-clear");
        crate::ui::widgets::steady_tests::assert_window_steady_at_scales(
            "blender_live",
            &[egui::vec2(420.0, 760.0), egui::vec2(360.0, 380.0)],
            &[(0.94, 1.0), (0.947, 1.0), (0.953, 1.0)],
            || {
                // the Connection section is the Setup tab's
                let mut live = Live {
                    open: true,
                    tab: Tab::Setup,
                    ..Default::default()
                };
                live.receive(prepare(&triangle()).expect("one local mesh enables the Clear button"));
                live
            },
            |live, ctx, palette| {
                super::ui::show(live, ctx, palette, false);
            },
            |frames, live, case, window, _| {
                use crate::ui::widgets::elide_tests::Text;
                let id = egui::Id::unique("blender_live");
                let layer = egui::LayerId::new(egui::Order::Middle, id);
                let button = |ctx: &egui::Context, texts: &[Text], label: &str| -> Option<egui::WidgetRect> {
                    let text = texts.iter().find(|t| t.source == label)?;
                    ctx.viewport(|v| {
                        v.prev_pass
                            .widgets
                            .get_layer(layer)
                            .filter(|w| w.enabled && w.sense.senses_click() && w.rect.contains(text.rect.center()))
                            .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
                            .copied()
                    })
                };
                // (a full-width section header may lose a fraction of a point
                // to the body's clip at a fractional scale)
                let visible = |b: &egui::WidgetRect| window.contains_rect(b.rect) && b.interact_rect.expand(1.0).contains_rect(b.rect);
                let source = live.selected.expect("one mesh");
                let palette = crate::theme::Theme::default().palette();
                let mut draw = |ui: &mut egui::Ui| {
                    super::ui::show(live, ui.ctx(), &palette, false);
                };
                let mut texts = frames.run(vec![], &mut draw);
                // The Connection section first, then its Remove meshes button:
                // scroll the body under the pointer in small steps, stop on the
                // control, even if the panel below it is taller than the window.
                for target in [header, label] {
                    let before = button(&frames.ctx, &texts, target);
                    let mut after = before;
                    for step in 0..40 {
                        if after.as_ref().is_some_and(&visible) && (step > 0 || window.height() > 500.0) {
                            break;
                        }
                        let wheel = egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -18.0),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Wheel,
                            modifiers: Default::default(),
                        };
                        texts = frames.run(vec![egui::Event::PointerMoved(window.center()), wheel], &mut draw);
                        assert_eq!(
                            frames.ctx.memory(|m| m.area_rect(id)),
                            Some(window),
                            "{language}, {case}: scrolling moved the window"
                        );
                        after = button(&frames.ctx, &texts, target);
                    }
                    let after = after.unwrap_or_else(|| panic!("{language}, {case}: {target:?} is drawn after scrolling"));
                    assert!(
                        visible(&after),
                        "{language}, {case}: {target:?} {:?}, hit area {:?}, window {window:?}",
                        after.rect,
                        after.interact_rect
                    );
                    if let Some(before) = before
                        && !visible(&before)
                    {
                        assert!(
                            after.rect.top() < before.rect.top(),
                            "{language}, {case}: the wheel brings {target:?} into view"
                        );
                    }
                    let pos = after.rect.center();
                    for pressed in [true, false] {
                        texts = frames.run(
                            vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: Default::default(),
                                },
                            ],
                            &mut draw,
                        );
                    }
                    // the section unfolds over a few frames
                    for _ in 0..12 {
                        texts = frames.run(vec![], &mut draw);
                    }
                    assert_eq!(
                        frames.ctx.memory(|m| m.area_rect(id)),
                        Some(window),
                        "{language}, {case}: unfolding moved or resized the window"
                    );
                }
                assert_eq!(
                    live.state(source),
                    SourceState::Removed,
                    "{language}, {case}: clicking {label:?} removed the mesh"
                );
            },
        );
    }
}

pub(super) fn static_triangle() -> serde_json::Value {
    let mut value = triangle();
    value["meshes"][0]["joints"] = serde_json::json!([]);
    value["meshes"][0]["inverse_bind"] = serde_json::json!([]);
    for vertex in value["meshes"][0]["faces"][0]["vertices"].as_array_mut().expect("vertices") {
        vertex["weights"] = serde_json::json!([0, 0, 0, 0]);
    }
    value
}

#[test]
fn blender_live_object_warnings_are_bounded_and_never_refuse_the_snapshot() {
    use protocol::WarningKind;
    let id = Uuid::from_u128(7);
    let mut value = static_triangle();
    value["warnings"] = serde_json::json!([
        {"source_id": id, "name": "Textured", "kind": "textures", "reason": "Bake procedural shaders"},
        {"name": "Too large", "kind": "not-sent", "reason": format!("limit\n{}", "r".repeat(900))},
        {"name": "Later plug-in", "kind": "something-new", "reason": "skipped"},
        {"name": "  ", "kind": "textures", "reason": "no name: skipped"}
    ]);
    let prepared = prepare(&value).expect("a snapshot with warnings");
    assert_eq!(prepared.sources.len(), 1, "the meshes are untouched");
    assert_eq!(prepared.warnings.len(), 2, "unknown kinds and empty names are dropped");
    assert_eq!(prepared.warnings[0].source, Some(id));
    assert_eq!(prepared.warnings[0].kind, WarningKind::Textures);
    assert_eq!(prepared.warnings[1].source, None);
    assert_eq!(prepared.warnings[1].kind, WarningKind::NotSent);
    let reason = &prepared.warnings[1].reason;
    assert!(
        reason.starts_with("limit r") && !reason.contains('\n'),
        "control characters become spaces"
    );
    assert_eq!(reason.chars().count(), 512);
    // many warnings are cut, not refused
    value["warnings"] = serde_json::json!(vec![serde_json::json!({"name": "n", "kind": "not-sent", "reason": ""}); 200]);
    assert_eq!(prepare(&value).expect("many warnings").warnings.len(), protocol::MAX_WARNINGS);
    // an unknown field in a warning is a protocol error, like the rest of the snapshot
    value["warnings"] = serde_json::json!([{"name": "n", "kind": "textures", "reason": "", "extra": 1}]);
    assert!(prepare(&value).is_err());
    // a snapshot without warnings has none
    assert!(prepare(&static_triangle()).expect("plain").warnings.is_empty());
}

/// `lod-inputs`: a change to an object's lower levels alone changes the
/// digest the import window follows, never the geometry's (the preview and
/// its thumbnail stay); a malformed value is refused like the rest.
#[test]
fn blender_live_lod_inputs_change_only_what_the_import_window_follows() {
    let mut value = static_triangle();
    value["meshes"][0]["source_id"] = serde_json::json!(Uuid::from_u128(1));
    let plain = prepare(&value).expect("plain");
    value["meshes"][0]["lod_inputs"] = "0123456789abcdef".into();
    let first = prepare(&value).expect("inputs");
    value["meshes"][0]["lod_inputs"] = "0123456789abcdee".into();
    let second = prepare(&value).expect("other inputs");
    let followed = |prepared: &protocol::Prepared| crate::imports::Imports::streamed_of(prepared)[0].2;
    assert_eq!(followed(&plain), plain.sources[0].digest);
    assert_eq!(
        (first.sources[0].digest, second.sources[0].digest),
        (plain.sources[0].digest, plain.sources[0].digest),
        "the geometry's digest"
    );
    assert_ne!(followed(&first), followed(&plain));
    assert_ne!(followed(&first), followed(&second));
    for bad in ["0123", "0123456789abcdeg", "0123456789abcdef0"] {
        value["meshes"][0]["lod_inputs"] = bad.into();
        assert!(prepare(&value).is_err(), "{bad}");
    }
    let mut legacy = static_triangle();
    legacy["meshes"][0]["lod_inputs"] = "0123456789abcdef".into();
    assert!(prepare(&legacy).is_err(), "only with a source id");
}

#[test]
fn blender_live_static_sources_have_normalized_geometry_without_a_skin() {
    let mut value = static_triangle();
    let source = Uuid::new_v4();
    value["meshes"][0]["source_id"] = serde_json::json!(source);
    // More than eight surfaces must remain one editable source.
    value["meshes"][0]["faces"] = serde_json::Value::Array(vec![value["meshes"][0]["faces"][0].clone(); 9]);
    let prepared = prepare(&value).expect("static source");
    assert_eq!(prepared.meshes.len(), 2);
    assert_eq!(prepared.sources.len(), 1);
    assert!(!prepared.sources[0].rigged());
    assert!(prepared.sources[0].scene.models.iter().all(|model| model.skin.is_none()));
    assert!(
        prepared
            .meshes
            .iter()
            .all(|mesh| mesh.source == source && mesh.skin.is_none() && mesh.header.skin.is_none())
    );
    assert_eq!(prepared.meshes[0].size, prepared.meshes[1].size);
    let mut live = Live::default();
    live.receive(prepared);
    let placement = objects::Placement {
        parent: None,
        offset: glam::Vec3::ZERO,
        location: objects::Location::Detached,
        position: glam::Vec3::ZERO,
        rotation: glam::Quat::IDENTITY,
        scale: glam::Vec3::ONE,
        size: glam::Vec3::ONE,
        center: glam::Vec3::ZERO,
    };
    live.placements.insert(source, placement);
    assert!(live.visible_snapshot().expect("snapshot").meshes.is_empty());
    value["revision"] = 2.into();
    value["meshes"][0]["name"] = "Renamed object".into();
    live.receive(prepare(&value).expect("new revision"));
    assert_eq!(live.placements[&source].location, objects::Location::Detached);
    assert!(
        live.visible_snapshot().expect("snapshot").meshes.is_empty(),
        "updates never rez a derezzed source"
    );
    live.receive(prepare(&serde_json::json!({"protocol":1,"revision":3,"meshes":[]})).expect("paused source"));
    live.receive(prepare(&value).expect("resumed source"));
    assert_eq!(
        live.placements[&source].location,
        objects::Location::Detached,
        "pause/resume retains the local placement"
    );
}

#[test]
fn blender_live_static_sources_reject_accidental_skin_data() {
    for field in ["weights", "joints"] {
        let mut value = static_triangle();
        value["meshes"][0]["faces"][0]["vertices"][0][field] = serde_json::json!([1, 0, 0, 0]);
        assert!(prepare(&value).is_err());
    }
    let mut mixed = static_triangle();
    mixed["meshes"]
        .as_array_mut()
        .expect("meshes")
        .push(triangle()["meshes"][0].clone());
    let prepared = prepare(&mixed).expect("mixed scene");
    assert!(!prepared.sources[0].rigged());
    assert!(prepared.sources[1].rigged());
}
pub(super) fn prepare(value: &serde_json::Value) -> Result<protocol::Prepared, String> {
    protocol::prepare(&serde_json::to_vec(value).expect("JSON"), &supported())
}

fn compressed_snapshot(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(bytes).expect("compress snapshot");
    let mut payload = b"ZLIB".to_vec();
    payload.extend(encoder.finish().expect("compressed snapshot"));
    payload
}

fn packed_triangle() -> serde_json::Value {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut value = triangle();
    let face = &mut value["meshes"][0]["faces"][0];
    let mut bytes = Vec::new();
    for vertex in face["vertices"].as_array().expect("vertices") {
        for key in ["position", "normal", "uv"] {
            for number in vertex[key].as_array().expect("vector") {
                bytes.extend_from_slice(&(number.as_f64().expect("float") as f32).to_le_bytes());
            }
        }
        bytes.extend([0; 4]);
        for number in vertex["weights"].as_array().expect("weights") {
            bytes.extend_from_slice(&(number.as_f64().expect("float") as f32).to_le_bytes());
        }
    }
    let indices: Vec<_> = [0u32, 1, 2].into_iter().flat_map(u32::to_le_bytes).collect();
    face.as_object_mut().expect("surface").remove("vertices");
    face.as_object_mut().expect("surface").remove("indices");
    face["packed"] = serde_json::json!({"vertices": STANDARD.encode(bytes), "indices": STANDARD.encode(indices)});
    value
}

#[test]
fn blender_live_packed_geometry_matches_plain_and_compressed_meshes() {
    let plain = prepare(&triangle()).expect("plain");
    let value = packed_triangle();
    let packed = prepare(&value).expect("packed");
    let compressed =
        protocol::prepare(&compressed_snapshot(&serde_json::to_vec(&value).expect("JSON")), &supported()).expect("compressed packed");
    assert_eq!(plain.meshes[0].data, packed.meshes[0].data);
    assert_eq!(plain.meshes[0].data, compressed.meshes[0].data);
    assert_eq!(plain.triangles, packed.triangles);
}

#[test]
fn blender_live_packed_geometry_rejects_bad_base64_lengths_and_mixed_encodings() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    for case in 0..5 {
        let mut value = packed_triangle();
        let face = &mut value["meshes"][0]["faces"][0];
        match case {
            0 => face["packed"]["vertices"] = "!invalid!".into(),
            1 => face["packed"]["vertices"] = STANDARD.encode([0; 51]).into(),
            2 => face["packed"]["indices"] = STANDARD.encode([0; 3]).into(),
            3 => face["vertices"] = triangle()["meshes"][0]["faces"][0]["vertices"].clone(),
            _ => face["packed"]["indices"] = STANDARD.encode(99u32.to_le_bytes()).into(),
        }
        assert!(prepare(&value).is_err(), "packed geometry case {case}");
    }
}

#[test]
fn blender_live_compressed_snapshot_preserves_geometry_and_strict_validation() {
    let bytes = serde_json::to_vec(&triangle()).expect("snapshot");
    let plain = protocol::prepare(&bytes, &supported()).expect("plain snapshot");
    let packed = protocol::prepare(&compressed_snapshot(&bytes), &supported()).expect("compressed snapshot");
    assert_eq!(plain.revision, packed.revision);
    assert_eq!(plain.triangles, packed.triangles);
    assert_eq!(plain.meshes[0].data, packed.meshes[0].data);
    let mut invalid = triangle();
    invalid["meshes"][0]["faces"][0]["vertices"][0]["weights"] = serde_json::json!([0, 0, 0, 0]);
    assert!(protocol::prepare(&compressed_snapshot(&serde_json::to_vec(&invalid).expect("JSON")), &supported()).is_err());
}

#[test]
fn blender_live_compressed_snapshot_accepts_json_above_the_old_wire_limit() {
    let mut bytes = serde_json::to_vec(&triangle()).expect("snapshot");
    bytes.resize(protocol::MAX_BYTES + 1, b' ');
    assert!(protocol::prepare(&bytes, &supported()).is_err());
    let compressed = compressed_snapshot(&bytes);
    assert!(compressed.len() < protocol::MAX_BYTES);
    let result = protocol::prepare(&compressed, &supported()).expect("large decoded snapshot");
    assert_eq!(result.triangles, 1);
}

#[test]
fn blender_live_inflation_rejects_bombs_truncation_corruption_and_trailing_data() {
    let original = vec![b'x'; 1024 * 1024];
    let packed = compressed_snapshot(&original);
    assert_eq!(protocol::inflate(&packed[4..], original.len()).expect("bounded decode"), original);
    assert!(protocol::inflate(&packed[4..], 512).is_err());
    for removed in [1, 4, packed.len() - 4] {
        assert!(protocol::inflate(&packed[4..packed.len() - removed], original.len()).is_err());
    }
    let mut corrupt = packed.clone();
    *corrupt.last_mut().expect("checksum") ^= 0xff;
    assert!(protocol::inflate(&corrupt[4..], original.len()).is_err());
    let mut trailing = packed.clone();
    trailing.push(0);
    assert!(protocol::inflate(&trailing[4..], original.len()).is_err());
    trailing.extend_from_slice(&packed[4..]);
    assert!(protocol::inflate(&trailing[4..], original.len() * 2).is_err());
}

fn linked_objects() -> serde_json::Value {
    let mut value = static_triangle();
    let mut child = value["meshes"][0].clone();
    value["meshes"][0]["source_id"] = serde_json::json!(Uuid::from_u128(1));
    value["meshes"][0]["name"] = "Parent mesh".into();
    child["source_id"] = serde_json::json!(Uuid::from_u128(2));
    child["name"] = "Child mesh".into();
    child["link"] = serde_json::json!({"parent":Uuid::from_u128(1),"offset":[1.0,0.0,-1.0]});
    child["faces"] = serde_json::json!(vec![child["faces"][0].clone(); 9]);
    value["meshes"].as_array_mut().expect("meshes").insert(0, child);
    value
}

/// A removed root's prims each get a row of their own, none nested under
/// another; the root's row counts its prims as meshes, as its line does.
#[test]
fn blender_live_rows_keep_a_removed_roots_prims_apart() {
    let mut value = linked_objects();
    let mut second = value["meshes"][0].clone();
    second["source_id"] = serde_json::json!(Uuid::from_u128(4));
    second["name"] = "Second child".into();
    value["meshes"].as_array_mut().expect("meshes").insert(1, second);
    let mut live = Live::default();
    live.receive(prepare(&value).expect("snapshot"));
    let (root, first, other) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(4));
    let rows = super::ui::row_ids(&live);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, root);
    assert_eq!(rows[0].1.len(), 2, "both prims nested under their root");
    let prims = live.linkset_rows()[0].prims;
    assert_eq!(super::ui::second_figure(&live, root), Some(aurora_i18n::integer(prims as i64)));
    live.set_state(root, SourceState::Removed);
    let mut rows = super::ui::row_ids(&live);
    rows.sort();
    let mut expected = vec![(first, vec![]), (other, vec![])];
    expected.sort();
    assert_eq!(rows, expected, "each prim is a row of its own, nothing nested");
}

#[test]
fn blender_live_linked_sources_validate_parentage_and_install_roots_before_children() {
    let value = linked_objects();
    let snapshot = prepare(&value).expect("linked meshes");
    assert_eq!(snapshot.sources.len(), 2);
    assert_eq!(snapshot.meshes.len(), 3, "child batches remain one source");
    assert_eq!(snapshot.sources[0].id, Uuid::from_u128(1));
    assert_eq!(snapshot.sources[1].link.expect("child").parent, snapshot.sources[0].id);
    assert_eq!(snapshot.meshes[0].source, snapshot.sources[0].id);
    for parent in [Uuid::nil(), Uuid::from_u128(2), Uuid::from_u128(3)] {
        let mut bad = value.clone();
        bad["meshes"][0]["link"]["parent"] = serde_json::json!(parent);
        assert!(prepare(&bad).is_err());
    }
    let mut cycle = value.clone();
    cycle["meshes"][1]["link"] = serde_json::json!({"parent":Uuid::from_u128(2),"offset":[0,0,0]});
    assert!(prepare(&cycle).is_err());
    let mut excessive = value.clone();
    excessive["meshes"][0]["link"]["offset"] = serde_json::json!([0, 0, 65537]);
    assert!(prepare(&excessive).is_err());
    let mut rigged = value;
    rigged["meshes"][1] = triangle()["meshes"][0].clone();
    rigged["meshes"][1]["source_id"] = serde_json::json!(Uuid::from_u128(1));
    assert!(prepare(&rigged).is_err(), "rigged sources cannot be static roots");
}

#[test]
fn blender_live_objects_are_grouped_as_linksets_with_stable_native_prim_numbers() {
    let mut value = linked_objects();
    let mut separate = triangle()["meshes"][0].clone();
    separate["source_id"] = serde_json::json!(Uuid::from_u128(3));
    value["meshes"].as_array_mut().expect("meshes").insert(1, separate);
    let mut live = Live::default();
    live.receive(prepare(&value).expect("snapshot"));
    let rows = live.linkset_rows();
    assert_eq!(
        rows.iter().map(|r| r.source.id).collect::<Vec<_>>(),
        // Keep the original root order; children follow their own root.
        [Uuid::from_u128(3), Uuid::from_u128(1), Uuid::from_u128(2)]
    );
    assert_eq!(
        rows.iter().map(|r| (r.number, r.prims)).collect::<Vec<_>>(),
        [(0, 1), (1, 3), (2, 2)]
    );
}

#[test]
fn blender_live_linked_meshes_are_individually_editable_and_follow_the_root() {
    use crate::{
        build::{BuildSettings, BuildTool},
        scene::Scene,
        world::World,
    };
    use glam::{Quat, Vec3};
    let root = Uuid::from_u128(1);
    let child = Uuid::from_u128(2);
    let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    let avatar = world
        .objects
        .get(world.objects.index_of_uuid(&world.agent_id).expect("avatar"))
        .expect("avatar")
        .key;
    let mut live = Live::default();
    let mut value = linked_objects();
    let snapshot = prepare(&value).expect("snapshot");
    live.receive(snapshot.clone());
    live.prepare_placements(&snapshot, &world);
    assert_eq!(live.placements[&child].position, Vec3::new(1.0, 0.0, -1.0));
    let mut roots = HashMap::new();
    let mut parts = HashMap::<Uuid, usize>::new();
    for (i, mesh) in snapshot.meshes.iter().enumerate() {
        let part = parts.entry(mesh.source).or_default();
        let p = live.placements[&mesh.source];
        let mut object = crate::demo::hud::object(31, false);
        object.full_id = Uuid::from_u128(100 + i as u128);
        object.local_id = 1 + i as u32;
        object.state = 0;
        object.scale = p.size * p.scale;
        (object.position, object.rotation) = live.preview_transform(mesh.source, *part).expect("preview transform");
        object.update_flags |= crate::ui::context::flags::OBJECT_MOVE | crate::ui::context::flags::OBJECT_MODIFY;
        let id = object.full_id;
        let index = world
            .objects
            .upsert_preview(live.preview_parent(mesh.source, *part, false, avatar, &roots), object);
        if *part == 0 {
            roots.insert(mesh.source, world.objects.get(index).expect("object").key);
        }
        live.instances.insert((mesh.source, *part), id);
        *part += 1;
    }
    let ri = world.objects.index_of(&roots[&root]).expect("root");
    let ci = world.objects.index_of(&roots[&child]).expect("child");
    assert_eq!(crate::build::root_of(&world, ci), ri);
    assert_eq!(live.edit_target(child, false), live.root(root));
    assert_eq!(live.edit_target(child, true), live.root(child));
    assert_eq!(
        world.objects.children_of(&roots[&root]).len(),
        2,
        "every linked prim has the same single root"
    );
    assert!(
        world.objects.children_of(&roots[&child]).is_empty(),
        "linked prims are not nested linksets"
    );
    let batch = world.objects.index_of_uuid(&live.instances[&(child, 1)]).expect("child batch");
    assert_eq!(world.objects.get(batch).expect("batch").position, live.placements[&child].position);
    let mut build = BuildTool::default();
    let mut settings = BuildSettings::default();
    build.click_select(&mut world, &settings, Some(ci), false);
    assert_eq!(build.selection, [roots[&root]], "normal click selects the linked set root");
    settings.edit_linked = true;
    build.click_select(&mut world, &settings, Some(ci), false);
    assert_eq!(build.selection, [roots[&child]]);
    assert_eq!(build.selected_link_number(&world), Some(2));
    let now = std::time::Instant::now();
    let initial = Scene::object_transform(&world, ci, now, 0).expect("child transform").0;
    build.set_transform(&mut world, &settings, Some(initial + Vec3::Y), None, None, true);
    live.capture_placements(&mut world);
    assert!(live.placements[&child].position.abs_diff_eq(Vec3::new(1.0, 1.0, -1.0), 1e-5));
    assert_eq!(world.objects.get(batch).expect("batch").position, live.placements[&child].position);
    let root_placement = live.placements[&root];
    live.place_object(
        root,
        objects::Action::Transform {
            position: root_placement.position,
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            scale: Vec3::splat(2.0),
        },
        &world,
    );
    live.apply_transform(root, &mut world);
    let p = Scene::object_transform(&world, ci, now, 0).expect("rotated child").0;
    assert!(p.abs_diff_eq(root_placement.position + Vec3::new(-2.0, 2.0, -2.0), 1e-4));
    assert!(
        Scene::object_transform(&world, batch, now, 0)
            .expect("batch")
            .0
            .abs_diff_eq(p, 1e-4)
    );
    value["revision"] = 2.into();
    value["meshes"][0]["name"] = "Renamed child".into();
    let update = prepare(&value).expect("update");
    live.receive(update.clone());
    live.prepare_placements(&update, &world);
    assert!(live.placements[&child].position.abs_diff_eq(Vec3::new(2.0, 2.0, -2.0), 1e-5));
    live.place_object(child, objects::Action::Attach(31), &world);
    assert_eq!(live.placements[&root].location, objects::Location::Attachment(31));
    assert_eq!(live.preview_parent(root, 0, false, avatar, &roots), Some(avatar));
    assert_eq!(live.preview_parent(child, 0, false, avatar, &roots), Some(roots[&root]));
    live.place_object(child, objects::Action::Detach, &world);
    assert!(live.visible_snapshot().expect("snapshot").meshes.is_empty());
    live.receive(update.clone());
    assert!(
        live.visible_snapshot().expect("snapshot").meshes.is_empty(),
        "a revision cannot rez a detached family"
    );
    live.place_object(child, objects::Action::Rez, &world);
    assert_eq!(live.visible_snapshot().expect("snapshot").meshes.len(), 3);
    live.set_state(root, SourceState::Hidden);
    assert!(live.visible_snapshot().expect("snapshot").meshes.is_empty());
}

#[test]
fn blender_live_unparenting_preserves_world_placement_and_drop_supports_the_complete_family() {
    use glam::{Quat, Vec3};
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    let mut value = linked_objects();
    let mut snapshot = prepare(&value).expect("snapshot");
    // Unit cubes make the complete-family vertical bounds explicit.
    for mesh in &mut snapshot.meshes {
        mesh.size = Vec3::ONE;
    }
    let root = Uuid::from_u128(1);
    let child = Uuid::from_u128(2);
    let mut live = Live::default();
    live.receive(snapshot.clone());
    live.prepare_placements(&snapshot, &world);
    assert!((live.floor_offset(root) - 1.5).abs() < 1e-5);
    let p = live.placements[&root];
    live.place_object(
        root,
        objects::Action::Transform {
            position: p.position,
            rotation: Quat::from_rotation_z(0.5),
            scale: Vec3::splat(2.0),
        },
        &world,
    );
    assert!((live.floor_offset(root) - 3.0).abs() < 1e-5);
    let root_before = live.placements[&root];
    let child_before = live.placements[&child];
    value["meshes"][0].as_object_mut().expect("mesh").remove("link");
    let mut update = prepare(&value).expect("unparented");
    for mesh in &mut update.meshes {
        mesh.size = Vec3::ONE;
    }
    live.receive(update.clone());
    live.prepare_placements(&update, &world);
    let after = live.placements[&child];
    assert_eq!(after.parent, None);
    assert!(
        after
            .position
            .abs_diff_eq(root_before.position + root_before.rotation * child_before.position, 1e-5)
    );
    assert!(after.rotation.abs_diff_eq(root_before.rotation * child_before.rotation, 1e-5));
    assert_eq!(live.linked_root(child), child);
    // Re-link, detach the family, then unparent while it is absent. Metadata
    // updates must not revive either source, including hidden members.
    let linked = prepare(&linked_objects()).expect("relinked");
    live.receive(linked.clone());
    live.prepare_placements(&linked, &world);
    live.place_object(root, objects::Action::Detach, &world);
    live.receive(update.clone());
    live.prepare_placements(&update, &world);
    assert!(live.visible_snapshot().expect("snapshot").meshes.is_empty());
}

#[test]
fn blender_live_link_geometry_updates_keep_child_edits_and_compensate_root_center_changes() {
    use glam::Vec3;
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let root = Uuid::from_u128(1);
    let child = Uuid::from_u128(2);
    let mut snapshot = prepare(&linked_objects()).expect("snapshot");
    let mut live = Live::default();
    live.receive(snapshot.clone());
    live.prepare_placements(&snapshot, &world);
    live.placements.get_mut(&child).expect("child").position += Vec3::Y * 2.0;
    let before = live.placements[&root].position + live.placements[&child].position;
    snapshot
        .sources
        .iter_mut()
        .find(|s| s.id == child)
        .expect("source")
        .link
        .as_mut()
        .expect("link")
        .offset[1] += 1.0;
    for mesh in &mut snapshot.meshes {
        mesh.center += if mesh.source == root { Vec3::Z } else { Vec3::X };
    }
    live.receive(snapshot.clone());
    live.prepare_placements(&snapshot, &world);
    let after = live.placements[&root].position + live.placements[&child].position;
    assert!(after.abs_diff_eq(before + Vec3::X + Vec3::Y, 1e-5));
    live.prepare_placements(&snapshot, &world);
    assert_eq!(
        live.placements[&root].position + live.placements[&child].position,
        after,
        "no idle drift"
    );
}

#[test]
fn blender_live_round_trip_keeps_skin_and_materials() {
    let prepared = prepare(&triangle()).expect("valid mesh");
    assert_eq!(prepared.revision, 1);
    assert_eq!(prepared.triangles, 1);
    assert_eq!(prepared.meshes[0].skin.as_ref().expect("skin").joint_names, ["mPelvis"]);
    assert_eq!(prepared.meshes[0].colors, [[0.3, 0.2, 0.8, 1.0]]);
    let mesh = &prepared.meshes[0];
    let range = mesh.header.lods[3].expect("high LOD");
    let section = aurora_assets::mesh::section_bytes(&mesh.data, range).expect("section");
    let decoded = aurora_assets::decode_mesh_lod(section).expect("LOD");
    assert!(!decoded.is_empty());
}

#[test]
fn blender_live_embedded_pbr_keeps_factors_maps_transforms_and_content_identity() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut value = triangle();
    value["images"] = serde_json::json!([{"width":2,"height":1,"rgba":STANDARD.encode([255,0,0,255,0,255,0,128])}]);
    value["meshes"][0]["faces"][0]["material"] = serde_json::json!({
        "metallic":0.7,"roughness":0.2,"emissive":[0.1,0.2,0.3],"double_sided":true,
        "alpha_mode":"BLEND","textures":[0,null,null,0],
        "transforms":[[0.1,0.2,2.0,3.0,0.4],[0,0,1,1,0],[0,0,1,1,0],[0,0,1,1,0]]
    });
    let first = prepare(&value).expect("PBR snapshot");
    let second = prepare(&value).expect("repeated snapshot");
    assert_eq!(
        first.images[0].id, second.images[0].id,
        "unchanged pixels reuse the local texture slot"
    );
    assert!(first.images[0].has_alpha);
    let (_, material) = first.meshes[0].materials[0].as_ref().expect("PBR material");
    assert_eq!(material.base_color_factor, [0.3, 0.2, 0.8, 1.0]);
    assert_eq!(material.metallic_factor, 0.7);
    assert_eq!(material.roughness_factor, 0.2);
    assert_eq!(material.base_color_texture, Some(first.images[0].id));
    assert_eq!(material.emissive_texture, material.base_color_texture);
    assert_eq!(material.alpha_mode, aurora_assets::material::AlphaMode::Blend);
    assert_eq!(material.transforms[0].scale, [2.0, 3.0]);
    value["images"][0]["rgba"] = STANDARD.encode([0, 0, 255, 255, 255, 255, 0, 255]).into();
    assert_ne!(first.images[0].id, prepare(&value).expect("painted image").images[0].id);
}

#[test]
fn blender_live_rejects_invalid_materials_images_and_references() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut base = triangle();
    base["images"] = serde_json::json!([{"width":1,"height":1,"rgba":STANDARD.encode([255;4])}]);
    base["meshes"][0]["faces"][0]["material"] = serde_json::json!({
        "metallic":0.0,"roughness":0.5,"emissive":[0,0,0],"double_sided":true,"alpha_mode":"OPAQUE","textures":[0,null,null,null]
    });
    for case in 0..8 {
        let mut value = base.clone();
        match case {
            0 => value["images"][0]["width"] = 1025.into(),
            1 => value["images"][0]["rgba"] = "not base64!".into(),
            2 => value["images"][0]["height"] = 0.into(),
            3 => value["meshes"][0]["faces"][0]["material"]["textures"][0] = 1.into(),
            4 => value["meshes"][0]["faces"][0]["material"]["metallic"] = 2.into(),
            5 => value["meshes"][0]["faces"][0]["material"]["alpha_mode"] = "UNKNOWN".into(),
            6 => value["meshes"][0]["faces"][0]["material"]["emissive"][0] = (-1).into(),
            _ => value["images"] = serde_json::Value::Array(vec![value["images"][0].clone(); 17]),
        }
        assert!(prepare(&value).is_err(), "invalid appearance case {case}");
    }
}

#[test]
fn blender_live_rejects_bad_skin_geometry_and_protocol_without_replacing_good_state() {
    for change in 0..8 {
        let mut value = triangle();
        match change {
            0 => value["protocol"] = 2.into(),
            1 => value["meshes"][0]["joints"][0] = "unknown".into(),
            2 => value["meshes"][0]["faces"][0]["indices"][2] = 99.into(),
            3 => value["meshes"][0]["faces"][0]["vertices"][0]["weights"] = serde_json::json!([0, 0, 0, 0]),
            4 => value["meshes"][0]["faces"][0]["vertices"][0]["joints"][0] = 2.into(),
            5 => value["meshes"][0]["inverse_bind"][0] = serde_json::to_value([0.0; 16]).expect("matrix"),
            6 => value["meshes"][0]["faces"][0]["vertices"][0]["weights"] = serde_json::json!([2, -1, 0, 0]),
            _ => value["meshes"][0]["faces"][0]["color"][0] = (-1).into(),
        }
        assert!(prepare(&value).is_err(), "invalid case {change}");
    }
    assert!(protocol::prepare(b"{}", &supported()).is_err());
    let empty = prepare(&serde_json::json!({"protocol":1,"revision":2,"meshes":[]})).expect("clear snapshot");
    assert!(empty.meshes.is_empty());
}

#[test]
fn blender_live_splits_many_materials_without_discarding_triangles() {
    let mut value = triangle();
    let face = value["meshes"][0]["faces"][0].clone();
    value["meshes"][0]["faces"] = serde_json::Value::Array(vec![face; 9]);
    let prepared = prepare(&value).expect("nine surfaces");
    assert_eq!(prepared.meshes.len(), 2);
    assert_eq!(prepared.triangles, 9);
    assert_eq!(prepared.sources.len(), 1, "one source object, regardless of draw batches");
    let scene = &prepared.sources[0].scene;
    assert_eq!(scene.models.len(), 2);
    assert_eq!(scene.instances.len(), 2);
    assert_eq!(scene.models[1].submodel, 1);
    assert_eq!(scene.models[0].center, scene.models[1].center);
    assert_eq!(scene.models[0].size, scene.models[1].size);
    assert!(prepared.meshes.iter().all(|m| m.source == prepared.sources[0].id));
}

#[test]
fn blender_live_visibility_and_removal_survive_updates_reordering_and_renaming() {
    let mut value = triangle();
    let mut other = value["meshes"][0].clone();
    value["meshes"][0]["source_id"] = Uuid::from_u128(1).to_string().into();
    other["source_id"] = Uuid::from_u128(2).to_string().into();
    value["meshes"].as_array_mut().expect("meshes").push(other);
    let mut live = Live::default();
    live.receive(prepare(&value).expect("two sources"));
    live.set_state(Uuid::from_u128(1), SourceState::Hidden);
    live.set_state(Uuid::from_u128(2), SourceState::Removed);
    assert!(live.visible_snapshot().expect("snapshot").meshes.is_empty());
    value["revision"] = 2.into();
    value["meshes"][0]["name"] = "Renamed garment".into();
    value["meshes"].as_array_mut().expect("meshes").reverse();
    live.receive(prepare(&value).expect("updated sources"));
    assert_eq!(live.state(Uuid::from_u128(1)), SourceState::Hidden);
    assert_eq!(live.state(Uuid::from_u128(2)), SourceState::Removed);
    live.set_state(Uuid::from_u128(1), SourceState::Visible);
    let visible = live.visible_snapshot().expect("visible object");
    assert_eq!(visible.sources.len(), 1);
    assert_eq!(visible.sources[0].name, "Renamed garment");
    assert_eq!(visible.meshes.len(), 1);
    assert_eq!(visible.triangles, 1);
    live.set_state(Uuid::from_u128(2), SourceState::Visible);
    assert_eq!(live.visible_snapshot().expect("restored").sources.len(), 2);
    value["meshes"] = serde_json::json!([]);
    live.receive(prepare(&value).expect("empty source list"));
    assert!(live.states.is_empty(), "departed sources do not accumulate in memory");
}

#[test]
fn blender_live_legacy_identity_survives_reordering_and_rejects_duplicate_explicit_ids() {
    let mut value = triangle();
    let mut other = value["meshes"][0].clone();
    other["name"] = "Other garment".into();
    value["meshes"].as_array_mut().expect("meshes").push(other);
    let first = prepare(&value).expect("legacy");
    value["meshes"].as_array_mut().expect("meshes").reverse();
    let reordered = prepare(&value).expect("reordered legacy");
    assert_eq!(first.sources[0].id, reordered.sources[1].id);
    assert_eq!(first.sources[1].id, reordered.sources[0].id);
    for mesh in value["meshes"].as_array_mut().expect("meshes") {
        mesh["source_id"] = Uuid::from_u128(1).to_string().into();
    }
    assert!(prepare(&value).is_err());
    value["meshes"] = serde_json::json!([value["meshes"][0]]);
    value["meshes"][0]["source_id"] = Uuid::nil().to_string().into();
    assert!(prepare(&value).is_err());
}

#[test]
fn blender_live_cards_tabs_and_import_follow_the_selection() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
    let palette = theme.palette();
    let mut live = Live {
        open: true,
        ..Default::default()
    };
    let mut value = triangle();
    let mut other = value["meshes"][0].clone();
    other["name"] = "Other garment".into();
    value["meshes"].as_array_mut().expect("meshes").push(other);
    live.receive(prepare(&value).expect("sources"));
    let sources: Vec<_> = live.snapshot.as_ref().expect("snapshot").sources.iter().map(|s| s.id).collect();
    let mut time = 0.0;
    let mut frame = |live: &mut Live, can_upload, events| {
        time += 1.0 / 60.0;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100.0, 900.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                super::ui::show(live, ui.ctx(), &palette, can_upload);
            },
        );
        out.textures_delta.clear();
        out
    };
    let positions = |out: &egui::FullOutput, label: &str| {
        out.shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(text) = &s.shape
                    && text.galley.text() == label
                {
                    Some(text.pos + text.galley.size() * 0.5)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    for _ in 0..6 {
        frame(&mut live, true, vec![]);
    }
    let out = frame(&mut live, true, vec![]);
    assert!(!live.installer_scan, "opening LiveMesh must wait for an explicit Blender search");
    assert!(!live.installer.scanned && !live.installer.busy);
    assert_eq!(live.tab, Tab::Objects);
    assert!(
        positions(&out, aurora_i18n::tr!("blender-live-detect")).is_empty(),
        "installation controls belong to Plugins"
    );
    assert!(positions(&out, aurora_i18n::tr!("common-remove")).is_empty());
    for name in ["Test garment", "Other garment"] {
        assert_eq!(positions(&out, name).len(), 1, "one card per object");
    }
    /// A click at `at`, then the frames a section takes to unfold.
    fn press(
        frame: &mut impl FnMut(&mut Live, bool, Vec<egui::Event>) -> egui::FullOutput,
        live: &mut Live,
        can_upload: bool,
        at: egui::Pos2,
    ) -> egui::FullOutput {
        for pressed in [true, false] {
            frame(
                live,
                can_upload,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        for _ in 0..12 {
            frame(live, can_upload, vec![]);
        }
        frame(live, can_upload, vec![])
    }
    // the View sheet holds Hide all, then Show all
    let view = positions(&out, aurora_i18n::tr!("livemesh-view"))[0];
    let out = press(&mut frame, &mut live, true, view);
    assert!(live.view.sheet, "View opens its sheet");
    let hide = positions(&out, aurora_i18n::tr!("blender-live-hide-all"))[0];
    let out = press(&mut frame, &mut live, true, hide);
    assert!(sources.iter().all(|id| live.state(*id) == SourceState::Hidden));
    let show = positions(&out, aurora_i18n::tr!("blender-live-show-all"))[0];
    press(&mut frame, &mut live, true, show);
    assert!(sources.iter().all(|id| live.state(*id) == SourceState::Visible));
    // the search keeps the rows whose name it holds
    live.view.query = "other".into();
    let out = frame(&mut live, true, vec![]);
    assert!(positions(&out, "Test garment").is_empty());
    assert_eq!(positions(&out, "Other garment").len(), 1);
    live.view.query.clear();
    // sorted by name, whatever order the plug-in sent them in
    let out = frame(&mut live, true, vec![]);
    assert!(
        positions(&out, "Other garment")[0].y < positions(&out, "Test garment")[0].y,
        "the list is sorted by name"
    );
    // both are rigged: Static shows none, and says so; Rigged shows both
    live.view.show = super::ui::Show::Static;
    let out = frame(&mut live, true, vec![]);
    assert!(positions(&out, "Test garment").is_empty() && positions(&out, "Other garment").is_empty());
    // (the search is empty: the filter is named, and the View button stays
    // outlined once its sheet closes)
    assert_eq!(positions(&out, aurora_i18n::tr!("livemesh-no-match-filter")).len(), 1);
    assert!(positions(&out, aurora_i18n::tr!("livemesh-no-match")).is_empty());
    live.view.show = super::ui::Show::Rigged;
    let out = frame(&mut live, true, vec![]);
    assert_eq!(positions(&out, "Test garment").len(), 1);
    live.view.show = super::ui::Show::All;
    live.view.sheet = false;
    let out = frame(&mut live, true, vec![]);
    assert!(
        positions(&out, aurora_i18n::tr!("blender-live-upload")).is_empty(),
        "Import is in the opened row, not on the list"
    );
    // a row's name opens it in place and selects its object; a second click
    // closes it
    let other = positions(&out, "Other garment")[0];
    let out = press(&mut frame, &mut live, false, other);
    assert_eq!(live.selected, Some(sources[1]));
    assert_eq!(live.quick_look, Some(sources[1]), "the row opens in place");
    // a busy importer refuses; then Import takes the opened row's object
    // (the row scrolls into view as it opens: each click where the last
    // frame drew the button)
    let import = positions(&out, aurora_i18n::tr!("blender-live-upload"))[0];
    press(&mut frame, &mut live, false, import);
    assert!(live.upload_requested.is_none(), "busy importer cannot receive another draft");
    // (egui hits what the previous frame drew: an enabled button first)
    frame(&mut live, true, vec![]);
    let out = frame(&mut live, true, vec![]);
    let import = positions(&out, aurora_i18n::tr!("blender-live-upload"))[0];
    let out = press(&mut frame, &mut live, true, import);
    assert_eq!(live.upload_requested.take(), Some(sources[1]), "Import takes the opened object");
    let other = positions(&out, "Other garment")[0];
    let out = press(&mut frame, &mut live, true, other);
    assert_eq!(live.quick_look, None, "a second click closes the row");
    let setup_tab = positions(&out, aurora_i18n::tr!("livemesh-tab-setup"))[0];
    let out = press(&mut frame, &mut live, true, setup_tab);
    assert_eq!(live.tab, Tab::Setup);
    assert!(!live.installer_scan, "opening Setup must not run discovery");
    assert!(
        positions(&out, aurora_i18n::tr!("blender-live-port")).is_empty(),
        "Connection is folded"
    );
    // Remove meshes sits in the folded Connection section
    let connection = positions(&out, aurora_i18n::tr!("blender-live-connection"))[0];
    let out = press(&mut frame, &mut live, true, connection);
    assert!(!positions(&out, aurora_i18n::tr!("blender-live-port")).is_empty());
    let clear = positions(&out, aurora_i18n::tr!("blender-live-clear"))[0];
    let out = press(&mut frame, &mut live, true, clear);
    assert!(sources.iter().all(|id| live.state(*id) == SourceState::Removed));
    assert!(positions(&out, aurora_i18n::tr!("blender-live-restore")).is_empty());
    // back on Objects: the preview is empty, not waiting for the plug-in
    live.tab = Tab::Objects;
    let out = frame(&mut live, true, vec![]);
    assert!(positions(&out, "Test garment").is_empty());
    assert_eq!(positions(&out, aurora_i18n::tr!("blender-live-empty")).len(), 1);
    assert!(positions(&out, aurora_i18n::tr!("livemesh-empty-waiting")).is_empty());
    live.tab = Tab::Setup;
    for id in &sources {
        live.set_state(*id, SourceState::Visible);
    }
    let out = frame(&mut live, true, vec![]);
    let manual = positions(&out, aurora_i18n::tr!("blender-live-manual-install"))[0];
    let out = press(&mut frame, &mut live, true, manual);
    assert!(!positions(&out, aurora_i18n::tr!("blender-live-package-extension")).is_empty());
    let search = positions(&out, aurora_i18n::tr!("blender-live-detect"))[0];
    press(&mut frame, &mut live, true, search);
    assert!(
        std::mem::take(&mut live.installer_scan),
        "the search button requests Blender discovery"
    );
    live.open = false;
    frame(&mut live, true, vec![]);
    live.open = true;
    frame(&mut live, true, vec![]);
    assert!(!live.installer_scan, "reopening LiveMesh must not repeat discovery");
    assert_eq!(live.tab, Tab::Setup, "reopening retains the active tab");
    let out = frame(&mut live, true, vec![]);
    let choose = positions(&out, aurora_i18n::tr!("livemesh-install-in-blender"))[0];
    press(&mut frame, &mut live, true, choose);
    assert!(live.installer_choose, "the picker requests installation in the selected Blender");
    assert!(!live.installer_scan, "choosing one Blender must not request global discovery");
    live.installer.demo("installer-done");
    for index in 0..6 {
        let mut entry = live.installer.installations[0].clone();
        entry.executable = format!("Blender-{index}/blender.exe").into();
        live.installer.installations.push(entry);
    }
    let out = frame(&mut live, true, vec![]);
    let message = aurora_i18n::tr!("blender-live-install-success", version = "5.2.1");
    let success = positions(&out, &message)[0];
    let first_installation = positions(&out, "Blender 5.2.1")[0];
    assert!(
        success.y < first_installation.y,
        "completion must stay above a long installation list"
    );
    // (the summary's count of objects says "Objects" too, above the tab)
    let objects_tab = *positions(&out, aurora_i18n::tr!("blender-live-objects"))
        .iter()
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .expect("the Objects tab");
    press(&mut frame, &mut live, true, objects_tab);
    assert_eq!(live.tab, Tab::Objects);
    // (Remove meshes cleared the selection) hiding another object keeps it
    live.selected = Some(sources[1]);
    live.set_state(sources[0], SourceState::Hidden);
    assert_eq!(live.selected, Some(sources[1]));
    assert_eq!(live.state(sources[1]), SourceState::Visible);
    assert!(live.installer.success.is_some(), "changing tabs preserves installer results");
    assert!(
        ctx.style_of(egui::Theme::Dark).override_font_id.is_none(),
        "LiveMesh typography must not affect other windows"
    );
}

#[test]
fn blender_live_static_controls_request_derez_rez_and_hud_attachment_for_the_selected_source() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
    let palette = theme.palette();
    let mut live = Live {
        open: true,
        ..Default::default()
    };
    live.receive(prepare(&static_triangle()).expect("source"));
    let source = live.selected.expect("selected");
    live.placements.insert(
        source,
        objects::Placement {
            parent: None,
            offset: glam::Vec3::ZERO,
            location: objects::Location::World,
            position: glam::Vec3::ZERO,
            rotation: glam::Quat::IDENTITY,
            scale: glam::Vec3::ONE,
            size: glam::Vec3::ONE,
            center: glam::Vec3::ZERO,
        },
    );
    live.instances.insert((source, 0), Uuid::new_v4());
    live.attach_choices = vec![(6, false, "Right hand".into()), (31, true, "HUD center".into())];
    // the row opened in place holds where it is
    live.open_quick_look(source);
    let mut time = 0.0;
    let mut frame = |live: &mut Live, events| {
        time += 1.0 / 60.0;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1200.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                super::ui::show(live, ui.ctx(), &palette, true);
            },
        );
        out.textures_delta.clear();
        out
    };
    let position = |out: &egui::FullOutput, label: &str| {
        out.shapes
            .iter()
            .find_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.text() == label
                {
                    Some(text.pos + text.galley.size() * 0.5)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("missing control {label}"))
    };
    let click = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    for _ in 0..6 {
        frame(&mut live, vec![]);
    }
    let out = frame(&mut live, vec![]);
    let at = position(&out, aurora_i18n::tr!("blender-object-derez"));
    frame(&mut live, click(at, true));
    frame(&mut live, click(at, false));
    assert!(matches!(live.object_action.take(), Some((id, objects::Action::Derez)) if id == source));
    live.placements.get_mut(&source).expect("placement").location = objects::Location::Detached;
    let out = frame(&mut live, vec![]);
    let at = position(&out, aurora_i18n::tr!("blender-object-rez"));
    frame(&mut live, click(at, true));
    frame(&mut live, click(at, false));
    assert!(matches!(live.object_action.take(), Some((id, objects::Action::Rez)) if id == source));
    let out = frame(&mut live, vec![]);
    let at = position(&out, aurora_i18n::tr!("common-attach-to-hud"));
    frame(&mut live, click(at, true));
    frame(&mut live, click(at, false));
    let out = frame(&mut live, vec![]);
    let at = position(&out, "HUD center");
    frame(&mut live, click(at, true));
    frame(&mut live, click(at, false));
    assert!(matches!(live.object_action.take(), Some((id, objects::Action::Attach(31))) if id == source));
}

#[test]
fn blender_live_cards_show_blenders_warnings_and_list_what_it_could_not_send() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
    let palette = theme.palette();
    let lib = crate::scene::avatar::AvatarLibrary::load();
    let mut live = Live {
        open: true,
        ..Default::default()
    };
    live.receive(super::demo::warnings_fixture(&lib.rig).expect("fixture"));
    // the warned object's row, opened, says why
    let warned = live
        .snapshot
        .as_ref()
        .and_then(|s| s.warnings.iter().find(|w| w.kind == protocol::WarningKind::Textures))
        .and_then(|w| w.source)
        .expect("a textures warning");
    live.open_quick_look(warned);
    // tall enough for the opened row and the cards under it: egui paints
    // only what the list shows
    crate::ui::widgets::size_floater(&ctx, "blender_live", egui::vec2(420.0, 1150.0));
    let texts = |live: &mut Live| -> Vec<String> {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1200.0))),
                ..Default::default()
            },
            |ui| {
                super::ui::show(live, ui.ctx(), &palette, true);
            },
        );
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    };
    for _ in 0..3 {
        texts(&mut live);
    }
    let shown = texts(&mut live);
    let textures = aurora_i18n::tr!("blender-live-warning-textures");
    let not_sent = aurora_i18n::tr!("blender-live-warning-not-sent");
    assert!(
        shown
            .iter()
            .any(|t| t.starts_with(textures) && t.ends_with("Bake procedural shaders to UV image textures for live materials")),
        "the textured object's opened row says why: {shown:?}"
    );
    for name in ["Sculpted rock", "Hair cards"] {
        assert!(shown.iter().any(|t| t == name), "{name} has its own card");
    }
    assert_eq!(shown.iter().filter(|t| t.starts_with(not_sent)).count(), 2);
    // the next revision without warnings clears them
    live.receive(prepare(&static_triangle()).expect("plain"));
    let shown = texts(&mut live);
    assert!(
        !shown
            .iter()
            .any(|t| t.starts_with(textures) || t.starts_with(not_sent) || t == "Hair cards")
    );
}

#[test]
fn blender_live_undo_toast_shows_over_the_world_while_the_window_is_closed() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
    let palette = theme.palette();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut live = Live::default();
    let snapshot = prepare(&static_triangle()).expect("source");
    live.receive(snapshot.clone());
    live.prepare_placements(&snapshot, &world);
    let source = live.selected.expect("selected");
    live.place_object(source, objects::Action::Rez, &world);
    // the world's menu derezzes it while the window is closed
    live.place_object(source, objects::Action::Derez, &world);
    assert!(live.undo.is_some());
    let mut time = 0.0;
    let mut frame = |live: &mut Live, events| {
        time += 1.0 / 60.0;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1000.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                super::ui::show(live, ui.ctx(), &palette, true);
            },
        );
        out.textures_delta.clear();
        out
    };
    let undo = aurora_i18n::tr!("blender-live-undo");
    let positions = |out: &egui::FullOutput| -> Vec<egui::Pos2> {
        out.shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == undo => Some(text.pos + text.galley.size() * 0.5),
                _ => None,
            })
            .collect()
    };
    for _ in 0..4 {
        frame(&mut live, vec![]);
    }
    let out = frame(&mut live, vec![]);
    let shown = positions(&out);
    assert_eq!(shown.len(), 1, "one toast, over the world");
    assert!(shown[0].y > 800.0, "above the toolbar, at the bottom of the window");
    let at = shown[0];
    let click = |pressed| {
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    frame(&mut live, click(true));
    frame(&mut live, click(false));
    assert!(live.undo_requested, "its Undo works like the window's");
    live.undo_requested = false;
    // open, the toast is the window's only
    live.open = true;
    for _ in 0..4 {
        frame(&mut live, vec![]);
    }
    let out = frame(&mut live, vec![]);
    let shown = positions(&out);
    assert_eq!(shown.len(), 1, "no second toast over the world");
    assert!(shown[0].y < 800.0, "in the window");
}

#[test]
fn blender_live_attachment_namespace_survives_rekey_without_colliding_with_simulator_objects() {
    use crate::world::objects::{ObjectStore, PREVIEW_REGION};
    let mut store = ObjectStore::default();
    let mut avatar = crate::demo::action_avatar(false);
    let avatar_id = avatar.full_id;
    let avatar_index = store.upsert(0, avatar.clone());
    let parent = store.get(avatar_index).expect("avatar").key;
    let mut preview = avatar.clone();
    preview.local_id = 1;
    preview.full_id = Uuid::new_v4();
    preview.pcode = aurora_prim::params::LL_PCODE_VOLUME;
    let preview_id = preview.full_id;
    let preview_index = store.insert_preview_attachment(parent, preview.clone());
    assert_eq!(store.get(preview_index).expect("preview").key.region, PREVIEW_REGION);
    assert_eq!(store.parent_of(store.get(preview_index).expect("preview")), Some(avatar_index));
    preview.full_id = Uuid::new_v4();
    preview.parent_id = 0;
    let server_index = store.upsert(0, preview);
    assert_ne!(server_index, preview_index);
    avatar.local_id = 900;
    store.upsert(256, avatar);
    let parent = store.get(avatar_index).expect("moved avatar");
    assert_eq!(parent.full_id, avatar_id);
    assert_eq!(store.get(preview_index).expect("preview").parent_key(), Some(parent.key));
    store.remove_idx(avatar_index);
    assert!(store.index_of_uuid(&preview_id).is_none());
    assert!(store.get(server_index).is_some());
}

#[test]
fn blender_live_transport_handshake_errors_reconnect_and_latest_slot() {
    let ctx = egui::Context::default();
    let probe = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("free port");
    let port = probe.local_addr().expect("address").port();
    let (shared, thread) =
        transport::start_listener(probe, TEST_KEY.to_owned(), supported(), Default::default(), ctx, None).expect("start");
    let owner = Server {
        shared: shared.clone(),
        thread: Some(thread),
        _token: None,
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    stream.write_all(&greeting()).expect("magic");
    let mut reader = BufReader::new(stream.try_clone().expect("reader"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("hello");
    assert!(line.contains("mPelvis"));
    assert!(line.contains("pbr-materials"));
    assert!(line.contains("compressed-snapshots"));
    assert!(line.contains("packed-geometry"));
    assert!(line.contains("max_decoded_bytes"));
    for revision in 1..=3 {
        let mut value = if revision == 3 { packed_triangle() } else { triangle() };
        value["revision"] = revision.into();
        let mut bytes = serde_json::to_vec(&value).expect("snapshot");
        if revision == 2 {
            bytes = compressed_snapshot(&bytes);
        }
        stream.write_all(&(bytes.len() as u32).to_le_bytes()).expect("length");
        stream.write_all(&bytes).expect("data");
        line.clear();
        reader.read_line(&mut line).expect("ack");
        assert!(line.contains("\"ok\":true"));
    }
    assert_eq!(shared.latest.lock().as_ref().expect("latest").revision, 3);
    stream.write_all(&2u32.to_le_bytes()).expect("bad length");
    stream.write_all(b"{}").expect("bad data");
    line.clear();
    reader.read_line(&mut line).expect("rejection");
    assert!(line.contains("\"ok\":false"));
    assert_eq!(shared.latest.lock().as_ref().expect("unchanged").revision, 3);
    drop(owner);
}

/// While the GPU device is replaced the add-on is asked to send again, and the
/// same revision is taken once the new device is there (without a GPU here:
/// the images are not staged).
#[test]
fn blender_live_transport_asks_again_while_the_gpu_device_is_replaced() {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("port");
    let port = listener.local_addr().expect("address").port();
    let (shared, thread) = transport::start_listener(
        listener,
        TEST_KEY.to_owned(),
        supported(),
        Default::default(),
        egui::Context::default(),
        None,
    )
    .expect("server");
    let mut live = Live {
        server: Some(Server {
            shared: shared.clone(),
            thread: Some(thread),
            _token: None,
        }),
        ..Default::default()
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    stream.write_all(&greeting()).expect("magic");
    let mut reader = BufReader::new(stream.try_clone().expect("reader"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("hello");
    let mut send = |revision: u64| -> serde_json::Value {
        let mut value = triangle();
        value["revision"] = revision.into();
        let bytes = serde_json::to_vec(&value).expect("snapshot");
        stream.write_all(&(bytes.len() as u32).to_le_bytes()).expect("length");
        stream.write_all(&bytes).expect("data");
        line.clear();
        reader.read_line(&mut line).expect("reply");
        serde_json::from_str(&line).expect("JSON reply")
    };
    assert_eq!(send(1)["ok"], true);
    live.forget_gpu();
    let refused = send(2);
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["retry"], true);
    assert_eq!(shared.latest.lock().as_ref().expect("kept").revision, 1);
    live.gpu_reset(None);
    assert_eq!(send(2)["ok"], true);
    assert_eq!(live.take_latest().expect("latest").revision, 2);
}

/// The listener thread shares the GPU's staging memory: the viewer's exit
/// waits for it, an add-on connected or not, and whatever the thread held is
/// released when the wait is over.
#[test]
fn blender_live_exit_waits_for_the_listener_thread() {
    for connected in [false, true] {
        // running, stopped by hand, or stopped by the end of the session (a
        // quit on the grid: `App::back_to_login`)
        for before in ["running", "stopped", "logged out"] {
            let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("port");
            let port = listener.local_addr().expect("address").port();
            let (shared, thread) = transport::start_listener(
                listener,
                TEST_KEY.to_owned(),
                supported(),
                Default::default(),
                egui::Context::default(),
                None,
            )
            .expect("server");
            let mut live = Live {
                server: Some(Server {
                    shared: shared.clone(),
                    thread: Some(thread),
                    _token: None,
                }),
                ..Default::default()
            };
            // an add-on that stays silent: the thread waits for its next message
            let _stream = connected.then(|| {
                let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
                stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
                stream.write_all(&greeting()).expect("magic");
                let mut line = String::new();
                BufReader::new(stream.try_clone().expect("reader"))
                    .read_line(&mut line)
                    .expect("hello");
                stream
            });
            if before != "running" {
                live.stop();
                assert!(!live.running());
            }
            if before == "logged out" {
                live.reset();
                let ended = Arc::strong_count(&shared) == 1;
                assert!(ended || !live.closing.is_empty(), "the thread is still waited for");
            }
            assert!(
                live.close_for_exit(Duration::from_secs(10)),
                "connected: {connected}, before: {before}"
            );
            assert!(!live.running());
            assert_eq!(Arc::strong_count(&shared), 1, "the thread let go of what it held");
            assert!(live.close_for_exit(Duration::ZERO), "nothing left to wait for");
        }
    }
}

/// Stopped while the add-on does not read a large reply: the listener ends
/// at once, and its port is free for the next start.
#[test]
fn stopping_ends_a_reply_the_addon_does_not_read() {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("port");
    let port = listener.local_addr().expect("address").port();
    let (shared, thread) = transport::start_listener(
        listener,
        TEST_KEY.to_owned(),
        supported(),
        Default::default(),
        egui::Context::default(),
        None,
    )
    .expect("server");
    let mut live = Live {
        server: Some(Server {
            shared: shared.clone(),
            thread: Some(thread),
            _token: None,
        }),
        ..Default::default()
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    stream.write_all(&greeting()).expect("magic");
    let mut line = String::new();
    BufReader::new(stream.try_clone().expect("reader"))
        .read_line(&mut line)
        .expect("hello");
    // (the hello is here before the connection's state is set back)
    let greeted = std::time::Instant::now();
    while !shared.status.lock().connected {
        assert!(greeted.elapsed() < Duration::from_secs(5), "connected");
        std::thread::sleep(Duration::from_millis(1));
    }
    shared.status.lock().shape_capable = true;
    *shared.shape.lock() = Some(shape::Outgoing {
        id: Uuid::from_u128(1),
        data: Arc::new(serde_json::json!({ "points": "0".repeat(64 << 20) })),
    });
    stream.write_all(&0u32.to_le_bytes()).expect("heartbeat");
    let asked = std::time::Instant::now();
    while shared.shape.lock().is_some() {
        assert!(asked.elapsed() < Duration::from_secs(5), "the reply is taken");
        std::thread::sleep(Duration::from_millis(5));
    }
    // the start of the points is here: they are being written, and they are
    // far larger than what the two sockets hold, so the reply cannot end
    let mut start = [0; 4096];
    while stream.peek(&mut start).expect("the reply starts") < start.len() {
        assert!(asked.elapsed() < Duration::from_secs(5), "the points are on their way");
        std::thread::sleep(Duration::from_millis(5));
    }
    live.stop();
    // (the reply alone would still wait for the add-on: `REPLY_IDLE`)
    assert!(live.close_for_exit(Duration::from_secs(1)));
    // (another end, that limit's included, would have left its error)
    assert!(shared.status.lock().error.is_none(), "ended by the stop");
}

/// A listener that does not end (a large snapshot, a blocked reply) holds
/// the exit for the time given only.
#[test]
fn blender_live_exit_wait_is_bounded() {
    let (release, held) = std::sync::mpsc::channel::<()>();
    let mut live = Live {
        closing: vec![std::thread::spawn(move || {
            let _ = held.recv();
        })],
        ..Default::default()
    };
    assert!(!live.close_for_exit(Duration::from_millis(20)));
    assert!(!live.close_for_exit(Duration::ZERO), "it still runs");
    drop(release);
    assert!(live.close_for_exit(Duration::from_secs(10)));
}

#[test]
fn blender_live_shape_transport_requires_negotiation_and_confirms_import_separately() {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("port");
    let port = listener.local_addr().expect("address").port();
    let (shared, thread) = transport::start_listener(
        listener,
        TEST_KEY.to_owned(),
        supported(),
        Default::default(),
        egui::Context::default(),
        None,
    )
    .expect("server");
    let owner = Server {
        shared: shared.clone(),
        thread: Some(thread),
        _token: None,
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    stream.write_all(&greeting()).expect("hello");
    let mut reader = BufReader::new(stream.try_clone().expect("reader"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("hello");
    let id = Uuid::from_u128(1234);
    *shared.shape.lock() = Some(shape::Outgoing {
        id,
        data: Arc::new(serde_json::json!({"id": id, "name": "Test Shape"})),
    });
    stream.write_all(&0u32.to_le_bytes()).expect("old client heartbeat");
    line.clear();
    reader.read_line(&mut line).expect("reply");
    assert!(!line.contains("shape"), "old plug-ins receive no shape data");
    assert!(shared.shape.lock().is_some());
    for message in [
        serde_json::json!({"type":"features","features":["shape-transfer"]}),
        serde_json::json!({"type":"shape-result","id":id,"error":null}),
    ] {
        let data = serde_json::to_vec(&message).expect("control");
        stream.write_all(&(data.len() as u32).to_le_bytes()).expect("length");
        stream.write_all(&data).expect("control");
        line.clear();
        reader.read_line(&mut line).expect("reply");
        let reply: serde_json::Value = serde_json::from_str(&line).expect("reply JSON");
        if message["type"] == "features" {
            assert_eq!(reply["shape"]["id"], id.to_string());
        } else {
            assert!(reply.get("shape").is_none(), "no duplicate import on the acknowledgement");
        }
    }
    assert_eq!(shared.shape_ack.lock().take(), Some((id, None)));
    assert!(shared.latest.lock().is_none(), "shape controls never replace live mesh revisions");
    *shared.shape.lock() = Some(shape::Outgoing {
        id,
        data: Arc::new(serde_json::json!({"action":"apply"})),
    });
    stream.write_all(&0u32.to_le_bytes()).expect("0.9 heartbeat");
    line.clear();
    reader.read_line(&mut line).expect("reply");
    assert!(!line.contains("shape"), "0.9 must never interpret Apply as Create");
    assert!(shared.shape.lock().is_some());
    let data = br#"{"type":"features","features":["shape-transfer","shape-apply"]}"#;
    stream.write_all(&(data.len() as u32).to_le_bytes()).expect("length");
    stream.write_all(data).expect("features");
    line.clear();
    reader.read_line(&mut line).expect("apply delivery");
    let reply: serde_json::Value = serde_json::from_str(&line).expect("JSON");
    assert_eq!(reply["shape"]["action"], "apply");
    assert!(shared.shape.lock().is_none());
    drop(owner);
}

/// #3519: four LOD levels of JSON can pass the 64 MiB frame limit; a client
/// that sees "compressed-lods" sends LODS + ZLIB, which reaches the import.
#[test]
fn blender_lods_transport_accepts_compressed_lods() {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("port");
    let port = listener.local_addr().expect("address").port();
    let (shared, thread) = transport::start_listener(
        listener,
        TEST_KEY.to_owned(),
        supported(),
        Default::default(),
        egui::Context::default(),
        None,
    )
    .expect("server");
    let owner = Server {
        shared: shared.clone(),
        thread: Some(thread),
        _token: None,
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    stream.write_all(&greeting()).expect("hello");
    let mut reader = BufReader::new(stream.try_clone().expect("reader"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("hello");
    assert!(line.contains("compressed-lods"));
    assert!(line.contains("lod-inputs"));
    let request = import::Request {
        id: Uuid::from_u128(321),
        source: Uuid::from_u128(654),
    };
    *shared.import_expected.lock() = Some(request);
    let json = serde_json::to_vec(&serde_json::json!({"id":request.id,"source":request.source,"error":"Missing LOD"})).expect("result");
    let mut bytes = b"LODS".to_vec();
    bytes.extend(compressed_snapshot(&json));
    stream.write_all(&(bytes.len() as u32).to_le_bytes()).expect("length");
    stream.write_all(&bytes).expect("data");
    line.clear();
    reader.read_line(&mut line).expect("reply");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&line).expect("JSON")["ok"], true);
    let (id, result) = shared.import_result.lock().take().expect("compressed result delivered");
    assert_eq!(id, request.id);
    assert!(result.is_err_and(|message| message == "Missing LOD"));
    assert!(shared.import_expected.lock().is_none());
    drop(owner);
}

/// A compressed LOD body that cannot be inflated fails the import that
/// waits, with the cause, and the plug-in is told: the importer no longer
/// waits out its time with nothing shown.
#[test]
fn blender_lods_transport_fails_the_import_on_a_body_that_does_not_inflate() {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("port");
    let port = listener.local_addr().expect("address").port();
    let (shared, thread) = transport::start_listener(
        listener,
        TEST_KEY.to_owned(),
        supported(),
        Default::default(),
        egui::Context::default(),
        None,
    )
    .expect("server");
    let owner = Server {
        shared: shared.clone(),
        thread: Some(thread),
        _token: None,
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    stream.write_all(&greeting()).expect("hello");
    let mut reader = BufReader::new(stream.try_clone().expect("reader"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("hello");
    let request = import::Request {
        id: Uuid::from_u128(322),
        source: Uuid::from_u128(655),
    };
    *shared.import_expected.lock() = Some(request);
    let json = serde_json::to_vec(&serde_json::json!({"id":request.id,"source":request.source,"error":"Missing LOD"})).expect("result");
    let mut bytes = b"LODS".to_vec();
    let compressed = compressed_snapshot(&json);
    // cut short: the deflate stream ends before its data
    bytes.extend(&compressed[..compressed.len() - 8]);
    stream.write_all(&(bytes.len() as u32).to_le_bytes()).expect("length");
    stream.write_all(&bytes).expect("data");
    line.clear();
    reader.read_line(&mut line).expect("reply");
    let answer: serde_json::Value = serde_json::from_str(&line).expect("JSON");
    assert_eq!(answer["ok"], false, "{line}");
    assert!(answer["error"].as_str().is_some_and(|error| !error.is_empty()), "{line}");
    let (id, result) = shared.import_result.lock().take().expect("the import gets the failure");
    assert_eq!(id, request.id);
    assert!(result.is_err());
    assert!(shared.import_expected.lock().is_none());
    drop(owner);
}

/// "compressed-lods": an inflated LOD body may be larger than one frame
/// (`MAX_BYTES`, 64 MiB), up to the decoded budget.
#[test]
fn blender_lods_decode_takes_a_body_larger_than_a_frame() {
    const { assert!(protocol::MAX_DECODED_BYTES > protocol::MAX_BYTES) };
    let request = import::Request {
        id: Uuid::from_u128(323),
        source: Uuid::from_u128(656),
    };
    // past MAX_BYTES: not refused on its size, only on its (blank) JSON
    let big = vec![b' '; protocol::MAX_BYTES + 1];
    let Err(error) = import::decode(&big, request, &supported()) else {
        panic!("blank JSON decoded");
    };
    assert_ne!(error, "Invalid Blender LOD payload size");
    let Err(empty) = import::decode(&[], request, &supported()) else {
        panic!("an empty body decoded");
    };
    assert_eq!(empty, "Invalid Blender LOD payload size");
}

#[test]
fn blender_lods_transport_negotiates_ignores_stale_results_and_keeps_live_revision() {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("port");
    let port = listener.local_addr().expect("address").port();
    let (shared, thread) = transport::start_listener(
        listener,
        TEST_KEY.to_owned(),
        supported(),
        Default::default(),
        egui::Context::default(),
        None,
    )
    .expect("server");
    let owner = Server {
        shared: shared.clone(),
        thread: Some(thread),
        _token: None,
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    stream.write_all(&greeting()).expect("hello");
    let mut reader = BufReader::new(stream.try_clone().expect("reader"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("hello");
    assert!(line.contains("import-lods"));
    let request = import::Request {
        id: Uuid::from_u128(123),
        source: Uuid::from_u128(456),
    };
    *shared.import_request.lock() = Some(request);
    *shared.import_expected.lock() = Some(request);
    let mut exchange = |bytes: &[u8]| {
        stream.write_all(&(bytes.len() as u32).to_le_bytes()).expect("length");
        stream.write_all(bytes).expect("data");
        line.clear();
        reader.read_line(&mut line).expect("reply");
        serde_json::from_str::<serde_json::Value>(&line).expect("JSON")
    };
    assert!(exchange(&[]).get("prepare_import").is_none());
    assert!(shared.import_request.lock().is_some(), "old clients receive no request");
    let reply = exchange(br#"{"type":"features","features":["import-lods","import-revision"]}"#);
    assert_eq!(reply["prepare_import"]["id"], request.id.to_string());
    assert!(shared.import_request.lock().is_none());
    assert!(shared.status.lock().import_revision, "the add-on names revisions");
    assert_eq!(exchange(&serde_json::to_vec(&triangle()).expect("snapshot"))["revision"], 1);
    // snapshots name the connection they came over
    let session = shared.session.load(std::sync::atomic::Ordering::Acquire);
    assert!(session >= 1);
    assert_eq!(shared.latest.lock().as_ref().expect("latest").session, session);
    for id in [Uuid::from_u128(124), request.id] {
        let mut bytes = b"LODS".to_vec();
        bytes.extend(serde_json::to_vec(&serde_json::json!({"id":id,"source":request.source,"error":"Missing LOD"})).expect("result"));
        assert_eq!(exchange(&bytes)["ok"], true);
        assert_eq!(shared.import_result.lock().is_some(), id == request.id);
        assert_eq!(shared.import_expected.lock().is_none(), id == request.id);
        assert_eq!(shared.latest.lock().as_ref().expect("latest").revision, 1);
    }
    let (id, result) = shared.import_result.lock().take().expect("result");
    assert_eq!(id, request.id);
    assert!(result.is_err_and(|message| message == "Missing LOD"));
    let mut next = triangle();
    next["revision"] = 2.into();
    assert_eq!(exchange(&serde_json::to_vec(&next).expect("snapshot"))["revision"], 2);
    assert_eq!(shared.status.lock().received, 2);
    drop(owner);
}

/// A card's time moves only for the object a revision changed.
#[test]
fn blender_live_change_times_follow_each_source() {
    let mut value = static_triangle();
    let mut other = value["meshes"][0].clone();
    other["name"] = "Other part".into();
    value["meshes"].as_array_mut().expect("meshes").push(other);
    let mut live = Live::default();
    live.receive(prepare(&value).expect("two sources"));
    let ids: Vec<_> = live.snapshot.as_ref().expect("snapshot").sources.iter().map(|s| s.id).collect();
    let first: Vec<_> = ids.iter().map(|id| live.changed[id]).collect();
    assert!(live.received_at.is_some());
    std::thread::sleep(std::time::Duration::from_millis(5));
    // the same geometry again: no change
    value["revision"] = 2.into();
    live.receive(prepare(&value).expect("same"));
    assert_eq!(ids.iter().map(|id| live.changed[id]).collect::<Vec<_>>(), first);
    // the second object moves a vertex
    value["revision"] = 3.into();
    value["meshes"][1]["faces"][0]["vertices"][0]["position"][0] = 0.25.into();
    live.receive(prepare(&value).expect("edited"));
    assert_eq!(live.changed[&ids[0]], first[0], "the untouched object keeps its time");
    assert_ne!(live.changed[&ids[1]].0, first[1].0, "the edited object has a new digest");
    assert!(live.changed[&ids[1]].1 > first[1].1, "and a new time");
    live.view.query = "garment".into();
    live.stop();
    assert!(live.changed.is_empty() && live.received_at.is_none(), "Stop forgets the times");
    assert!(live.view.query.is_empty(), "and the search, which named this preview's objects");
}

/// A texture repaint or a material change refreshes the card (its thumbnail
/// and its time), though the geometry and the surface colour stay the same.
#[test]
fn blender_live_digest_follows_materials_and_textures() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let digest = |value: &serde_json::Value| prepare(value).expect("snapshot").sources[0].digest;
    let mut value = static_triangle();
    value["images"] = serde_json::json!([{"width":1,"height":1,"rgba":STANDARD.encode([255, 0, 0, 255])}]);
    value["meshes"][0]["faces"][0]["color"] = serde_json::json!([1.0, 1.0, 1.0, 1.0]);
    value["meshes"][0]["faces"][0]["material"] = serde_json::json!({
        "metallic":0.0,"roughness":0.5,"emissive":[0,0,0],"double_sided":false,
        "alpha_mode":"OPAQUE","textures":[0,null,null,null]
    });
    let first = digest(&value);
    assert_eq!(digest(&value), first, "the same snapshot keeps its digest");
    let mut painted = value.clone();
    painted["images"][0]["rgba"] = STANDARD.encode([0, 0, 255, 255]).into();
    assert_ne!(digest(&painted), first, "a repainted texture");
    let mut rougher = value.clone();
    rougher["meshes"][0]["faces"][0]["material"]["roughness"] = 0.9.into();
    assert_ne!(digest(&rougher), first, "a PBR factor");
    let mut moved = value.clone();
    moved["meshes"][0]["faces"][0]["material"]["transforms"] =
        serde_json::json!([[0.5, 0, 1, 1, 0], [0, 0, 1, 1, 0], [0, 0, 1, 1, 0], [0, 0, 1, 1, 0]]);
    assert_ne!(digest(&moved), first, "a texture transform");
    let mut plain = value.clone();
    plain["meshes"][0]["faces"][0]["material"] = serde_json::Value::Null;
    assert_ne!(digest(&plain), first, "a material removed");
}

#[test]
fn blender_live_placement_changes_are_undone_with_their_prims_and_states() {
    use glam::Vec3;
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let root = Uuid::from_u128(1);
    let child = Uuid::from_u128(2);
    let snapshot = prepare(&linked_objects()).expect("snapshot");
    let mut live = Live::default();
    live.receive(snapshot.clone());
    live.prepare_placements(&snapshot, &world);
    live.place_object(root, objects::Action::Rez, &world);
    assert!(live.undo.is_none(), "a Rez has no toast");
    live.states.insert(child, SourceState::Hidden);
    let (root_before, child_before) = (live.placements[&root], live.placements[&child]);
    // Derez of a prim moves its whole linkset; Undo puts both back
    live.place_object(child, objects::Action::Derez, &world);
    let undo = live.undo.as_ref().expect("toast");
    assert_eq!(undo.source, root);
    assert!(matches!(undo.action, objects::Action::Derez));
    assert_eq!(live.placements[&child].location, objects::Location::Detached);
    live.revision = Some(4);
    live.undo_placement();
    assert!(live.undo.is_none());
    assert_eq!(live.revision, None, "the preview is rebuilt");
    assert!(live.placement_dirty.contains(&root));
    for (id, before) in [(root, root_before), (child, child_before)] {
        let after = live.placements[&id];
        assert_eq!(after.location, objects::Location::World);
        assert!(after.position.abs_diff_eq(before.position, 1e-6));
    }
    assert_eq!(live.state(child), SourceState::Hidden, "a hidden prim stays hidden");
    // an Attach is undone to its place in the world
    live.place_object(root, objects::Action::Attach(31), &world);
    assert!(matches!(live.undo.as_ref().map(|u| u.action), Some(objects::Action::Attach(31))));
    assert_eq!(live.placements[&root].position, Vec3::ZERO);
    live.undo_placement();
    assert_eq!(live.placements[&root].location, objects::Location::World);
    assert!(live.placements[&root].position.abs_diff_eq(root_before.position, 1e-6));
    // a move of the fields is not a placement change
    let p = live.placements[&root];
    live.place_object(
        root,
        objects::Action::Transform {
            position: p.position + Vec3::X,
            rotation: p.rotation,
            scale: p.scale,
        },
        &world,
    );
    assert!(live.undo.is_none());
    // the toast closes on its own, and Stop forgets it
    live.place_object(root, objects::Action::Derez, &world);
    let at = live.undo.as_ref().expect("toast").at;
    assert!(!live.undo.as_ref().expect("toast").expired(at));
    assert!(live.undo.as_ref().expect("toast").expired(at + objects::Undo::SHOWN));
    live.stop();
    assert!(live.undo.is_none());
}

/// A LiveMesh window with one static object 3000 m up, its row opened, drawn
/// at `size` by `frame`, the way the narrow-width tests below need it.
fn narrow_live(z: f32) -> (Live, Uuid) {
    let mut live = Live {
        open: true,
        ..Default::default()
    };
    live.receive(prepare(&static_triangle()).expect("source"));
    let source = live.selected.expect("selected");
    live.placements.insert(source, narrow_placement(z));
    live.instances.insert((source, 0), Uuid::new_v4());
    live.attach_choices = vec![(6, false, "Right hand".into())];
    live.open_quick_look(source);
    (live, source)
}

fn narrow_placement(z: f32) -> objects::Placement {
    objects::Placement {
        parent: None,
        offset: glam::Vec3::ZERO,
        location: objects::Location::World,
        position: glam::Vec3::new(202.216, 114.762, z),
        rotation: glam::Quat::IDENTITY,
        scale: glam::Vec3::ONE,
        size: glam::Vec3::ONE,
        center: glam::Vec3::ZERO,
    }
}

/// One egui context drawing the LiveMesh window, at a text size.
struct NarrowFrames {
    ctx: egui::Context,
    palette: crate::theme::Palette,
    time: f64,
}

impl NarrowFrames {
    fn new(text_scale: f32) -> Self {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
        crate::ui::fonts::set_scale(&ctx, text_scale);
        Self {
            ctx,
            palette: theme.palette(),
            time: 0.0,
        }
    }

    fn run(&mut self, live: &mut Live, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += 1.0 / 60.0;
        let palette = self.palette;
        let mut out = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1200.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| {
                super::ui::show(live, ui.ctx(), &palette, true);
            },
        );
        out.textures_delta.clear();
        out
    }

    /// The window at `size`, settled.
    fn settle(&mut self, live: &mut Live, size: egui::Vec2) -> (egui::FullOutput, egui::Rect) {
        self.run(live, vec![]);
        super::ui::demo_size(&self.ctx, size);
        for _ in 0..6 {
            self.run(live, vec![]);
        }
        let out = self.run(live, vec![]);
        (out, self.window())
    }

    fn window(&self) -> egui::Rect {
        self.ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("blender_live")))
            .expect("the LiveMesh window")
    }

    /// The bottom of the scrolling body, read from the controls it cuts at
    /// the bottom, or `None` when the tab fits without scrolling.
    fn body_bottom(&self) -> Option<f32> {
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("blender_live"));
        self.ctx.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .get_layer(layer)
                .filter(|w| w.rect.bottom() > w.interact_rect.bottom() + 1.0)
                .map(|w| w.interact_rect.bottom())
                .max_by(f32::total_cmp)
        })
    }

    /// The window's buttons and fields cut on the left or the right by what
    /// clips them, among those whole in height (one the scroll cuts at the
    /// top or the bottom is checked once it is in view).
    fn cut(&self) -> Vec<String> {
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("blender_live"));
        self.ctx.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .get_layer(layer)
                .filter(|w| w.enabled && (w.sense.senses_click() || w.sense.senses_drag()))
                .filter(|w| {
                    w.interact_rect.height() > 0.0
                        && w.rect.top() >= w.interact_rect.top() - 1.0
                        && w.rect.bottom() <= w.interact_rect.bottom() + 1.0
                })
                .filter(|w| w.rect.right() > w.interact_rect.right() + 1.0 || w.rect.left() < w.interact_rect.left() - 1.0)
                .map(|w| format!("{:?} {:?} shown {:?}", w.id, w.rect, w.interact_rect))
                .collect()
        })
    }
}

/// The texts cut by what clips them, among those whole in height. A text may
/// reach a few points past the scrolling body's clip (up to 4.2 pt seen, in
/// French at text ×2, labels that wrap at the body's width): 5 pt are allowed,
/// less than a letter. An icon's name is left out: drawn as text when the
/// icon table is not loaded (tests), never in the viewer.
fn cut_texts(out: &egui::FullOutput) -> Vec<String> {
    out.shapes
        .iter()
        .filter_map(|shape| {
            let egui::Shape::Text(text) = &shape.shape else {
                return None;
            };
            let name = text.galley.text();
            if name.contains('-') && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
                return None;
            }
            let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
            let clip = shape.clip_rect;
            let whole = rect.top() >= clip.top() - 1.0 && rect.bottom() <= clip.bottom() + 1.0;
            let over = (rect.right() - clip.right()).max(clip.left() - rect.left());
            (whole && over > 5.0).then(|| format!("{name:?} {over:.1} pt past {clip:?}"))
        })
        .collect()
}

fn text_rects(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    out.shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some((
                text.galley.text().to_owned(),
                egui::Rect::from_min_size(text.pos, text.galley.size()),
            )),
            _ => None,
        })
        .collect()
}

fn text_rect(texts: &[(String, egui::Rect)], label: &str) -> egui::Rect {
    texts
        .iter()
        .find(|(text, _)| text == label)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("missing {label}"))
}

/// At the window's narrowest size (grid test of 2026-12-18), in English and
/// in French, at the default and the largest text size, no button or field
/// of any tab is cut by the window's edge: an object 3000 m up keeps its
/// position fields whole and Import in sight, and a long button label goes
/// under its row.
#[test]
fn blender_live_narrowest_window_keeps_every_control_inside() {
    // Fluent's language is process-wide: run alone, as the scales test above.
    const ALONE: &str = "AURORA_TEST_LIVEMESH_NARROW_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let path = concat!(module_path!(), "::blender_live_narrowest_window_keeps_every_control_inside");
        let (_, name) = path.split_once("::").expect("test module path");
        let result = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--test-threads=1"])
            .env(ALONE, "1")
            .output()
            .expect("the isolated UI test starts");
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    for language in ["en", "fr"] {
        aurora_i18n::select(language, None);
        assert_eq!(aurora_i18n::language(), language);
        for scale in [1.0, 2.0] {
            for tab in [Tab::Objects, Tab::Avatar, Tab::Setup] {
                let case = format!("{language}, text ×{scale}, {tab:?}");
                let mut frames = NarrowFrames::new(scale);
                let (mut live, _) = narrow_live(3000.5);
                live.tab = tab;
                let (mut out, window) = frames.settle(&mut live, egui::vec2(360.0, 380.0));
                assert!(window.width() <= 362.0, "{case}: the window is at its narrowest: {window:?}");
                // through the whole tab, in wheel steps over its body (the
                // summary, the tabs and the search take the window's top),
                // until it stops moving
                let scrolls = frames.body_bottom();
                let over_body = egui::pos2(window.center().x, scrolls.unwrap_or(window.bottom()) - 12.0);
                let mut last = None;
                let mut moved = 0;
                let mut seen = HashSet::new();
                for step in 0..80 {
                    seen.extend(text_rects(&out).into_iter().map(|(text, _)| text));
                    let (cut, texts) = (frames.cut(), cut_texts(&out));
                    assert!(
                        cut.is_empty() && texts.is_empty(),
                        "{case}, step {step}: cut controls {cut:#?}, cut texts {texts:#?}, window {window:?}"
                    );
                    let wheel = egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -60.0),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: Default::default(),
                    };
                    frames.run(&mut live, vec![egui::Event::PointerMoved(over_body), wheel]);
                    out = frames.run(&mut live, vec![]);
                    let now: Vec<_> = text_rects(&out).into_iter().map(|(_, rect)| rect.min).collect();
                    if last.as_ref() == Some(&now) {
                        break;
                    }
                    moved += usize::from(last.is_some());
                    last = Some(now);
                }
                assert!(scrolls.is_none() || moved > 0, "{case}: the wheel scrolls the tab");
                // a button too wide for the room under its row's text goes
                // under the whole row, with its whole label
                if tab == Tab::Setup {
                    let label = aurora_i18n::tr!("livemesh-save-plugin");
                    assert!(seen.contains(label), "{case}: the Maya card's button shows {label:?} whole");
                }
            }
        }
    }
}

/// The position fields' layout follows the window's width only, never their
/// values, and holds while a field is dragged even when the width changes
/// under it (the list's scroll bar shows or hides): the drag goes on. The
/// shape rows keep room for their text beside Add and Apply.
#[test]
fn blender_live_narrow_layouts_hold_steady() {
    let position = aurora_i18n::tr!("build-ui-object-position-meters");
    // the first X field and its row's label
    let x_field = |texts: &[(String, egui::Rect)]| {
        texts
            .iter()
            .find(|(text, _)| text.starts_with("X "))
            .map(|(_, rect)| *rect)
            .expect("the X field")
    };
    let offset = |z: f32, width: f32| {
        let mut frames = NarrowFrames::new(1.0);
        let (mut live, source) = narrow_live(z);
        live.placements.get_mut(&source).expect("placement").position = glam::Vec3::new(0.5, 0.5, z);
        let (out, _) = frames.settle(&mut live, egui::vec2(width, 1150.0));
        let texts = text_rects(&out);
        x_field(&texts).min - text_rect(&texts, position).min
    };
    // at every width, wherever the fonts put the threshold
    for width in (420..=700).step_by(10) {
        let width = width as f32;
        assert_eq!(
            offset(0.5, width),
            offset(65000.5, width),
            "at {width} px a large value does not change the layout"
        );
    }

    // at 360 px and the default text size, the three position fields of an
    // object high in a skybox share one line (grid test of 2026-12-18)
    let mut frames = NarrowFrames::new(1.0);
    let (mut live, _) = narrow_live(3000.5);
    let (out, _) = frames.settle(&mut live, egui::vec2(360.0, 1150.0));
    let texts = text_rects(&out);
    let label = text_rect(&texts, position);
    let line: Vec<f32> = texts
        .iter()
        .filter(|(text, rect)| ["X ", "Y ", "Z "].iter().any(|axis| text.starts_with(axis)) && rect.top() > label.bottom())
        .take(3)
        .map(|(_, rect)| rect.center().y)
        .collect();
    assert!(
        line.len() == 3 && line.iter().all(|y| (y - line[0]).abs() < 1.0),
        "one line: {line:?}"
    );

    // beside at 640 px; a drag on X goes on while the window narrows to 400
    let mut frames = NarrowFrames::new(1.0);
    let (mut live, _) = narrow_live(20.0);
    let (out, _) = frames.settle(&mut live, egui::vec2(640.0, 1150.0));
    let texts = text_rects(&out);
    let beside = |texts: &[(String, egui::Rect)]| (x_field(texts).center().y - text_rect(texts, position).center().y).abs() < 6.0;
    assert!(beside(&texts), "the labels stand beside their fields at 640 px");
    let start = x_field(&texts).center();
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frames.run(&mut live, vec![egui::Event::PointerMoved(start), press(start, true)]);
    for step in 1..=4 {
        frames.run(
            &mut live,
            vec![egui::Event::PointerMoved(start + egui::vec2(4.0 * step as f32, 0.0))],
        );
    }
    let dragged = frames.ctx.dragged_id().expect("the X field is dragged");
    super::ui::demo_size(&frames.ctx, egui::vec2(400.0, 1150.0));
    let mut out = None;
    for step in 5..=10 {
        out = Some(frames.run(
            &mut live,
            vec![egui::Event::PointerMoved(start + egui::vec2(4.0 * step as f32, 0.0))],
        ));
    }
    let texts = text_rects(&out.expect("frames"));
    assert_eq!(frames.ctx.dragged_id(), Some(dragged), "the drag goes on while the width changes");
    assert!(beside(&texts), "the layout holds while its field is dragged");
    let end = start + egui::vec2(40.0, 0.0);
    frames.run(&mut live, vec![press(end, false)]);
    frames.run(&mut live, vec![]);
    let texts = text_rects(&frames.run(&mut live, vec![]));
    assert!(!beside(&texts), "once released, the labels go above their fields at 400 px");

    // the shape rows' titles keep a readable width beside Add and Apply
    let mut frames = NarrowFrames::new(1.0);
    let (mut live, _) = narrow_live(20.0);
    live.tab = Tab::Avatar;
    let (out, _) = frames.settle(&mut live, egui::vec2(360.0, 1150.0));
    // the narrowest text that reads as the title: a button that repeated it
    // would be found too; its room, which a short title does not fill
    let title = out
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("livemesh-shape-create-title") => {
                Some(text.galley.job.wrap.max_width)
            }
            _ => None,
        })
        .min_by(f32::total_cmp)
        .expect("the shape row's title");
    assert!((150.0..360.0).contains(&title), "the title is squeezed to {title} px");
}

/// A row's button too wide for the room under its text (a long translation
/// at a large text size) goes under the whole row, tile included, with its
/// whole label, instead of being shortened beside the tile.
#[test]
fn blender_live_action_row_puts_a_long_button_under_the_whole_row() {
    let mut frames = NarrowFrames::new(1.0);
    let palette = frames.palette;
    let label = "Save the plugin for every version of Maya";
    let mut row_left = 0.0;
    let mut out = None;
    for _ in 0..3 {
        frames.time += 1.0 / 60.0;
        let mut frame = frames.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1200.0))),
                time: Some(frames.time),
                ..Default::default()
            },
            |ui| {
                let fit = crate::ui::widgets::action_button_fit(ui, "download-filled", label);
                // wider than the room beside the tile (row - 8 × 2 - 30 - 10),
                // narrower than the row
                ui.allocate_ui(egui::vec2(fit + 36.0, 300.0), |ui| {
                    row_left = ui.max_rect().left();
                    super::ui::action_row(
                        ui,
                        &palette,
                        "package",
                        "Maya",
                        "A detail",
                        Some(("download-filled", label, crate::ui::widgets::ActionKind::Flat, true)),
                        None,
                    );
                });
            },
        );
        frame.textures_delta.clear();
        out = Some(frame);
    }
    let texts = text_rects(&out.expect("frames"));
    let rect = text_rect(&texts, label);
    assert!(
        rect.left() < row_left + 60.0,
        "the button starts under the tile: label at {rect:?}, row from {row_left}"
    );
}

/// The wells that hold the window's buttons take the light edge of high
/// contrast, where the well and the panels are both black, and none in the
/// usual palette.
#[test]
fn blender_live_wells_take_the_high_contrast_edge() {
    let frames = NarrowFrames::new(1.0);
    let usual = frames.palette;
    let contrast = crate::theme::Palette {
        high_contrast: true,
        ..usual
    };
    let mut strokes = None;
    let mut out = frames.ctx.run_ui(egui::RawInput::default(), |ui| {
        strokes = Some((super::ui::well(ui, &usual).stroke, super::ui::well(ui, &contrast).stroke));
    });
    out.textures_delta.clear();
    let (usual_edge, contrast_edge) = strokes.expect("a frame");
    assert_eq!(usual_edge, egui::Stroke::NONE);
    assert!(
        contrast_edge.width >= 1.0 && contrast_edge.color == contrast.muted_dim,
        "{contrast_edge:?}"
    );
}
