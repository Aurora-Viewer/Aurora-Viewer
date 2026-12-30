//! Offline files exercise the ordinary loaders, reload/watch paths, previews
//! and upload queue. Each launch owns a directory below the ignored .scratch.

use super::*;
use std::path::Path;

const BVH: &[u8] = b"HIERARCHY ROOT hip { OFFSET 0 0 0 CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation End Site { OFFSET 0 1 0 } } MOTION Frames: 6 Frame Time: 0.5 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 15 0 0 0 0 0 -15 0 0 0 0 0 15 0 0 0 0 0 0 0 0";
pub(super) const DAE: &str = r##"<COLLADA><asset><unit meter="1"/><up_axis>Z_UP</up_axis></asset>
<library_geometries><geometry id="cube" name="Cube"><mesh>
<source id="positions"><float_array count="24">-0.5 -0.5 -0.5 0.5 -0.5 -0.5 0.5 0.5 -0.5 -0.5 0.5 -0.5 -0.5 -0.5 0.5 0.5 -0.5 0.5 0.5 0.5 0.5 -0.5 0.5 0.5</float_array><technique_common><accessor count="8" stride="3"/></technique_common></source>
<vertices id="vertices"><input semantic="POSITION" source="#positions"/></vertices>
<triangles count="12"><input semantic="VERTEX" source="#vertices" offset="0"/><p>0 2 1 0 3 2 4 5 6 4 6 7 0 1 5 0 5 4 3 7 6 3 6 2 0 4 7 0 7 3 1 2 6 1 6 5</p></triangles>
</mesh></geometry></library_geometries><library_visual_scenes><visual_scene id="scene"><node id="node" name="Cube"><instance_geometry url="#cube"/></node></visual_scene></library_visual_scenes><scene><instance_visual_scene url="#scene"/></scene></COLLADA>"##;

/// A collision file for `mesh-demo.dae` (#5212): a ramp authored in
/// centimetres, smaller than the cube and away from its origin. Chosen as
/// the physics file, it is stretched over the whole cube, as in the Second
/// Life viewer.
pub(super) const COLLISION_DAE: &str = r##"<COLLADA><asset><unit meter="0.01"/><up_axis>Z_UP</up_axis></asset>
<library_geometries><geometry id="ramp" name="Cube"><mesh>
<source id="positions"><float_array count="18">10 -30 0 40 -30 0 40 0 0 10 0 0 10 0 20 40 0 20</float_array><technique_common><accessor count="6" stride="3"/></technique_common></source>
<vertices id="vertices"><input semantic="POSITION" source="#positions"/></vertices>
<triangles count="8"><input semantic="VERTEX" source="#vertices" offset="0"/><p>0 2 1 0 3 2 3 5 2 3 4 5 0 1 5 0 5 4 0 4 3 1 2 5</p></triangles>
</mesh></geometry></library_geometries><library_visual_scenes><visual_scene id="scene"><node id="node" name="Cube"><instance_geometry url="#ramp"/></node></visual_scene></library_visual_scenes><scene><instance_visual_scene url="#scene"/></scene></COLLADA>"##;

pub(super) fn multiple_dae() -> String {
    DAE.replace(
        r##"<node id="node" name="Cube"><instance_geometry url="#cube"/></node>"##,
        r##"<node name="Assembly"><translate>1 2 0</translate>
<node name="Left"><translate>-2 0 0</translate><instance_geometry url="#cube"/></node>
<node name="Middle"><instance_geometry url="#cube"/></node>
<node name="Right"><translate>2 0 0</translate><instance_geometry url="#cube"/></node></node>"##,
    )
}

/// A local Bento tail fixture, intentionally independent of inventory assets.
pub(super) fn tail_dae() -> String {
    let controller = r##"<library_controllers><controller id="tail-skin"><skin source="#cube">
<source id="tail-joints"><Name_array count="1">mTail1</Name_array></source>
<source id="tail-bind"><float_array count="16">1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1</float_array><technique_common><accessor count="1" stride="16"/></technique_common></source>
<source id="tail-weights"><float_array count="1">1</float_array><technique_common><accessor count="1" stride="1"/></technique_common></source>
<joints><input semantic="JOINT" source="#tail-joints"/><input semantic="INV_BIND_MATRIX" source="#tail-bind"/></joints>
<vertex_weights count="8"><input semantic="JOINT" source="#tail-joints" offset="0"/><input semantic="WEIGHT" source="#tail-weights" offset="1"/><vcount>1 1 1 1 1 1 1 1</vcount><v>0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0</v></vertex_weights>
</skin></controller></library_controllers>"##;
    DAE.replace(
        "-0.5 -0.5 -0.5 0.5 -0.5 -0.5 0.5 0.5 -0.5 -0.5 0.5 -0.5 -0.5 -0.5 0.5 0.5 -0.5 0.5 0.5 0.5 0.5 -0.5 0.5 0.5",
        "0 -0.10 -0.10 -0.9 -0.04 -0.04 -0.9 0.04 -0.04 0 0.10 -0.10 0 -0.10 0.10 -0.9 -0.04 0.04 -0.9 0.04 0.04 0 0.10 0.10",
    )
    .replace("<library_visual_scenes>", &format!("{controller}<library_visual_scenes>"))
    .replace(
        r##"<instance_geometry url="#cube"/>"##,
        r##"<instance_controller url="#tail-skin"/>"##,
    )
}

pub(super) fn tail_animation() -> Animation {
    let mut animation = crate::demo::idle_animation();
    animation.base_priority = 4;
    animation.duration = 2.0;
    animation.loop_in = 0.0;
    animation.loop_out = 2.0;
    animation.looping = true;
    animation.ease_in = 0.0;
    animation.ease_out = 0.0;
    animation.joints = vec![aurora_assets::anim::JointMotion {
        joint_name: "mTail1".into(),
        priority: 4,
        rot_keys: [0.0, 0.7, 0.0, -0.7, 0.0]
            .into_iter()
            .enumerate()
            .map(|(i, angle)| aurora_assets::anim::RotKey {
                time: i as f32 * 0.5,
                rotation: glam::Quat::from_rotation_z(angle),
            })
            .collect(),
        pos_keys: Vec::new(),
    }];
    animation
}

pub(super) fn fixtures(root: &Path) -> Result<(), String> {
    let write = |name: &str, data: &[u8]| std::fs::write(root.join(name), data).map_err(|e| e.to_string());
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let mut pixels = Vec::new();
    for y in 0..256 {
        for x in 0..512 {
            pixels.extend(if (x / 32 + y / 32) % 2 == 0 {
                [120, 65, 220, 255]
            } else {
                [55, 220, 190, 190]
            });
        }
    }
    image::save_buffer(root.join("texture-demo.png"), &pixels, 512, 256, image::ColorType::Rgba8).map_err(|e| e.to_string())?;
    let material = serde_json::json!({"asset":{"version":"2.0"},
        "images":[{"uri":"texture-demo.png"}],"textures":[{"source":0}],
        "materials":[{"name":"Demo", "pbrMetallicRoughness":{"baseColorTexture":{"index":0},"roughnessFactor":0.25,"metallicFactor":0.65}}]});
    write("material-demo.gltf", material.to_string().as_bytes())?;
    write("mesh-demo.dae", DAE.as_bytes())?;
    write("mesh-demo-collision.dae", COLLISION_DAE.as_bytes())?;
    write("mesh-multiple.dae", multiple_dae().as_bytes())?;
    write("animation-demo.bvh", BVH)?;
    write("tail-preview.dae", tail_dae().as_bytes())?;
    write(
        "tail-preview.anim",
        &aurora_assets::import_animation::encode(&tail_animation()).map_err(|e| e.to_string())?,
    )?;
    let skeleton = aurora_assets::Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml()).map_err(|e| e.to_string())?;
    let animation = aurora_assets::import_animation::parse_bvh(BVH, &skeleton).map_err(|e| e.to_string())?;
    write(
        "animation-demo.anim",
        &aurora_assets::import_animation::encode(&animation.animation).map_err(|e| e.to_string())?,
    )?;
    let samples: Vec<i16> = (0..44100 * 6)
        .map(|i| {
            let time = i as f32 / 44100.0;
            let envelope = 0.1 + 0.7 * (1.0 - (time * 2.0).fract());
            ((time * 440.0 * std::f32::consts::TAU).sin() * envelope * i16::MAX as f32) as i16
        })
        .collect();
    let length = samples.len() as u32 * 4;
    let mut wav = b"RIFF".to_vec();
    wav.extend((length + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(44100u32.to_le_bytes());
    wav.extend((44100u32 * 4).to_le_bytes());
    wav.extend(4u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(length.to_le_bytes());
    for sample in samples {
        wav.extend(sample.to_le_bytes());
        wav.extend(sample.to_le_bytes());
    }
    write("sound-demo.wav", &wav)
}

/// `AURORA_DEMO_IMPORTS=drop`: this launch's files, dropped as the system
/// gives them, with a full path.
pub fn drop_root() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_default()
        .join(".scratch")
        .join("import-demo")
        .join(format!("drop-{}", std::process::id()))
}

pub fn start(imports: &mut Imports, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) {
    let Ok(mut mode) = std::env::var("AURORA_DEMO_IMPORTS") else {
        return;
    };
    let type_windows = mode.starts_with("type-");
    if type_windows {
        mode = mode.trim_start_matches("type-").to_owned();
    }
    // LiveMesh objects in the queue: no files, the objects come from
    // AURORA_DEMO_BLENDER_LIVE (app/blender_live.rs, follow_live_rows)
    if mode == "live" {
        imports.demo_mode = mode;
        imports.open = true;
        return;
    }
    if mode == "drop" {
        // the files the viewer's own drop of `app/file_drop.rs` takes
        imports.demo_mode = mode;
        let ready = imports.demo_drop_ready.clone();
        jobs.execute(move || match fixtures(&drop_root()) {
            Ok(()) => ready.store(true, std::sync::atomic::Ordering::Release),
            Err(reason) => log::warn!("import demo drop: {reason}"),
        });
        return;
    }
    if mode == "icon-bar" {
        imports.demo_mode = mode;
        imports.launcher_open = true;
        return;
    }
    if matches!(mode.as_str(), "launcher" | "settings" | "permissions") {
        imports.demo_mode = mode.clone();
        imports.open = true;
        imports.tab = if mode == "launcher" { ui::Tab::Batch } else { ui::Tab::Permissions };
        return;
    }
    imports.open = true;
    imports.demo_mode = mode.clone();
    imports.choice = match mode.as_str() {
        "texture"
        | "texture-free"
        | "texture-short"
        | "destination"
        | "quick-texture"
        | "quick-texture-free"
        | "quick-texture-preview"
        | "quick-texture-preview-free" => Choice::Texture,
        "material" | "material-cube" | "material-maps" | "material-texture-zoom" | "material-loading" | "material-confirm" => {
            Choice::Material
        }
        "mesh"
        | "mesh-short"
        | "mesh-low"
        | "mesh-error"
        | "mesh-physics"
        | "mesh-degenerate"
        | "mesh-options"
        | "mesh-normals"
        | "mesh-colors"
        | "mesh-avatar"
        | "mesh-avatar-rigged"
        | "mesh-avatar-joints"
        | "mesh-journal"
        | "mesh-multiple"
        | "mesh-priced"
        | "mesh-priced-physics"
        | "mesh-priced-server"
        | "try"
        | "try-anchor" => Choice::Mesh,
        "animation" | "animation-own" | "animation-custom" | "animation-native-metadata" => Choice::Animation,
        "sound" | "sound-split" | "sound-spectrum" | "sound-folder" | "sound-confirm" => Choice::Sound,
        mode if mode.starts_with("local") => Choice::Local,
        _ => Choice::Bulk,
    };
    imports.mesh_permission_denied = mode == "bulk-mesh-denied";
    let choice = imports.choice;
    // a typed way in (the toolbar's typed import buttons): the import
    // window on that type's category
    if type_windows {
        imports.open = false;
        imports.choice = Choice::Bulk;
        imports.launcher_open = true;
        imports.open_type_window(ctx, choice);
    }
    if mode.starts_with("folders") {
        imports.folders.enabled = true;
        imports.tab = ui::Tab::Folder;
        if mode == "folders-type" {
            imports.folders.layout = folders::Layout::Type;
        } else if mode == "folders-flat" {
            imports.folders.layout = folders::Layout::Flat;
        }
        let request = Uuid::new_v4();
        imports.pending_files = Some(request);
        let tx = imports.tx.clone();
        let wake = ctx.clone();
        let prefs = imports.load_preferences.clone();
        jobs.execute(move || {
            let root = PathBuf::from(".scratch").join("import-demo").join(request.to_string());
            let entries = folder_fixtures(&root, &prefs).unwrap_or_else(|reason| vec![Entry::new(root, Err(reason), prefs.texture())]);
            let _ = tx.send(Worker::Loaded(request, entries));
            wake.request_repaint();
        });
        return;
    }
    if mode == "local-restored" {
        return;
    }
    if mode == "mesh-error" {
        imports.message = ui::error(Error::Refused(aurora_net::inventory::upload::Rejection {
            status: Some(400),
            identifier: "MAV_FOUND_DEGENERATE_TRIANGLES".into(),
            messages: vec!["MAV_FOUND_DEGENERATE_TRIANGLES".into()],
        }));
    }
    let local_mesh = mode.starts_with("local-mesh");
    let prefs = imports.load_preferences.clone();
    let request = Uuid::new_v4();
    imports.pending_files = Some(request);
    // the toolbar's Import textures: its preview over the world, no window
    let quick = mode.starts_with("quick-");
    if quick {
        imports.open = false;
        imports.start_quick(choice, request);
    }
    let tx = imports.tx.clone();
    let wake = ctx.clone();
    jobs.execute(move || {
        let root = PathBuf::from(".scratch").join("import-demo").join(request.to_string());
        let external = std::env::var_os("AURORA_DEMO_IMPORT_FILE").map(PathBuf::from);
        let fixture_result = if external.is_some() && mode != "animation-custom" {
            Ok(())
        } else {
            fixtures(&root)
        };
        let mut animation_models = Vec::new();
        let entries = match fixture_result {
            Ok(()) => {
                let files: &[(&str, Choice)] = match choice {
                    Choice::Bulk if mode == "inspectors" => &[
                        ("texture-demo.png", Choice::Texture),
                        ("material-demo.gltf", Choice::Material),
                        ("animation-demo.bvh", Choice::Animation),
                        ("animation-demo.anim", Choice::Animation),
                        ("sound-demo.wav", Choice::Sound),
                        ("mesh-demo.dae", Choice::Mesh),
                        ("texture-demo.png", Choice::Local),
                        ("material-demo.gltf", Choice::Local),
                        ("mesh-demo.dae", Choice::Local),
                    ],
                    Choice::Texture if quick => &[("texture-demo.png", Choice::Texture), ("texture-demo.png", Choice::Texture)],
                    Choice::Texture => &[("texture-demo.png", Choice::Texture)],
                    Choice::Material => &[("material-demo.gltf", Choice::Material)],
                    Choice::Mesh if mode == "mesh-multiple" => &[("mesh-multiple.dae", Choice::Mesh)],
                    Choice::Mesh => &[("mesh-demo.dae", Choice::Mesh)],
                    Choice::Animation if mode == "animation-custom" => &[("tail-preview.anim", Choice::Animation)],
                    Choice::Animation if mode == "animation-native-metadata" => &[("animation-demo.anim", Choice::Animation)],
                    Choice::Animation => &[
                        ("animation-demo.bvh", Choice::Animation),
                        ("animation-demo.anim", Choice::Animation),
                    ],
                    Choice::Sound => &[("sound-demo.wav", Choice::Sound)],
                    Choice::Bulk if mode.starts_with("unified") => &[
                        ("mesh-demo.dae", Choice::Bulk),
                        ("texture-demo.png", Choice::Bulk),
                        ("sound-demo.wav", Choice::Bulk),
                        ("animation-demo.bvh", Choice::Bulk),
                        ("material-demo.gltf", Choice::Bulk),
                    ],
                    Choice::Bulk if matches!(mode.as_str(), "bulk-mesh-denied" | "bulk-mesh-refused") => {
                        &[("mesh-demo.dae", Choice::Bulk), ("texture-demo.png", Choice::Bulk)]
                    }
                    Choice::Local if local_mesh => &[("mesh-demo.dae", Choice::Local)],
                    Choice::Local if mode.starts_with("local-material") => &[("material-demo.gltf", Choice::Local)],
                    Choice::Local if mode.starts_with("local-texture") => &[("texture-demo.png", Choice::Local)],
                    Choice::Local => &[
                        ("texture-demo.png", Choice::Local),
                        ("material-demo.gltf", Choice::Local),
                        ("mesh-demo.dae", Choice::Local),
                    ],
                    _ => &[
                        ("texture-demo.png", Choice::Bulk),
                        ("material-demo.gltf", Choice::Bulk),
                        ("animation-demo.anim", Choice::Bulk),
                        ("sound-demo.wav", Choice::Bulk),
                        ("mesh-demo.dae", Choice::Bulk),
                    ],
                };
                let paths: Vec<_> = if let Some(path) = external {
                    vec![(path, choice)]
                } else {
                    files.iter().map(|(name, loader)| (root.join(name), *loader)).collect()
                };
                let mut entries = Vec::new();
                for (path, loader) in paths {
                    match files::load(
                        &path,
                        loader,
                        prefs.texture(),
                        30,
                        &prefs,
                        choice == Choice::Local || loader == Choice::Local,
                    ) {
                        Ok(mut loaded) => {
                            if mode == "animation-custom" {
                                let avatars = crate::scene::avatar::AvatarLibrary::load();
                                for entry in &mut loaded {
                                    wake.data_mut(|data| data.insert_temp(egui::Id::unique(("animation_model_list_open", entry.id)), true));
                                    match animation_model::load(root.join("tail-preview.dae"), prefs.mesh_model_limit, &avatars) {
                                        Ok(model) => {
                                            // Feed the ordinary completion path after Loaded so the
                                            // synthetic source exercises the saved model selector too.
                                            animation_models.push(model);
                                        }
                                        Err(error) => entry.animation_model.error = Some(error),
                                    }
                                }
                            }
                            if mode == "mesh-colors"
                                && let Some(entry) = loaded.first()
                            {
                                wake.data_mut(|data| data.insert_temp(egui::Id::unique(("import_preview_colors_open", entry.id)), true));
                            }
                            if mode == "sound-spectrum"
                                && let Some(entry) = loaded.first()
                            {
                                // the preview card's Spectrum tab
                                wake.data_mut(|data| data.insert_temp(egui::Id::unique(("sound_preview_view", entry.id)), 1_usize));
                            }
                            if mode == "sound-split" {
                                for entry in &mut loaded {
                                    entry.sound.options = sound::Options {
                                        gain: 0.8,
                                        start: 0.25,
                                        end: Some(5.5),
                                        segment: Some(2.0),
                                        ..Default::default()
                                    };
                                }
                            }
                            if mode == "material-cube" {
                                for entry in &mut loaded {
                                    entry.material_shape = preview::MaterialShape::Cube;
                                }
                            }
                            if matches!(
                                mode.as_str(),
                                "material-maps" | "material-texture-zoom" | "material-loading" | "material-confirm"
                            ) {
                                for entry in &mut loaded {
                                    if let Some(Source::Material { images, .. }) = &mut entry.source {
                                        for slot in 1..4 {
                                            images[slot] = images[0].clone();
                                        }
                                    }
                                }
                            }
                            if mode == "material-texture-zoom" {
                                // The ordinary UI reads this one-shot request after Loaded arrives.
                                if let Some(entry) = loaded.first() {
                                    wake.data_mut(|data| {
                                        data.insert_temp(egui::Id::unique("import_demo_zoom"), (entry.id, 0usize));
                                    });
                                }
                            }
                            if mode.starts_with("mesh-priced") {
                                // handed in once the first folder sync has run,
                                // which drops a quote as a real load does
                                let priced: Vec<(Uuid, String)> = loaded
                                    .iter_mut()
                                    .filter_map(|entry| {
                                        let Some(Source::Mesh(draft)) = &mut entry.source else {
                                            return None;
                                        };
                                        if mode == "mesh-priced-physics" {
                                            // the High level as its collision shape
                                            draft.options.physics_source = 3;
                                        }
                                        Some((entry.id, mode.clone()))
                                    })
                                    .collect();
                                wake.data_mut(|data| data.insert_temp(egui::Id::unique("import_demo_quote"), priced));
                            }
                            if mode == "mesh-low" {
                                for entry in &mut loaded {
                                    if let Some(Source::Mesh(draft)) = &mut entry.source {
                                        draft.preview_lod = 0;
                                    }
                                }
                            }
                            if mode == "mesh-normals" {
                                for entry in &mut loaded {
                                    if let Some(Source::Mesh(draft)) = &mut entry.source {
                                        draft.options.normals = true;
                                        draft.options.crease = 105.0;
                                    }
                                }
                            }
                            if matches!(mode.as_str(), "mesh-physics" | "mesh-degenerate") {
                                for entry in &mut loaded {
                                    if let Some(Source::Mesh(draft)) = &mut entry.source {
                                        draft.options.physics_source = 3;
                                        draft.preview_physics = true;
                                        entry.view.edges = true;
                                        if mode == "mesh-degenerate" {
                                            let scene = Arc::make_mut(&mut draft.scene);
                                            let face = &mut scene.models[0].faces[0];
                                            face.vertices[1].position = face.vertices[2].position;
                                        }
                                    }
                                }
                            }
                            if matches!(
                                mode.as_str(),
                                "mesh-options" | "mesh-avatar" | "mesh-avatar-rigged" | "mesh-avatar-joints" | "mesh-journal"
                            ) {
                                for entry in &mut loaded {
                                    if matches!(mode.as_str(), "mesh-avatar-rigged" | "mesh-avatar-joints")
                                        && let Some(Source::Mesh(draft)) = &mut entry.source
                                    {
                                        let scene = Arc::make_mut(&mut draft.scene);
                                        for model in &mut scene.models {
                                            model.skin = Some(aurora_assets::import_mesh::Skin {
                                                names: vec!["mPelvis".into()],
                                                inverse_bind: vec![glam::Mat4::IDENTITY],
                                                alternate_bind: vec![glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, 0.02))],
                                                bind_shape: glam::Mat4::IDENTITY,
                                                pelvis_offset: 0.0,
                                            });
                                            for vertex in model.faces.iter_mut().flat_map(|f| &mut f.vertices) {
                                                vertex.joints = [0; 4];
                                                vertex.weights = [1.0, 0.0, 0.0, 0.0];
                                            }
                                        }
                                        draft.inspector = mesh::inspector::Inspector::new(&draft.scene);
                                        draft.options.skin = true;
                                        draft.options.joints = true;
                                        draft.show_overrides = true;
                                        draft.preview_weights = true;
                                        // Rig preview, on by default, off in the plain rigged mode
                                        draft.show_joints = mode == "mesh-avatar-joints";
                                    }
                                    let section = match mode.as_str() {
                                        "mesh-options" => 2usize,
                                        "mesh-journal" => 4,
                                        _ => 3,
                                    };
                                    wake.data_mut(|d| d.insert_temp(egui::Id::unique(("mesh_section", entry.id)), section));
                                }
                            }
                            entries.append(&mut loaded);
                        }
                        Err(error) => entries.push(Entry::new(path, Err(files::load_error(error)), prefs.texture())),
                    }
                }
                if choice == Choice::Local {
                    files::localize(&mut entries, &prefs);
                }
                entries
            }
            Err(error) => vec![Entry::new(root, Err(error), prefs.texture())],
        };
        let _ = tx.send(Worker::Loaded(request, entries));
        for model in animation_models {
            let _ = tx.send(Worker::AnimationModel(0, Some(Ok(model))));
        }
        wake.request_repaint();
    });
}

/// Gives the `mesh-priced` scenarios their made-up price answer, once the
/// entries are in the queue and their folders are set.
pub(super) fn apply_quotes(ctx: &egui::Context, entries: &mut [Entry]) {
    let Some(priced) = ctx.data_mut(|data| data.remove_temp::<Vec<(Uuid, String)>>(egui::Id::unique("import_demo_quote"))) else {
        return;
    };
    for (id, mode) in priced {
        if let Some(entry) = entries.iter_mut().find(|entry| entry.id == id)
            && let Some(Source::Mesh(draft)) = &mut entry.source
        {
            draft.quote = Some(demo_quote(&mode));
            draft.quoted_at = Some(std::time::Instant::now());
        }
    }
}

/// A made-up price answer for the Land impact card, shaped like Second
/// Life's (the weights and the level bytes of `streaming_params`): the
/// download weight sets it (`mesh-priced`, mostly the Lowest level), the
/// physics weight (`mesh-priced-physics`) or the server weight
/// (`mesh-priced-server`). The demo's own figures, owned by no one.
fn demo_quote(mode: &str) -> aurora_net::inventory::mesh_upload::Quote {
    let (download, physics, server) = match mode {
        "mesh-priced-physics" => (0.62, 2.31, 0.5),
        "mesh-priced-server" => (0.21, 0.18, 0.5),
        _ => (1.42, 0.36, 0.5),
    };
    let mut data = aurora_llsd::Llsd::new_map();
    data.insert("model_streaming_cost", aurora_llsd::Llsd::Real(download));
    data.insert("physics_cost", aurora_llsd::Llsd::Real(physics));
    data.insert("simulation_cost", aurora_llsd::Llsd::Real(server));
    data.insert("resource_cost", aurora_llsd::Llsd::Real(download.max(physics).max(server)));
    let mut params = aurora_llsd::Llsd::new_map();
    for (key, bytes) in [
        ("high_lod", 40_000),
        ("medium_lod", 12_000),
        ("low_lod", 6_000),
        ("lowest_lod", 3_000),
    ] {
        params.insert(key, aurora_llsd::Llsd::Integer(bytes));
    }
    data.insert("streaming_params", params);
    aurora_net::inventory::mesh_upload::Quote {
        token: Uuid::new_v4(),
        cost: 15,
        data,
    }
}

/// A kit as a texturing tool leaves it: a dress with its level files and
/// its maps side by side (base colour, normal, roughness, metallic), and a
/// sound and an animation beside them. The maps make one material.
fn kit_fixtures(root: &Path, prefs: &Preferences) -> Result<Vec<Entry>, String> {
    let kit = root.join("Spring dress");
    std::fs::create_dir_all(&kit).map_err(|e| e.to_string())?;
    let save = |name: &str, image: image::RgbImage| image.save(kit.join(name)).map_err(|e| e.to_string());
    std::fs::copy(root.join("texture-demo.png"), kit.join("Dress_BaseColor.png")).map_err(|e| e.to_string())?;
    save(
        "Dress_Normal.png",
        image::RgbImage::from_fn(128, 128, |x, y| {
            let wave = ((x as f32 * 0.3).sin() * 40.0) as i32;
            image::Rgb([(128 + wave) as u8, (128 + ((y as f32 * 0.3).cos() * 40.0) as i32) as u8, 255])
        }),
    )?;
    save(
        "Dress_Roughness.png",
        image::RgbImage::from_fn(128, 128, |x, _| image::Rgb([(90 + x / 2) as u8; 3])),
    )?;
    save("Dress_Metallic.png", image::RgbImage::from_pixel(128, 128, image::Rgb([0; 3])))?;
    std::fs::copy(root.join("mesh-demo.dae"), kit.join("Dress.dae")).map_err(|e| e.to_string())?;
    for suffix in prefs
        .mesh_suffixes
        .iter()
        .enumerate()
        .filter_map(|(level, suffix)| (level != 3 && level != 4).then_some(suffix))
    {
        if !suffix.is_empty() && !suffix.contains(['/', '\\', ':']) {
            std::fs::write(kit.join(format!("Dress_{suffix}.dae")), DAE).map_err(|error| error.to_string())?;
        }
    }
    std::fs::copy(root.join("sound-demo.wav"), kit.join("Rustle.wav")).map_err(|e| e.to_string())?;
    std::fs::copy(root.join("animation-demo.anim"), kit.join("Twirl.anim")).map_err(|e| e.to_string())?;
    Ok(files::load_folder(&kit, prefs, prefs.texture(), 30))
}

fn folder_fixtures(root: &Path, prefs: &Preferences) -> Result<Vec<Entry>, String> {
    if let Some(folder) = std::env::var_os("AURORA_DEMO_IMPORT_FILE").map(PathBuf::from)
        && folder.is_dir()
    {
        return Ok(files::load_folder(&folder, prefs, prefs.texture(), 30));
    }
    fixtures(root)?;
    if std::env::var("AURORA_DEMO_IMPORTS").is_ok_and(|mode| mode == "folders-kit") {
        return kit_fixtures(root, prefs);
    }
    let pack = root.join("Creator Pack");
    for directory in ["Coat/Empty", "Hat", "Animations", "Sounds"] {
        std::fs::create_dir_all(pack.join(directory)).map_err(|e| e.to_string())?;
    }
    for (from, to) in [
        ("texture-demo.png", "Coat/Fabric.png"),
        ("texture-demo.png", "Hat/Fabric.png"),
        ("mesh-demo.dae", "Coat/Coat.dae"),
        ("animation-demo.anim", "Animations/Idle.anim"),
        ("sound-demo.wav", "Sounds/Bell.wav"),
    ] {
        std::fs::copy(root.join(from), pack.join(to)).map_err(|e| e.to_string())?;
    }
    std::fs::write(pack.join("Readme.txt"), b"Not an uploadable asset").map_err(|e| e.to_string())?;
    for suffix in prefs
        .mesh_suffixes
        .iter()
        .enumerate()
        .filter_map(|(level, suffix)| (level != 3).then_some(suffix))
    {
        if !suffix.is_empty() && !suffix.contains(['/', '\\', ':']) {
            std::fs::write(pack.join(format!("Coat/Coat_{suffix}.dae")), DAE).map_err(|error| error.to_string())?;
        }
    }
    let entries = files::load_folder(&pack, prefs, prefs.texture(), 30);
    Ok(entries)
}
