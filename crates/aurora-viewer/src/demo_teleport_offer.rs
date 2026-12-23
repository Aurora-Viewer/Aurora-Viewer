//! AURORA_DEMO_TELEPORT_OFFER=1: a teleport offer in the middle of the view
//! (`ui::teleport_moment`), turned on for the run without saving it. Someone
//! away invites us to a place with a picture at `FIRST_AT`. `plain`: the
//! picture never comes. `wide`: it is twice as wide as high, shown cropped to a square. `near`: a resident of the plaza invites us, the spark
//! leaves them. `two`: another offer comes while the first is open. `look`:
//! the details show as if the pointer were on the picture. `accept` (to
//! another region), `local` (in this one), `fail`, `cancel`, `later` and
//! `decline` answer at `ANSWER_AT`, `decline` once
//! more 120 frames later, to the question.
//!
//! `request`: a resident asks to join us instead (`request-plain`: without a
//! picture, `request-look`: with the details). `request-invite` and
//! `request-decline` answer at `ANSWER_AT`; invited, they come at `COMES_AT`.

use super::{DEMO_LOUP, DEMO_NOVA, DEMO_TESS};
use aurora_net::NetEvent;
use uuid::Uuid;

pub fn mode() -> Option<String> {
    std::env::var("AURORA_DEMO_TELEPORT_OFFER")
        .ok()
        .filter(|m| !m.is_empty() && m != "0")
}

pub const FIRST_AT: u64 = 700;
const SECOND_AT: u64 = 1000;
pub const ANSWER_AT: u64 = 1100;
/// Who asked to join us is said to be here from now on.
pub const COMES_AT: u64 = 1300;
/// Who asks: a resident of the plaza, to be seen when they come.
pub const ASKS: Uuid = DEMO_LOUP;

/// The offer arriving at `frame`, if one does, and who sends it.
pub fn event(mode: &str, frame: u64, agent: Uuid) -> Option<(Uuid, NetEvent)> {
    let second = frame == SECOND_AT && mode == "two";
    if frame != FIRST_AT && !second {
        return None;
    }
    let (from, name) = match mode {
        _ if second => (DEMO_TESS, "Tess Touch"),
        "near" | "accept" | "local" => (DEMO_LOUP, "Orion Example"),
        _ if mode.starts_with("request") => (ASKS, "Orion Example"),
        _ => (DEMO_NOVA, "Nova Example"),
    };
    // the plaza, or the region of the demo's map next to it
    let asks = mode.starts_with("request");
    let region = if second || mode == "local" { 256_000 } else { 256_256 };
    let offer = NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: from,
        from_name: name.into(),
        to_agent_id: agent,
        dialog: if asks {
            crate::world::notifications::im::TELEPORT_REQUEST
        } else {
            crate::world::notifications::im::LURE_USER
        },
        session_id: Uuid::from_u128(0x7E1E_0000_0000_0000_0000_0000_0000_0000 | u128::from(frame)),
        message: if asks {
            aurora_i18n::tr!("demo-can-i-join-you").to_owned()
        } else {
            aurora_i18n::tr!("demo-come-see-the-lagoon-at-sunset").to_owned()
        },
        offline: false,
        from_group: false,
        binary_bucket: format!("{region}|256000|128|130|25|0|1|0|PG").into_bytes(),
        timestamp: 0,
    });
    Some((from, offer))
}

/// A bay under the northern lights: the picture of the place.
pub fn pixels(wide: bool) -> ([usize; 2], Vec<u8>) {
    const WIDE: usize = 512;
    let deep = if wide { WIDE / 2 } else { WIDE };
    let mut rgba = Vec::with_capacity(WIDE * deep * 4);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn::<f32, 3, _>(|k| a[k] + (b[k] - a[k]) * t.clamp(0.0, 1.0));
    let sky = |u: f32, v: f32| {
        let mut c = mix([14.0, 16.0, 44.0], [74.0, 62.0, 120.0], v * 1.7);
        for (height, bend, tone) in [(0.34, 0.0, [70.0, 226.0, 178.0]), (0.26, 2.1, [150.0, 96.0, 238.0])] {
            let foot = height + 0.07 * (u * 5.0 + bend).sin() + 0.03 * (u * 13.0 + bend).sin();
            let over = foot - v;
            if over > 0.0 {
                let ray = 0.72 + 0.28 * (u * 61.0 + (u * 23.0).sin() * 2.0).sin();
                let light = (-over * 9.0).exp() * (over * 60.0).min(1.0) * ray;
                c = std::array::from_fn(|k| c[k] + tone[k] * light);
            }
        }
        c
    };
    for y in 0..deep {
        for x in 0..WIDE {
            let (u, v) = (x as f32 / WIDE as f32, y as f32 / deep as f32);
            let hill =
                0.56 - 0.13 * (-((u - 0.18) / 0.16).powi(2)).exp() - 0.09 * (-((u - 0.82) / 0.2).powi(2)).exp() - 0.012 * (u * 40.0).sin();
            let c = if v < hill {
                sky(u, v)
            } else if v < 0.6 {
                mix([16.0, 18.0, 40.0], [34.0, 34.0, 66.0], (v - hill) * 6.0)
            } else {
                // the bay gives the sky back
                let ripple = 0.006 * (v * 420.0).sin() + 0.004 * (u * 90.0 + v * 160.0).sin();
                mix(sky(u + ripple, 1.12 - v * 1.05), [12.0, 16.0, 38.0], 0.35 + (v - 0.6) * 0.8)
            };
            rgba.extend(c.map(|k| k.clamp(0.0, 255.0) as u8));
            rgba.push(255);
        }
    }
    ([WIDE, deep], rgba)
}
