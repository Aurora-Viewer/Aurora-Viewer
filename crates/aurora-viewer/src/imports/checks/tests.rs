use super::*;
use aurora_assets::{
    JointMotion,
    anim::{PosKey, RotKey},
};
use glam::{Quat, Vec3};

fn prices() -> Prices {
    Prices {
        texture: Some(10),
        large_texture: Some(40),
        sound: Some(10),
        animation: Some(10),
    }
}

fn sound(mono: Vec<f32>) -> Entry {
    Entry::new(
        "Creak.wav".into(),
        Ok(Source::Sound(Arc::new(Sound {
            source_channels: 2,
            source_bits: Some(16),
            mono,
        }))),
        Default::default(),
    )
}

fn kinds(entry: &Entry) -> Vec<Kind> {
    open(entry, 30, &prices()).iter().map(|check| check.kind).collect()
}

/// One second of silence, then a second of a tone at `level`.
fn late_tone(level: f32) -> Vec<f32> {
    let mut mono = vec![0.0; 44100];
    mono.extend((0..44100).map(|i| level * (i as f32 * 0.05).sin()));
    mono
}

#[test]
fn silence_is_measured_at_both_ends_and_ignored_when_all_silent() {
    let peaks = [0.0, 0.0, 0.5, 0.5, 0.0];
    assert!((leading_silence(&peaks, 5.0) - 2.0).abs() < 1e-6);
    assert!((trailing_silence(&peaks, 5.0) - 1.0).abs() < 1e-6);
    assert_eq!(leading_silence(&[0.0; 4], 4.0), 0.0, "a silent file has nothing to keep");
    assert_eq!(trailing_silence(&[], 4.0), 0.0);
}

#[test]
fn a_silent_start_is_trimmed_and_undone() {
    let mut entry = sound(late_tone(0.5));
    assert!(kinds(&entry).contains(&Kind::SilenceStart));
    let check = open(&entry, 30, &prices())
        .into_iter()
        .find(|check| check.kind == Kind::SilenceStart)
        .expect("silence");
    assert!((check.value - 1.0).abs() < 0.01, "one second of silence: {}", check.value);
    let mut actions = Vec::new();
    fix(&mut entry, check, false, &mut actions);
    assert!((entry.sound.options.start - check.value).abs() < 1e-6);
    assert!(matches!(actions.as_slice(), [ui::Action::Play(_, false)]));
    assert!(!kinds(&entry).contains(&Kind::SilenceStart), "fixed: no longer asks");
    undo(&mut entry, Kind::SilenceStart, false, &mut actions);
    assert_eq!(entry.sound.options.start, 0.0);
    assert!(kinds(&entry).contains(&Kind::SilenceStart), "undone: asks again");
}

#[test]
fn a_sound_too_long_for_one_is_cut_into_pieces_and_leave_it_holds() {
    let mut entry = sound(vec![0.3; 44100 * 40]);
    assert!(kinds(&entry).contains(&Kind::TooLong));
    entry.checks.skipped.push(Kind::TooLong);
    assert!(!kinds(&entry).contains(&Kind::TooLong), "left as it is");
    undo(&mut entry, Kind::TooLong, false, &mut Vec::new());
    let check = open(&entry, 30, &prices())
        .into_iter()
        .find(|check| check.kind == Kind::TooLong)
        .expect("asks again after Undo");
    fix(&mut entry, check, false, &mut Vec::new());
    assert_eq!(entry.sound.options.segment, Some(30.0));
}

#[test]
fn a_fix_reverted_in_the_cards_asks_again() {
    let mut entry = sound(late_tone(0.5));
    let check = open(&entry, 30, &prices())[0];
    fix(&mut entry, check, false, &mut Vec::new());
    entry.sound.options.start = 0.0;
    let detected = detect(&entry, 30, &prices());
    forget_reverted(&mut entry, &detected);
    assert!(entry.checks.fixed.is_empty());
    assert!(kinds(&entry).contains(&Kind::SilenceStart));
}

#[test]
fn a_large_texture_suggests_the_smaller_fee_only_when_it_costs_more() {
    let mut entry = Entry::new(
        "Wall.png".into(),
        Ok(Source::Texture(crate::imports::tests::image(2048, 2048))),
        Default::default(),
    );
    entry.image_size_limit = ImageSizeLimit::Size2048;
    entry.sync_image_size(false);
    let check = open(&entry, 30, &prices())
        .into_iter()
        .find(|check| check.kind == Kind::LargeTexture)
        .expect("large");
    assert_eq!(check.value, 30.0, "the fee saved");
    let same = Prices {
        large_texture: Some(10),
        ..prices()
    };
    assert!(open(&entry, 30, &same).is_empty(), "no saving, no tip");
    fix(&mut entry, check, false, &mut Vec::new());
    assert_eq!(entry.image_size_limit, ImageSizeLimit::Size1024);
    assert_eq!((entry.options.max_width, entry.options.max_height), (1024, 1024));
    undo(&mut entry, Kind::LargeTexture, false, &mut Vec::new());
    assert_eq!(entry.image_size_limit, ImageSizeLimit::Size2048);
}

#[test]
fn a_material_that_blends_nothing_is_made_opaque() {
    let value = PbrMaterial {
        alpha_mode: aurora_assets::AlphaMode::Blend,
        ..Default::default()
    };
    let mut entry = Entry::new(
        "Fabric.gltf".into(),
        Ok(Source::Material {
            value,
            images: Box::new([None, None, None, None]),
        }),
        Default::default(),
    );
    let check = open(&entry, 30, &prices())[0];
    assert_eq!(check.kind, Kind::BlendWithoutAlpha);
    fix(&mut entry, check, false, &mut Vec::new());
    let Some(Source::Material { value, .. }) = &mut entry.source else {
        panic!("material")
    };
    assert_eq!(value.alpha_mode, aurora_assets::AlphaMode::Opaque);
    value.alpha_mode = aurora_assets::AlphaMode::Blend;
    value.base_color_factor[3] = 0.5;
    assert!(
        !detect(&entry, 30, &prices())
            .iter()
            .any(|check| check.kind == Kind::BlendWithoutAlpha),
        "a see-through tint has something to blend"
    );
}

fn swing(end: Quat) -> Animation {
    Animation {
        base_priority: 2,
        duration: 2.0,
        emote_name: String::new(),
        loop_in: 0.0,
        loop_out: 2.0,
        looping: false,
        ends_after: None,
        ease_in: 0.3,
        ease_out: 0.3,
        hand_pose: 1,
        joints: vec![JointMotion {
            joint_name: "mShoulderLeft".into(),
            priority: 2,
            rot_keys: vec![
                RotKey {
                    time: 0.0,
                    rotation: Quat::IDENTITY,
                },
                RotKey {
                    time: 1.0,
                    rotation: Quat::from_rotation_z(0.8),
                },
                RotKey { time: 2.0, rotation: end },
            ],
            pos_keys: vec![PosKey {
                time: 0.0,
                position: Vec3::ZERO,
            }],
        }],
    }
}

#[test]
fn an_animation_that_ends_where_it_starts_looks_like_a_loop() {
    assert!(looks_like_loop(&swing(Quat::IDENTITY)));
    assert!(!looks_like_loop(&swing(Quat::from_rotation_z(0.8))), "ends elsewhere");
    let mut still = swing(Quat::IDENTITY);
    still.joints[0].rot_keys[1].rotation = Quat::IDENTITY;
    assert!(!looks_like_loop(&still), "nothing moves: nothing to loop");
}

#[test]
fn loop_it_sets_the_whole_length_and_undo_puts_it_back() {
    let animation = swing(Quat::IDENTITY);
    let mut entry = Entry::new(
        "Wave.anim".into(),
        Ok(Source::Animation {
            bytes: Arc::new(Vec::new()),
            animation: Arc::new(animation),
            bvh: None,
        }),
        Default::default(),
    );
    let check = open(&entry, 30, &prices())[0];
    assert_eq!(check.kind, Kind::LooksLikeLoop);
    fix(&mut entry, check, false, &mut Vec::new());
    let Some(Source::Animation { animation, .. }) = &entry.source else {
        panic!("animation")
    };
    assert!(animation.looping && animation.loop_in == 0.0 && animation.loop_out == 2.0);
    assert!(open(&entry, 30, &prices()).is_empty());
    undo(&mut entry, Kind::LooksLikeLoop, false, &mut Vec::new());
    let Some(Source::Animation { animation, .. }) = &entry.source else {
        panic!("animation")
    };
    assert!(!animation.looping);
}

#[test]
fn chips_say_what_was_set_on_its_own() {
    let entry = sound(late_tone(0.5));
    assert_eq!(chips(&entry), vec![aurora_i18n::tr!("import-set-mono").to_owned()]);
    let texture = Entry::new(
        "Wall.png".into(),
        Ok(Source::Texture(crate::imports::tests::image(1500, 900))),
        Default::default(),
    );
    assert!(
        chips(&texture).iter().any(|chip| chip.contains("1024") && chip.contains("512")),
        "1500 × 900 goes up as 1024 × 512: {:?}",
        chips(&texture)
    );
}

/// A mesh whose prepared collision shape holds `bad` degenerate triangles.
fn mesh_with_bad_collision(bad: usize) -> Entry {
    let mut draft = mesh::Draft::new(Default::default(), HashMap::new());
    draft.prepared = Some(Arc::new(mesh::Prepared {
        lods: Vec::new(),
        physics: Vec::new(),
        hulls: Vec::new(),
        degenerate_triangles: bad,
    }));
    Entry::new("collision.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default())
}

#[test]
fn bad_collision_triangles_are_a_tip_that_cannot_be_left() {
    let entry = mesh_with_bad_collision(0);
    assert!(!kinds(&entry).contains(&Kind::BadCollision), "a clean collision shape says nothing");
    let mut entry = mesh_with_bad_collision(3);
    let check = open(&entry, 30, &prices())
        .into_iter()
        .find(|check| check.kind == Kind::BadCollision)
        .expect("bad triangles");
    assert_eq!(check.value, 3.0, "the count its words use");
    assert!(Kind::BadCollision.blocks());
    // left by any path, it still asks: the price waits for it
    entry.checks.skipped.push(Kind::BadCollision);
    assert!(kinds(&entry).contains(&Kind::BadCollision));
}

#[test]
fn bad_collision_takes_exact_fit_and_undo_puts_it_back() {
    let mut entry = mesh_with_bad_collision(2);
    let check = open(&entry, 30, &prices())
        .into_iter()
        .find(|check| check.kind == Kind::BadCollision)
        .expect("bad triangles");
    fix(&mut entry, check, false, &mut Vec::new());
    let Some(Source::Mesh(draft)) = &entry.source else { panic!("mesh") };
    assert!(draft.options.decompose, "Exact fit, the footer's repair");
    assert!(draft.preview_physics, "the collision shape is shown");
    assert!(draft.prepared.is_none(), "the shape is made again");
    assert!(!kinds(&entry).contains(&Kind::BadCollision), "fixed while it is made again");
    undo(&mut entry, Kind::BadCollision, false, &mut Vec::new());
    let Some(Source::Mesh(draft)) = &entry.source else { panic!("mesh") };
    assert!(!draft.options.decompose);
}

/// The start is not offered past the end chosen: the range would be empty.
#[test]
fn a_silent_start_is_not_offered_past_the_end_chosen() {
    let mut entry = sound(late_tone(0.5));
    entry.sound.options.end = Some(0.5);
    assert!(!kinds(&entry).contains(&Kind::SilenceStart));
    entry.sound.options.end = Some(1.5);
    assert!(kinds(&entry).contains(&Kind::SilenceStart), "the end keeps the tone: offered");
}
