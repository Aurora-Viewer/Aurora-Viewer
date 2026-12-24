//! AURORA_DEMO_GIFT=1: a gift in the middle of the view
//! (`ui::gift_moment`), turned on for the run without saving it. The
//! nearest resident of the plaza gives something with a picture at
//! `FIRST_AT`. `far`: the giver is not around, the spark comes from the
//! edge of the screen. `plain`: the gift has no picture. `several`: two
//! more come while the first is open. `accept`, `later`, `decline` and
//! `all` (with two more gifts) answer at `ANSWER_AT`, `decline` once
//! more 120 frames later, to the question. `look`: the details of
//! the gift show as if the pointer were on it. `sent`: we give to that
//! resident at `FIRST_AT`, who keeps it at `KEPT_AT`; `sent-again`: one
//! after another, every `AGAIN` frames, to watch its light wind around
//! them (`AURORA_DEMO_CAMERA=zoom-resident`: from near). `plain-light`
//! leaves the light Aurora's colours and off the world.

use aurora_net::NetEvent;
use aurora_net::inventory::InvItem;
use uuid::Uuid;

pub fn mode() -> Option<String> {
    std::env::var("AURORA_DEMO_GIFT").ok().filter(|m| !m.is_empty() && m != "0")
}

/// AURORA_TEST_GIFT_LIGHT: F8 plays the light of a gift, on the grid too.
pub fn by_key() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("AURORA_TEST_GIFT_LIGHT").is_ok_and(|v| v == "1"));
    *ON
}

pub const FIRST_AT: u64 = 700;
const MORE_AT: [u64; 2] = [960, 1000];
pub const ANSWER_AT: u64 = 1300;
pub const KEPT_AT: u64 = 900;
/// `sent-again`: the frames from one to the next.
pub const AGAIN: u64 = 330;

/// Someone who is not in the plaza ("Nova ♪", `demo_friend_prompt.rs`).
const FAR: Uuid = Uuid::from_u128(0xF41E_0000_0000_0000_0000_0000_0000_0004);

fn id(kind: u128, n: usize) -> Uuid {
    Uuid::from_u128(0x61F7_0000_0000_0000_0000_0000_0000_0000 | kind << 32 | n as u128)
}

pub fn picture(n: usize) -> Uuid {
    id(2, n)
}

/// The gift arriving at `frame`, if one does: the item already in our
/// inventory (`folder`), and its giver's offer.
pub fn event(mode: &str, frame: u64, agent: Uuid, folder: Uuid, near: Option<Uuid>) -> Option<(InvItem, NetEvent)> {
    let n = if frame == FIRST_AT {
        0
    } else if matches!(mode, "several" | "all") {
        MORE_AT.iter().position(|at| *at == frame)? + 1
    } else {
        return None;
    };
    let name = [
        aurora_i18n::tr!("demo-gift-cardigan"),
        aurora_i18n::tr!("demo-gift-rings"),
        aurora_i18n::tr!("demo-gift-shorts"),
    ][n];
    let from = near.filter(|_| mode != "far").unwrap_or(FAR);
    let item = InvItem {
        id: id(1, n),
        parent: folder,
        name: name.to_owned(),
        desc: String::new(),
        asset_type: 6,
        inv_type: 6,
        asset_id: Uuid::nil(),
        flags: 0,
        favorite: false,
        favorite_known: true,
        thumbnail: if mode == "plain" { Uuid::nil() } else { picture(n) },
        thumbnail_known: true,
        base_mask: 0x0008_c000,
        owner_mask: 0x0008_c000,
        last_owner: from,
        group_id: Uuid::nil(),
        group_owned: false,
        sale_type: 0,
        sale_price: 0,
        creator: super::DEMO_TESS,
        created_at: 0,
        owner: agent,
        group_mask: 0,
        everyone_mask: 0,
        next_owner_mask: 0,
    };
    // the asset type, then the item already delivered
    let mut bucket = vec![6u8];
    bucket.extend_from_slice(item.id.as_bytes());
    let offer = NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: from,
        from_name: "Nova Example".into(),
        to_agent_id: agent,
        dialog: crate::world::notifications::im::INVENTORY_OFFERED,
        session_id: id(3, n),
        message: name.to_owned(),
        offline: false,
        from_group: false,
        binary_bucket: bucket,
        timestamp: 0,
    });
    Some((item, offer))
}

/// `who` keeps what we gave.
pub fn kept(who: Uuid, agent: Uuid) -> NetEvent {
    NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: who,
        from_name: "Orion Example".into(),
        to_agent_id: agent,
        dialog: crate::world::notifications::im::INVENTORY_ACCEPTED,
        session_id: id(3, 9),
        message: String::new(),
        offline: false,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp: 0,
    })
}

/// A knit in the colours of the `n`th gift.
pub fn pixels(n: usize) -> (usize, Vec<u8>) {
    const SIDE: usize = 192;
    let (dark, light): ([f32; 3], [f32; 3]) = [
        ([58.0, 6.0, 14.0], [214.0, 52.0, 58.0]),
        ([70.0, 40.0, 6.0], [246.0, 190.0, 72.0]),
        ([6.0, 46.0, 34.0], [70.0, 208.0, 140.0]),
    ][n.min(2)];
    let mut rgba = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            // rows of stitches leaning one way, then the other
            let (u, v) = (x as f32 / 12.0, y as f32 / 9.0);
            let lean = if (u as usize).is_multiple_of(2) {
                u.fract()
            } else {
                1.0 - u.fract()
            };
            let stitch = ((v + lean * 0.9).fract() * std::f32::consts::PI).sin() * (0.45 + 0.55 * (u.fract() * std::f32::consts::PI).sin());
            let fall = 1.0 - 0.45 * (y as f32 / SIDE as f32);
            for k in 0..3 {
                rgba.push(((dark[k] + (light[k] - dark[k]) * stitch) * fall) as u8);
            }
            rgba.push(255);
        }
    }
    (SIDE, rgba)
}
