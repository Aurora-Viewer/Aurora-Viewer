//! AURORA_DEMO_UNREAD_OUT=one|mixed|several|above|both[:compact|bubbles|legacy|narrow]:
//! unread conversations out of the view of the Conversations list
//! (`ui/chat/out_of_view.rs`), without a grid. Sixteen residents have a
//! conversation, all read, the first one shown (the last one with `above`,
//! one in the middle with `both`), in a window too low for the list. At
//! frame 700 some write: Kira Vale alone (`one`; Theo Marsh with `above`),
//! Kira and two groups (`mixed`), Kira, two more residents and a group
//! (`several`), or Theo above, Amara Wells and a group below (`both`).

use super::{DEMO_GROUP1, DEMO_GROUP2};
use crate::settings::ChatStyle;
use crate::world::{ChatKind, ChatLine, Origin, World};
use aurora_net::NetEvent;
use uuid::Uuid;

/// The frame that reads what came in at the login, and the one some write.
pub const READ_AT: u64 = 640;
const WRITE_AT: u64 = 700;

const NAMES: [&str; 16] = [
    "Mira Solane",
    "Theo Marsh",
    "Ines Calder",
    "Rowan Pike",
    "Lena Frost",
    "Otis Grey",
    "Yuki Arden",
    "Pavel Stone",
    "Noor Haven",
    "Elio Brandt",
    "Kira Vale",
    "Suri Lake",
    "Jonas Reed",
    "Amara Wells",
    "Felix Dune",
    "Zoe Hart",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    One,
    Mixed,
    Several,
    Above,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scene {
    mode: Mode,
    pub style: ChatStyle,
    /// The window is narrow enough for the rail of pictures.
    narrow: bool,
}

impl Scene {
    /// The conversation shown from the start.
    pub fn shown(self) -> Uuid {
        resident(match self.mode {
            Mode::Above => NAMES.len() - 1,
            // the middle of the list
            Mode::Both => 8,
            _ => 0,
        })
    }

    pub fn size(self) -> egui::Vec2 {
        egui::vec2(if self.narrow { 460.0 } else { 760.0 }, 400.0)
    }
}

pub fn scene() -> Option<Scene> {
    parse(&std::env::var("AURORA_DEMO_UNREAD_OUT").ok()?)
}

fn parse(v: &str) -> Option<Scene> {
    let mut flags = v.trim().split(':');
    let mode = match flags.next()? {
        "mixed" => Mode::Mixed,
        "several" => Mode::Several,
        "above" => Mode::Above,
        "both" => Mode::Both,
        _ => Mode::One,
    };
    let mut scene = Scene {
        mode,
        style: ChatStyle::Aurora,
        narrow: false,
    };
    for flag in flags {
        match flag {
            "compact" => scene.style = ChatStyle::Compact,
            "bubbles" => scene.style = ChatStyle::Bubbles,
            "legacy" => scene.style = ChatStyle::Legacy,
            "narrow" => scene.narrow = true,
            _ => {}
        }
    }
    Some(scene)
}

fn resident(i: usize) -> Uuid {
    Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0002_0000_0000 | i as u128)
}

/// The name of one of these residents, for the demo's name replies (first,
/// last, display name).
pub fn name(id: &Uuid) -> Option<(&'static str, &'static str, &'static str)> {
    let i = (0..NAMES.len()).find(|&i| resident(i) == *id)?;
    let (first, last) = NAMES[i].split_once(' ')?;
    Some((first, last, NAMES[i]))
}

/// The instant message of the resident `i`.
fn message(i: usize, agent: Uuid) -> NetEvent {
    NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: resident(i),
        from_name: NAMES[i].into(),
        to_agent_id: agent,
        dialog: 0,
        session_id: Uuid::nil(),
        message: aurora_i18n::tr!("demo-come-see-the-lagoon-at-sunset").into(),
        offline: false,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp: 0,
    })
}

/// The conversations, at the login.
pub fn login_events(agent: Uuid) -> Vec<NetEvent> {
    (0..NAMES.len()).map(|i| message(i, agent)).collect()
}

/// What the scene does at `frame`.
pub fn step(world: &mut World, scene: Scene, frame: u64) {
    if frame == READ_AT {
        for group in [DEMO_GROUP1, DEMO_GROUP2] {
            world.social.session_mut(group);
        }
        for s in &mut world.social.ims {
            s.unread = 0;
        }
    }
    if frame != WRITE_AT {
        return;
    }
    const KIRA: usize = 10;
    let (residents, groups): (&[usize], &[Uuid]) = match scene.mode {
        Mode::One => (&[KIRA], &[]),
        Mode::Mixed => (&[KIRA], &[DEMO_GROUP1, DEMO_GROUP2]),
        Mode::Several => (&[KIRA, 12, 15], &[DEMO_GROUP1]),
        Mode::Above => (&[1], &[]),
        Mode::Both => (&[1, 13], &[DEMO_GROUP1]),
    };
    let agent = world.agent_id;
    for &i in residents {
        world.apply(message(i, agent));
    }
    for &group in groups {
        world.conversation_line(
            group,
            ChatLine {
                time: std::time::SystemTime::now(),
                from: NAMES[2].into(),
                text: aurora_i18n::tr!("demo-come-see-the-lagoon-at-sunset").into(),
                kind: ChatKind::Im,
                source: resident(2),
                origin: Origin::Live,
                blocked: false,
                beyond_range: false,
                speaker: Default::default(),
                private_history: false,
            },
        );
        world.social.session_mut(group).unread += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scene_is_read_from_its_flags() {
        let scene = parse("mixed:legacy").unwrap();
        assert_eq!((scene.mode, scene.style, scene.narrow), (Mode::Mixed, ChatStyle::Legacy, false));
        let scene = parse("above:narrow").unwrap();
        assert_eq!((scene.mode, scene.style, scene.narrow), (Mode::Above, ChatStyle::Aurora, true));
        assert_eq!(scene.shown(), resident(15));
        assert_eq!(parse("one").unwrap().shown(), resident(0));
        assert_eq!(parse("both").unwrap().shown(), resident(8));
        assert_eq!(name(&resident(10)), Some(("Kira", "Vale", "Kira Vale")));
        assert_eq!(name(&DEMO_GROUP1), None);
    }
}
