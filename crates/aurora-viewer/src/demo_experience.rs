// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterexperienceprofile.cpp,
//   newview/llfloaterexperienceprofile.h
//     Copyright (C) 2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llenvironment.cpp
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! AURORA_DEMO_EXPERIENCE=1|auto|profile|blocked|walk|arrive|edit|scenes|leave|list: experiences
//! asking for permissions without a grid. In SL, llRequestExperiencePermissions
//! can follow any event of the script: a click (touch_start), walking into
//! an object or a phantom volume (collision_start, volume_detect), arriving
//! on the parcel, a timer… The viewer only ever sees the simulator's
//! ScriptQuestion, which must show whatever the cause, even for an object out
//! of view. The demo plays the simulator, GetExperienceInfo and
//! ExperiencePreferences:
//! - `1`: a violet club door in front of the camera; a click asks once, then,
//!   once the experience is allowed, every click teleports without asking;
//!   `auto` asks without a click, `profile` also opens the experience's
//!   profile, `blocked` starts with the experience blocked (the door only
//!   says so in the chat; the profile's "Forget" lets it ask again);
//! - `walk`: a translucent teal pad in front of the avatar (a phantom
//!   volume): walking into it asks, then teleports;
//! - `arrive`: a land-scope experience of the parcel asks on arrival, from a
//!   greeter object the viewer has never seen;
//! - `edit`: the club's experience is the agent's own: its profile opens on
//!   the Edit tab (IsExperienceAdmin), and Save is answered as
//!   UpdateExperience would;
//! - `leave`: the parcel's experience, already allowed, pushes its
//!   environment, then the agent enters a parcel that refuses it
//!   (ExperienceQuery): the environment fades away;
//! - `list`: Me › Experiences opens on its Allowed tab, which holds the club
//!   and the plaza and four more experiences, most with a banner.
//!
//! The club's experience has a banner, a group and a Marketplace link (its
//! profile's extended metadata), the plaza's has none of them.

use super::{HANDLE, floor_at, height, prim, shape, te};
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::NetCommand;
use aurora_net::NetEvent;
use aurora_net::experience::{ExperienceDetails, ExperienceListKind, ExperiencePermission, ExperiencePermissionChange, ExperienceUpdate};
use aurora_prim::ExtraParams;
use aurora_prim::params::*;
use glam::{Quat, Vec3};
use std::collections::HashMap;
use uuid::Uuid;

/// The club's experience (door and pad), and the parcel's (greeter).
pub const EXPERIENCE: Uuid = Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0001);
pub const GREETER_EXPERIENCE: Uuid = Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0006);
/// The parcel `leave` walks into (the plaza's is 1).
const NEXT_PARCEL: i32 = 2;
/// The other experiences of the `list` mode: allowed, never asking.
const GALLERY: [Uuid; 4] = [
    Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0010),
    Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0011),
    Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0012),
    Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0013),
];
/// The banners' textures: the club's, then the gallery's.
const BANNERS: [Uuid; 4] = [
    Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0b00),
    Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0b01),
    Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0b02),
    Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0b03),
];
/// When the `list` mode opens Me › Experiences.
const LIST_FRAME: u64 = 360;
const ARRIVE_FRAME: u64 = 300;
const AUTO_FRAME: u64 = 420;
/// PERMISSION_TELEPORT, PERMISSION_TRIGGER_ANIMATION, PERMISSION_CHANGE_ENVIRONMENT.
const TELEPORT: i32 = 1 << 12;
const ANIMATE: i32 = 1 << 4;
const ENVIRONMENT: i32 = 1 << 18;
/// Where the door and the pad lead: up on the plaza's edge.
const DESTINATION: Vec3 = Vec3::new(150.0, 140.0, 60.0);
/// Where the door stands: in front of the camera, left of the avatar.
pub const DOOR_XY: (f32, f32) = (136.0, 128.5);
/// The pad: in front of the avatar, on its way when it walks forward.
pub const PAD_XY: (f32, f32) = (135.5, 126.0);
const PAD_SIZE: (f32, f32) = (1.8, 2.2);

/// An object whose script asks for an experience's permissions.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Source {
    /// 0: an object the viewer does not know (out of view).
    local_id: u32,
    task: Uuid,
    item: Uuid,
    name: &'static str,
    experience: Uuid,
    questions: i32,
}

fn door_source() -> Source {
    Source {
        local_id: 82_000,
        task: prim_id(82_000),
        item: Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0002),
        name: aurora_i18n::tr!("demo-experience-door"),
        experience: EXPERIENCE,
        questions: TELEPORT,
    }
}

fn pad_source() -> Source {
    Source {
        local_id: 82_001,
        task: prim_id(82_001),
        item: Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0003),
        name: aurora_i18n::tr!("demo-experience-pad"),
        experience: EXPERIENCE,
        questions: TELEPORT,
    }
}

fn greeter_source() -> Source {
    Source {
        local_id: 0,
        task: Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0004),
        item: Uuid::from_u128(0xde7e_e8e0_0000_4000_8000_0000_0000_0005),
        name: aurora_i18n::tr!("demo-experience-greeter"),
        experience: GREETER_EXPERIENCE,
        questions: ANIMATE | ENVIRONMENT,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Click,
    Auto,
    Profile,
    Walk,
    Arrive,
    Edit,
    Scenes,
    Leave,
    List,
}

pub struct ExperienceDemo {
    mode: Mode,
    /// The simulator's record of the agent's choice, per experience.
    permissions: HashMap<Uuid, ExperiencePermission>,
    placed: bool,
    asked: bool,
    /// The avatar stands in the pad (collision_start on entering).
    inside: bool,
    /// The agent (`edit`: the club experience's owner).
    agent: Uuid,
    /// The club's experience as last saved (`edit`).
    saved: Option<ExperienceDetails>,
}

/// What a command or a frame leads to.
pub enum Reply {
    Events(Vec<NetEvent>),
    /// A message of the object's script in the local chat.
    Say(String),
    /// A message of the script, and the event it gave the experience log.
    SayLogged(String, Box<NetEvent>),
    /// Nothing visible (logged).
    Nothing,
    /// Open Me › Experiences.
    OpenList,
}

impl ExperienceDemo {
    pub fn from_env() -> Option<Self> {
        let value = std::env::var("AURORA_DEMO_EXPERIENCE").ok()?;
        let value = value.trim();
        let mode = match value {
            "auto" => Mode::Auto,
            "profile" => Mode::Profile,
            "walk" => Mode::Walk,
            "arrive" => Mode::Arrive,
            "edit" => Mode::Edit,
            "scenes" => Mode::Scenes,
            "leave" => Mode::Leave,
            "list" => Mode::List,
            _ => Mode::Click,
        };
        let mut permissions = HashMap::new();
        if value == "blocked" {
            permissions.insert(EXPERIENCE, ExperiencePermission::Blocked);
        }
        if matches!(mode, Mode::Scenes | Mode::Leave) {
            permissions.insert(GREETER_EXPERIENCE, ExperiencePermission::Allowed);
        }
        if mode == Mode::List {
            for id in [EXPERIENCE, GREETER_EXPERIENCE].into_iter().chain(GALLERY) {
                permissions.insert(id, ExperiencePermission::Allowed);
            }
        }
        Some(Self::new(mode, permissions))
    }

    fn new(mode: Mode, permissions: HashMap<Uuid, ExperiencePermission>) -> Self {
        ExperienceDemo {
            mode,
            permissions,
            placed: false,
            asked: false,
            inside: false,
            agent: Uuid::nil(),
            saved: None,
        }
    }

    /// GetExperienceInfo's row: in `edit`, the club's experience is the
    /// agent's, with a logo and a marketplace address, as last saved.
    fn details(&self, id: Uuid) -> ExperienceDetails {
        if self.mode != Mode::Edit || id != EXPERIENCE {
            return details(id);
        }
        if let Some(saved) = &self.saved {
            return saved.clone();
        }
        ExperienceDetails {
            owner: self.agent,
            logo: crate::demo::TEX_SNAPSHOT,
            marketplace: "https://marketplace.secondlife.com/stores/0".into(),
            ..details(id)
        }
    }

    fn permission(&self, experience: Uuid) -> ExperiencePermission {
        self.permissions.get(&experience).copied().unwrap_or(ExperiencePermission::Unset)
    }

    /// Once a frame: the door or the pad, then what asks on its own (`auto`,
    /// `profile`, `arrive`) or because the avatar walked into the pad.
    pub fn tick(&mut self, frame: u64, world: &mut crate::world::World) -> Option<Reply> {
        self.agent = world.agent_id;
        if !self.placed && frame >= ARRIVE_FRAME {
            self.placed = true;
            match self.mode {
                Mode::Walk => {
                    world.apply(pad());
                }
                Mode::Arrive | Mode::Scenes | Mode::Leave | Mode::List => {}
                _ => {
                    world.apply(door(world.agent.position));
                }
            }
            log::info!(
                "demo experience: {:?}, club experience {:?}",
                self.mode,
                self.permission(EXPERIENCE)
            );
        }
        if !self.placed {
            return None;
        }
        match self.mode {
            Mode::Edit if !self.asked && frame >= AUTO_FRAME => {
                self.asked = true;
                // opened to be edited (LLFloaterExperienceProfile::mPostEdit)
                world.experiences.open_profile(EXPERIENCE);
                world.experiences.profile_edit = true;
                log::info!("demo experience: the club's profile opens on its Edit tab");
                None
            }
            Mode::List if frame == LIST_FRAME => Some(Reply::OpenList),
            Mode::Scenes => match frame {
                620 => Some(Reply::Events(vec![environment_scene(GREETER_EXPERIENCE, false)])),
                900 => Some(Reply::Events(vec![environment_scene(GREETER_EXPERIENCE, true)])),
                1200 => Some(Reply::Events(vec![NetEvent::ExperienceEnvironment {
                    experience: GREETER_EXPERIENCE,
                    message: llsd_map! { "action" => "ClearEnvironment", "action_data" => llsd_map! { "transition_time" => 1.0 } },
                }])),
                _ => None,
            },
            Mode::Leave => match frame {
                620 => Some(Reply::Events(vec![environment_scene(GREETER_EXPERIENCE, false)])),
                900 => world.parcel.as_ref().map(|parcel| {
                    let mut next = parcel.as_ref().clone();
                    next.local_id = NEXT_PARCEL;
                    log::info!("demo experience: the agent enters parcel {NEXT_PARCEL}");
                    Reply::Events(vec![
                        NetEvent::AgentParcel(std::sync::Arc::new(next)),
                        NetEvent::AgentParcelChanged {
                            handle: HANDLE,
                            local_id: NEXT_PARCEL,
                        },
                    ])
                }),
                _ => None,
            },
            Mode::Auto | Mode::Profile | Mode::Arrive if !self.asked && frame >= AUTO_FRAME => {
                self.asked = true;
                let source = if self.mode == Mode::Arrive {
                    greeter_source()
                } else {
                    door_source()
                };
                if self.mode == Mode::Profile {
                    world.experiences.open_profile(EXPERIENCE);
                }
                log::info!("demo experience: {} asks without a click", source.name);
                Some(Reply::Events(vec![question(source)]))
            }
            Mode::Walk => {
                let inside = in_pad(world.agent.position);
                let entered = inside && !self.inside;
                self.inside = inside;
                // collision_start of the phantom volume
                entered.then(|| {
                    log::info!("demo experience: collision_start of the pad");
                    self.triggered(pad_source())
                })
            }
            _ => None,
        }
    }

    /// The simulator's and the capabilities' answers to `cmd`, None when
    /// the command is not the demo's.
    pub fn reply(&mut self, cmd: &NetCommand) -> Option<Reply> {
        let door = door_source();
        match cmd {
            NetCommand::ObjectGrab { local_id, .. } if *local_id == door.local_id => Some(self.triggered(door)),
            NetCommand::ObjectRelease { local_id, .. } if *local_id == door.local_id => Some(Reply::Nothing),
            NetCommand::ScriptAnswer { item_id, questions, .. } => {
                let source = [door_source(), pad_source(), greeter_source()]
                    .into_iter()
                    .find(|s| s.item == *item_id)?;
                log::info!("demo experience: ScriptAnswerYes {questions:#x} for {}", source.name);
                if *questions == 0 {
                    return Some(Reply::Say(aurora_i18n::tr!("demo-experience-declined", object = source.name)));
                }
                // the simulator records the grant, then the script acts
                self.permissions.insert(source.experience, ExperiencePermission::Allowed);
                Some(self.act(source))
            }
            NetCommand::ExperienceInfo(ids) if ids.iter().any(|id| known(*id)) => Some(Reply::Events(vec![NetEvent::ExperienceInfo(
                ids.iter().map(|id| self.details(*id)).collect(),
            )])),
            NetCommand::ExperienceAdmin(experience) if known(*experience) => Some(Reply::Events(vec![NetEvent::ExperienceAdmin {
                experience: *experience,
                admin: self.mode == Mode::Edit && *experience == EXPERIENCE,
            }])),
            NetCommand::UpdateExperience { experience, body } if *experience == EXPERIENCE && self.mode == Mode::Edit => {
                // the server answers the saved row, its owner included
                let mut row = body.clone();
                row.insert("agent_id", self.agent);
                let saved = ExperienceDetails::from_row(&row);
                log::info!("demo experience: UpdateExperience saved \"{}\"", saved.name);
                self.saved = Some(saved.clone());
                Some(Reply::Events(vec![NetEvent::ExperienceUpdated {
                    experience: *experience,
                    result: Ok(ExperienceUpdate {
                        notes: Vec::new(),
                        details: Some(saved),
                    }),
                }]))
            }
            NetCommand::ExperienceQuery {
                handle,
                parcel,
                experiences,
            } => {
                // the next parcel allows no experience
                let refused = if *parcel == NEXT_PARCEL { experiences.clone() } else { Vec::new() };
                log::info!("demo experience: ExperienceQuery for parcel {parcel}, {} refused", refused.len());
                Some(Reply::Events(vec![NetEvent::ExperiencesRefused {
                    handle: *handle,
                    parcel: *parcel,
                    experiences: refused,
                }]))
            }
            NetCommand::MyExperiences => Some(Reply::Events(self.lists())),
            NetCommand::ExperiencePermission { experience, change } if known(*experience) => {
                let permission = match change {
                    ExperiencePermissionChange::Query => self.permission(*experience),
                    ExperiencePermissionChange::Allow => ExperiencePermission::Allowed,
                    ExperiencePermissionChange::Block => ExperiencePermission::Blocked,
                    ExperiencePermissionChange::Forget => ExperiencePermission::Unset,
                };
                self.permissions.insert(*experience, permission);
                log::info!("demo experience: ExperiencePreferences {change:?} -> {permission:?}");
                Some(Reply::Events(vec![NetEvent::ExperiencePermission {
                    experience: *experience,
                    change: *change,
                    result: Ok(permission),
                }]))
            }
            _ => None,
        }
    }

    /// The My Experiences tabs: Allowed and Blocked follow the agent's
    /// choices, the club's experience is administered and the parcel's
    /// contributed.
    fn lists(&self) -> Vec<NetEvent> {
        let with = |wanted: ExperiencePermission| {
            [EXPERIENCE, GREETER_EXPERIENCE]
                .into_iter()
                .chain(GALLERY)
                .filter(|id| self.permission(*id) == wanted)
                .collect::<Vec<_>>()
        };
        [
            (ExperienceListKind::Allowed, with(ExperiencePermission::Allowed)),
            (ExperienceListKind::Blocked, with(ExperiencePermission::Blocked)),
            (ExperienceListKind::Admin, vec![EXPERIENCE]),
            (ExperienceListKind::Contributor, vec![GREETER_EXPERIENCE]),
            (
                ExperienceListKind::Owned,
                if self.mode == Mode::Edit { vec![EXPERIENCE] } else { Vec::new() },
            ),
        ]
        .into_iter()
        .map(|(kind, ids)| NetEvent::ExperienceList { kind, ids: Some(ids) })
        .collect()
    }

    /// llRequestExperiencePermissions from any event: the simulator asks
    /// only when the agent has not chosen yet.
    fn triggered(&mut self, source: Source) -> Reply {
        match self.permission(source.experience) {
            ExperiencePermission::Unset => Reply::Events(vec![question(source)]),
            ExperiencePermission::Allowed => self.act(source),
            ExperiencePermission::Blocked => Reply::Say(aurora_i18n::tr!("demo-experience-blocked", object = source.name)),
        }
    }

    /// What the script does once allowed.
    fn act(&self, source: Source) -> Reply {
        let teleports = source.questions & TELEPORT != 0;
        let environment = source.questions & ENVIRONMENT != 0;
        // What the simulator reports for the Events tab of My Experiences.
        let logged = NetEvent::ExperienceLog(aurora_net::ExperienceLogEvent {
            experience: source.experience,
            permission: if teleports {
                11
            } else if environment {
                17
            } else {
                3
            },
            owner: Uuid::nil(),
            object_name: source.name.to_owned(),
            parcel_name: "Plaza".into(),
            attachment: false,
        });
        if teleports {
            let mut events = teleport();
            events.insert(0, logged);
            Reply::Events(events)
        } else if environment {
            Reply::Events(vec![logged, self::environment(source.experience)])
        } else {
            Reply::SayLogged(aurora_i18n::tr!("demo-experience-greeter-done").into(), Box::new(logged))
        }
    }
}

/// The id `prim` gives an object from its local id.
fn prim_id(local_id: u32) -> Uuid {
    Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | local_id as u128)
}

/// The door's object id.
#[cfg(test)]
fn object_id() -> Uuid {
    door_source().task
}

fn question(source: Source) -> NetEvent {
    NetEvent::ScriptQuestion {
        task_id: source.task,
        item_id: source.item,
        object_name: source.name.into(),
        owner_name: "Pixel Boutique Resident".into(),
        questions: source.questions,
        experience: source.experience,
        region: HANDLE,
    }
}

/// An experience of the demo.
fn known(id: Uuid) -> bool {
    id == EXPERIENCE || id == GREETER_EXPERIENCE || GALLERY.contains(&id)
}

fn details(id: Uuid) -> ExperienceDetails {
    // (name, description, slurl, maturity, grid-wide, banner, group, marketplace)
    let (name, description, slurl, maturity, grid, banner, group, marketplace) = if id == EXPERIENCE {
        (
            aurora_i18n::tr!("demo-experience-name"),
            aurora_i18n::tr!("demo-experience-description"),
            "secondlife:///app/region/Aurora%20Demo/150/140/60",
            13,
            false,
            Some(BANNERS[0]),
            super::DEMO_GROUP1,
            "https://marketplace.example/stores/aurora-club",
        )
    } else if id == GREETER_EXPERIENCE {
        (
            aurora_i18n::tr!("demo-experience-greeter-name"),
            aurora_i18n::tr!("demo-experience-greeter-description"),
            "secondlife:///app/region/Aurora%20Demo/128/128/30",
            13,
            false,
            None,
            Uuid::nil(),
            "",
        )
    } else if id == GALLERY[0] {
        (
            aurora_i18n::tr!("demo-experience-racing-name"),
            aurora_i18n::tr!("demo-experience-racing-description"),
            "secondlife:///app/region/Aurora%20Demo/40/220/90",
            21,
            true,
            Some(BANNERS[1]),
            Uuid::nil(),
            "",
        )
    } else if id == GALLERY[1] {
        (
            aurora_i18n::tr!("demo-experience-dunes-name"),
            aurora_i18n::tr!("demo-experience-dunes-description"),
            "secondlife:///app/region/Aurora%20Demo/200/60/24",
            42,
            false,
            Some(BANNERS[2]),
            Uuid::nil(),
            "",
        )
    } else if id == GALLERY[2] {
        (
            aurora_i18n::tr!("demo-experience-ferry-name"),
            aurora_i18n::tr!("demo-experience-ferry-description"),
            "",
            13,
            true,
            None,
            Uuid::nil(),
            "",
        )
    } else if id == GALLERY[3] {
        (
            aurora_i18n::tr!("demo-experience-caves-name"),
            aurora_i18n::tr!("demo-experience-caves-description"),
            "secondlife:///app/region/Aurora%20Demo/90/30/12",
            13,
            false,
            Some(BANNERS[3]),
            Uuid::nil(),
            "",
        )
    } else {
        return ExperienceDetails::unknown(id);
    };
    ExperienceDetails {
        id,
        name: name.into(),
        description: description.into(),
        properties: if grid { aurora_net::experience::PROPERTY_GRID } else { 0 },
        maturity,
        owner: super::DEMO_FRIEND,
        group,
        slurl: slurl.into(),
        logo: banner.unwrap_or_default(),
        marketplace: marketplace.into(),
        ..Default::default()
    }
}

/// The pixels of a demo banner: a sky in two colours, a sun and two rows
/// of hills, 512 × 256 like a banner uploaded to the grid (the profile
/// shows it in the Legacy Viewer's shape whatever its pixels).
pub fn banner_pixels(texture: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    // (sky top, sky bottom, sun, far hills, near hills)
    const SCENES: [[[f32; 3]; 5]; 4] = [
        [
            [76.0, 29.0, 149.0],
            [244.0, 114.0, 182.0],
            [253.0, 224.0, 71.0],
            [91.0, 33.0, 182.0],
            [30.0, 27.0, 75.0],
        ],
        [
            [14.0, 116.0, 144.0],
            [125.0, 211.0, 252.0],
            [255.0, 255.0, 255.0],
            [13.0, 148.0, 136.0],
            [17.0, 94.0, 89.0],
        ],
        [
            [67.0, 20.0, 7.0],
            [251.0, 146.0, 60.0],
            [254.0, 240.0, 138.0],
            [180.0, 83.0, 9.0],
            [69.0, 26.0, 3.0],
        ],
        [
            [23.0, 37.0, 84.0],
            [99.0, 102.0, 241.0],
            [165.0, 243.0, 252.0],
            [55.0, 48.0, 163.0],
            [15.0, 23.0, 42.0],
        ],
    ];
    let scene = SCENES[BANNERS.iter().position(|b| b == texture)?];
    const W: u32 = 512;
    const H: u32 = 256;
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| (a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0)) as u8);
    let mut px = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            let (fx, fy) = (x as f32 / W as f32, y as f32 / H as f32);
            let far = 0.62 + 0.08 * (fx * 9.0).sin() + 0.04 * (fx * 23.0).sin();
            let near = 0.78 + 0.07 * (fx * 5.0 + 1.3).sin() + 0.03 * (fx * 17.0).cos();
            // round where the banner is shown (the Legacy Viewer's shape,
            // as a creator draws it), not in the texture's 2:1 pixels
            let sun = ((fx - 0.72) * crate::ui::experience_profile::BANNER_ASPECT).hypot(fy - 0.42) < 0.13;
            let c = if fy > near {
                scene[4].map(|v| v as u8)
            } else if fy > far {
                scene[3].map(|v| v as u8)
            } else if sun {
                scene[2].map(|v| v as u8)
            } else {
                mix(scene[0], scene[1], fy / far)
            };
            px.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    Some((px, W, H))
}

/// llSetEnvironment of a land experience: a violet sunset over the sky and a
/// red water fog, over 3 s (PushPartialEnvironment).
fn environment(experience: Uuid) -> NetEvent {
    environment_scene(experience, false)
}

/// Alternate scenes of one controller, then restore the shared environment.
fn environment_scene(experience: Uuid, blue: bool) -> NetEvent {
    let rgb = |r: f64, g: f64, b: f64| Llsd::Array(vec![r.into(), g.into(), b.into()]);
    NetEvent::ExperienceEnvironment {
        experience,
        message: llsd_map! {
            "action" => "PushPartialEnvironment",
            "action_data" => llsd_map! {
                "transition_time" => 3.0,
                "settings" => llsd_map! {
                    "sky" => llsd_map! {
                        "sunlight_color" => if blue { rgb(0.6, 1.2, 2.0) } else { rgb(2.0, 0.6, 1.4) },
                        "blue_horizon" => if blue { rgb(0.1, 0.5, 1.0) } else { rgb(0.9, 0.2, 0.6) },
                        "blue_density" => if blue { rgb(0.1, 0.3, 0.8) } else { rgb(0.5, 0.1, 0.5) },
                    },
                    "water" => llsd_map! { "water_fog_color" => if blue { rgb(0.1, 0.4, 0.7) } else { rgb(0.6, 0.05, 0.05) } },
                },
            },
        },
    }
}

/// llTeleportAgent inside the region: TeleportLocal, then the arrival.
fn teleport() -> Vec<NetEvent> {
    vec![
        NetEvent::TeleportLocal { flying: false },
        NetEvent::AgentMovementComplete {
            handle: HANDLE,
            position: DESTINATION,
            look_at: Vec3::X,
        },
    ]
}

fn in_pad(avatar: Vec3) -> bool {
    let (x, y) = PAD_XY;
    let floor = floor_at(x, y);
    (avatar.x - x).abs() <= PAD_SIZE.0 / 2.0 && (avatar.y - y).abs() <= PAD_SIZE.1 / 2.0 && avatar.z - floor < 3.0
}

/// A tall violet panel, with its hover text. Its script handles touch
/// (FLAGS_HANDLE_TOUCH): without the flag a left click sends nothing, as
/// for any object without a touch event.
fn door(avatar: Vec3) -> NetEvent {
    let (x, y) = DOOR_XY;
    let source = door_source();
    let mut object = prim(
        source.local_id,
        Vec3::new(x, y, avatar.z.max(height(x, y) + 1.1)),
        Quat::IDENTITY,
        Vec3::new(0.1, 1.2, 2.2),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.55, 0.36, 0.96, 1.0], 0, false, 0.05),
        ExtraParams::default(),
        aurora_i18n::tr!("demo-experience-door-hover"),
    );
    object.update_flags = crate::ui::context::flags::HANDLE_TOUCH;
    object.owner_id = Uuid::from_u128(0x2222);
    NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![object],
    }
}

/// A flat translucent teal pad on the floor: a phantom volume
/// (llVolumeDetect) whose script asks when the avatar walks into it.
fn pad() -> NetEvent {
    let (x, y) = PAD_XY;
    let source = pad_source();
    let mut object = prim(
        source.local_id,
        Vec3::new(x, y, floor_at(x, y) + 0.04),
        Quat::IDENTITY,
        Vec3::new(PAD_SIZE.0, PAD_SIZE.1, 0.06),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.37, 0.92, 0.83, 0.55], 0, true, 0.2),
        ExtraParams::default(),
        aurora_i18n::tr!("demo-experience-pad-hover"),
    );
    // FLAGS_PHANTOM: the avatar walks through it
    object.update_flags = 1 << 10;
    object.owner_id = Uuid::from_u128(0x2222);
    NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![object],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grab() -> NetCommand {
        NetCommand::ObjectGrab {
            handle: HANDLE,
            local_id: door_source().local_id,
            offset: Vec3::ZERO,
            surface: Default::default(),
        }
    }

    fn asks(reply: Option<Reply>) -> bool {
        matches!(reply, Some(Reply::Events(e)) if matches!(e[..], [NetEvent::ScriptQuestion { .. }]))
    }

    #[test]
    fn the_door_handles_touch_so_a_left_click_reaches_it() {
        let NetEvent::ObjectUpdates { objects, .. } = door(Vec3::new(132.0, 126.0, 33.0)) else {
            panic!("an object update");
        };
        assert_eq!(objects[0].full_id, object_id());
        assert_ne!(objects[0].update_flags & crate::ui::context::flags::HANDLE_TOUCH, 0);
    }

    #[test]
    fn the_door_asks_once_then_teleports_and_a_blocked_one_only_talks() {
        let mut demo = ExperienceDemo::new(Mode::Click, HashMap::new());
        assert!(asks(demo.reply(&grab())));
        let answer = NetCommand::ScriptAnswer {
            task_id: object_id(),
            item_id: door_source().item,
            questions: TELEPORT,
            region: HANDLE,
        };
        assert!(matches!(demo.reply(&answer), Some(Reply::Events(e)) if e.len() == 3 && matches!(e[0], NetEvent::ExperienceLog(_))));
        // allowed now: the next click teleports at once
        assert!(
            matches!(demo.reply(&grab()), Some(Reply::Events(e)) if matches!(e[..], [NetEvent::ExperienceLog(_), NetEvent::TeleportLocal { .. }, _]))
        );
        let block = NetCommand::ExperiencePermission {
            experience: EXPERIENCE,
            change: ExperiencePermissionChange::Block,
        };
        assert!(demo.reply(&block).is_some());
        assert!(matches!(demo.reply(&grab()), Some(Reply::Say(_))));
        let forget = NetCommand::ExperiencePermission {
            experience: EXPERIENCE,
            change: ExperiencePermissionChange::Forget,
        };
        demo.reply(&forget);
        assert!(asks(demo.reply(&grab())));
        // other experiences are not the demo's
        assert!(demo.reply(&NetCommand::ExperienceInfo(vec![Uuid::from_u128(5)])).is_none());
    }

    #[test]
    fn walking_into_the_pad_asks_once_per_entry() {
        let mut demo = ExperienceDemo::new(Mode::Walk, HashMap::new());
        demo.placed = true;
        let (x, y) = PAD_XY;
        let step = |demo: &mut ExperienceDemo, pos: Vec3| {
            let entered = in_pad(pos) && !demo.inside;
            demo.inside = in_pad(pos);
            entered.then(|| demo.triggered(pad_source()))
        };
        let floor = floor_at(x, y);
        assert!(step(&mut demo, Vec3::new(x - 3.0, y, floor + 0.9)).is_none());
        assert!(asks(step(&mut demo, Vec3::new(x, y, floor + 0.9))));
        // standing in it asks nothing more
        assert!(step(&mut demo, Vec3::new(x + 0.2, y, floor + 0.9)).is_none());
        assert!(step(&mut demo, Vec3::new(x + 3.0, y, floor + 0.9)).is_none());
        assert!(asks(step(&mut demo, Vec3::new(x, y, floor + 0.9))));
    }

    #[test]
    fn the_greeter_asks_for_an_object_out_of_view_and_answers_in_the_chat() {
        let greeter = greeter_source();
        assert_eq!(greeter.local_id, 0);
        let mut demo = ExperienceDemo::new(Mode::Arrive, HashMap::new());
        let NetEvent::ScriptQuestion { experience, task_id, .. } = question(greeter) else {
            panic!("a question");
        };
        assert_eq!((experience, task_id), (GREETER_EXPERIENCE, greeter.task));
        let answer = NetCommand::ScriptAnswer {
            task_id,
            item_id: greeter.item,
            questions: greeter.questions,
            region: HANDLE,
        };
        assert!(matches!(
            demo.reply(&answer),
            Some(Reply::Events(events)) if matches!(events[..], [NetEvent::ExperienceLog(_), NetEvent::ExperienceEnvironment { experience: GREETER_EXPERIENCE, .. }])
        ));
        assert_eq!(demo.permission(GREETER_EXPERIENCE), ExperiencePermission::Allowed);
        assert!(!details(GREETER_EXPERIENCE).invalid());
    }
}
