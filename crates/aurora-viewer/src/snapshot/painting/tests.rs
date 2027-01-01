use super::*;

fn at(x: f64) -> DVec3 {
    DVec3::new(256_000.0 + x, 256_128.0, 25.0)
}

/// A painting with `n` strokes of 10 cm.
fn painted(n: usize) -> Painting {
    let mut p = Painting::default();
    for k in 0..n {
        assert!(p.begin(Brush::default(), at(k as f64), at(0.0)));
        p.extend(at(k as f64 + 0.1));
        p.end();
    }
    p
}

#[test]
fn a_new_brush_is_a_two_centimetre_orb_of_daylight() {
    let mut b = Brush::default();
    assert_eq!((b.kind, b.trail), (BrushKind::Orb, true));
    assert_eq!(b.tint, Tint::Kelvin(5500.0));
    // (the light softer than its trail: at 1 it burns the skin it passes)
    assert_eq!((b.brightness, b.trail_brightness), (0.3, 1.0));
    assert_eq!((b.width, b.reach, b.depth), (0.02, 3.0, 0.0));
    b.set_kind(BrushKind::Torch);
    assert_eq!((b.kind, b.trail), (BrushKind::Torch, false));
    b.trail = true;
    b.set_kind(BrushKind::Torch);
    assert!(b.trail, "the same kind again changes nothing");
    b.trail = false;
    b.set_kind(BrushKind::Orb);
    assert_eq!((b.kind, b.trail), (BrushKind::Orb, true));
}

#[test]
fn a_brush_from_a_damaged_file_is_brought_back() {
    for v in [f32::NAN, f32::INFINITY, -1.0e9, 1.0e9] {
        let mut b = Brush {
            tint: Tint::Kelvin(v),
            brightness: v,
            trail_brightness: v,
            width: v,
            reach: v,
            depth: v,
            ..Default::default()
        };
        b.sanitize();
        assert!(BRIGHTNESS.contains(&b.brightness), "{v}: {b:?}");
        // (a studio light goes below zero; a painted one is added to the picture)
        assert!(b.brightness >= 0.0, "{v}: {b:?}");
        assert!(TRAIL_BRIGHTNESS.contains(&b.trail_brightness), "{v}: {b:?}");
        assert!(WIDTH.contains(&b.width), "{v}: {b:?}");
        assert!(REACH.contains(&b.reach), "{v}: {b:?}");
        assert!(DEPTH.contains(&b.depth), "{v}: {b:?}");
        assert!(
            matches!(b.tint, Tint::Kelvin(k) if super::super::placed_lights::KELVIN.contains(&k)),
            "{v}: {b:?}"
        );
    }
    let mut b = Brush::default();
    b.sanitize();
    assert_eq!(b, Brush::default());
}

#[test]
fn a_stroke_keeps_where_the_hand_went() {
    let mut p = Painting::default();
    assert!(p.begin(Brush::default(), at(0.0), at(5.0)));
    assert!(p.drawing());
    p.extend(at(0.001));
    p.extend(at(0.1));
    p.extend(DVec3::NAN);
    p.extend(at(0.2));
    p.end();
    assert!(!p.drawing());
    let s = &p.strokes()[0];
    assert_eq!(
        &*s.path,
        &[at(0.0), at(0.1), at(0.2)],
        "a hand at rest adds nothing, nor a place that is none"
    );
    assert_eq!(s.aim, at(5.0));
    // (no stroke begins nowhere)
    assert!(!p.begin(Brush::default(), DVec3::NAN, at(0.0)));
    assert!(!p.drawing());
}

#[test]
fn undo_takes_the_last_stroke_and_redo_gives_it_back() {
    let mut p = painted(2);
    let both = p.strokes().to_vec();
    assert!(p.undo());
    assert_eq!(p.strokes(), &both[..1]);
    assert!(p.redo());
    assert_eq!(p.strokes(), both);
    assert!(!p.redo());
    assert!(p.undo() && p.undo());
    assert!(p.strokes().is_empty());
    assert!(!p.undo());
    // a new stroke: what was taken back is gone
    p.begin(Brush::default(), at(9.0), at(0.0));
    p.end();
    assert!(!p.redo());
    assert_eq!(p.strokes().len(), 1);
    assert!(!both.iter().any(|s| s.id == p.strokes()[0].id), "an id is given once");
}

#[test]
fn no_way_back_while_a_stroke_is_drawn() {
    let mut p = painted(1);
    p.begin(Brush::default(), at(3.0), at(0.0));
    assert!(!p.undo() && !p.redo());
    assert_eq!(p.strokes().len(), 2);
}

#[test]
fn dragging_a_slider_is_one_undo_step() {
    let mut p = painted(1);
    let id = p.strokes()[0].id;
    for k in 0..30 {
        let brush = Brush {
            width: 0.02 + k as f32 * 0.001,
            ..Default::default()
        };
        p.edit(id, brush);
    }
    p.edit_done();
    assert!(p.strokes()[0].brush.width > 0.04);
    assert!(p.undo());
    assert_eq!(p.strokes()[0].brush, Brush::default());
    // two drags, two steps
    p.edit(
        id,
        Brush {
            reach: 5.0,
            ..Default::default()
        },
    );
    p.edit_done();
    p.edit(
        id,
        Brush {
            reach: 6.0,
            ..Default::default()
        },
    );
    p.edit_done();
    assert!(p.undo());
    assert_eq!(p.strokes()[0].brush.reach, 5.0);
}

#[test]
fn growing_or_adding_a_stroke_keeps_the_revision() {
    let mut p = painted(1);
    let revision = p.revision();
    p.begin(Brush::default(), at(3.0), at(0.0));
    p.extend(at(3.5));
    p.end();
    assert_eq!(p.revision(), revision);
    let id = p.strokes()[0].id;
    let mut last = revision;
    let mut changed = |p: &Painting, what: &str| {
        assert_ne!(p.revision(), last, "{what}");
        last = p.revision();
    };
    p.edit(
        id,
        Brush {
            reach: 5.0,
            ..Default::default()
        },
    );
    changed(&p, "edit");
    p.set_hidden(id, true);
    changed(&p, "hide");
    p.remove(id);
    changed(&p, "remove");
    p.undo();
    changed(&p, "undo");
    p.redo();
    changed(&p, "redo");
    p.clear();
    changed(&p, "clear");
    assert!(p.strokes().is_empty());
}

#[test]
fn what_changes_nothing_is_no_step() {
    let mut p = painted(1);
    let (id, revision) = (p.strokes()[0].id, p.revision());
    p.edit(id, Brush::default());
    p.set_hidden(id, false);
    p.remove(id + 100);
    p.edit(
        id + 100,
        Brush {
            reach: 5.0,
            ..Default::default()
        },
    );
    assert_eq!(p.revision(), revision);
    assert!(p.undo());
    assert!(p.strokes().is_empty(), "the one step was the stroke itself");
    p.clear();
    assert!(!p.undo());
}

#[test]
fn the_sixty_fifth_stroke_is_refused() {
    let mut p = painted(MAX_STROKES);
    assert_eq!(MAX_STROKES, 64);
    assert!(!p.begin(Brush::default(), at(0.0), at(0.0)));
    assert!(!p.drawing());
    p.remove(p.strokes()[0].id);
    assert!(p.begin(Brush::default(), at(0.0), at(0.0)));
}

#[test]
fn the_selection_follows_the_strokes() {
    let mut p = painted(2);
    let id = p.strokes()[1].id;
    p.select(Some(id));
    assert_eq!(p.selected(), Some(id));
    p.select(Some(id + 100));
    assert_eq!(p.selected(), None);
    p.select(Some(id));
    p.undo();
    assert_eq!(p.selected(), None, "its stroke is gone");
    p.redo();
    p.select(Some(id));
    p.begin(Brush::default(), at(5.0), at(0.0));
    assert_eq!(p.selected(), None, "a new stroke has the brush's settings, which the rows show");
}

#[test]
fn another_place_forgets_everything() {
    let mut p = painted(3);
    p.begin(Brush::default(), at(5.0), at(0.0));
    p.forget();
    assert!(p.strokes().is_empty() && !p.drawing());
    assert!(!p.undo() && !p.redo());
}
