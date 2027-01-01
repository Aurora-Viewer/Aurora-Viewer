use super::*;

const VIEW: egui::Rect = egui::Rect {
    min: egui::pos2(0.0, 100.0),
    max: egui::pos2(220.0, 300.0),
};

fn waiting(n: u128, kind: Kind, y: f32) -> Waiting {
    Waiting {
        id: Uuid::from_u128(n),
        kind,
        name: format!("Name{n}"),
        rect: egui::Rect::from_center_size(egui::pos2(110.0, y), egui::vec2(220.0, 44.0)),
    }
}

/// An entry counts once more than half of it is out, on its side only.
#[test]
fn an_entry_waits_on_the_side_it_left() {
    for (y, above, below) in [
        (200.0, false, false),
        (101.0, false, false),
        (99.0, true, false),
        (299.0, false, false),
        (301.0, false, true),
    ] {
        let w = [waiting(1, Kind::Private, y)];
        assert_eq!(pill(&w, VIEW, Side::Above).is_some(), above, "{y}");
        assert_eq!(pill(&w, VIEW, Side::Below).is_some(), below, "{y}");
    }
}

/// One conversation is named, whatever its kind; a private message is named
/// before the groups that wait with it, even nearer ones; several private
/// messages are counted, and a click goes to the nearest of them.
#[test]
fn a_private_message_comes_before_the_groups() {
    let one = [waiting(1, Kind::Group, 400.0)];
    let p = pill(&one, VIEW, Side::Below).unwrap();
    assert_eq!((p.named, p.count), (Some((Kind::Group, "Name1".into())), 1));

    let mixed = [
        waiting(1, Kind::Group, 400.0),
        waiting(2, Kind::Private, 600.0),
        waiting(3, Kind::Conference, 500.0),
    ];
    let p = pill(&mixed, VIEW, Side::Below).unwrap();
    assert_eq!(p.target, Uuid::from_u128(2));
    assert_eq!((p.named, p.count), (Some((Kind::Private, "Name2".into())), 3));
    assert_eq!(p.names, ["Name1", "Name3", "Name2"], "from the nearest");

    let groups = [waiting(1, Kind::Group, 500.0), waiting(2, Kind::Group, 400.0)];
    let p = pill(&groups, VIEW, Side::Below).unwrap();
    assert_eq!((p.target, p.named, p.count), (Uuid::from_u128(2), None, 2));

    let several = [
        waiting(1, Kind::Private, -300.0),
        waiting(2, Kind::Private, -100.0),
        waiting(3, Kind::Group, 50.0),
    ];
    let p = pill(&several, VIEW, Side::Above).unwrap();
    assert_eq!((p.target, p.named, p.count), (Uuid::from_u128(2), None, 3));
}
