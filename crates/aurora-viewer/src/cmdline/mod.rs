// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/settings.xml,
//   newview/app_settings/settings_per_account.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   newview/chatbar_as_cmdline.cpp
//     Copyright (c) 2010, Modular Systems
//     3-clause BSD
//     with changes by Liny Odell (its Firestorm port; mapto coordinates),
//     Holy Gavenkrantz (FS:HG, bandwidth command), Zi Ree (camera position
//     copy) and PanteraPolnocy (dice, camera paste, position tracking,
//     output on a channel)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// ----------------------------------------------------------------------------
// Notice of indra/newview/chatbar_as_cmdline.cpp, kept as its licence asks:
//
// Copyright (c) 2010
//
// Modular Systems All rights reserved.
//
// Redistribution and use in source and binary forms, with or
// without modification, are permitted provided that the following
// conditions are met:
//
//   1. Redistributions of source code must retain the above copyright
//      notice, this list of conditions and the following disclaimer.
//   2. Redistributions in binary form must reproduce the above
//      copyright notice, this list of conditions and the following
//      disclaimer in the documentation and/or other materials provided
//      with the distribution.
//   3. Neither the name Modular Systems nor the names of its contributors
//      may be used to endorse or promote products derived from this
//      software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY MODULAR SYSTEMS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
// THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
// PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL MODULAR SYSTEMS OR CONTRIBUTORS
// BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF
// THE POSSIBILITY OF SUCH DAMAGE.
// ----------------------------------------------------------------------------

//! The chat bar as a command line (Firestorm's "CmdLine" preferences).
//!
//! Port of cmd_line_chat (indra/newview/chatbar_as_cmdline.cpp, Firestorm,
//! originally BSD-3-Clause: its notice is above and in NOTICE.md):
//! local chat whose first word is one of the configured command names is
//! not sent, it runs a viewer command instead (`gtp 128 128 30`, `dd 256`,
//! `calc 2+2`…). [`parse`] decides, from the text alone, whether the line is
//! a command and which one; the app runs it (`App::run_chat_command`).
//! Like Firestorm, a command with missing arguments is sometimes sent as
//! ordinary chat (`gtp 12`, `calc`): [`parse`] returns `None` for those.
//!
//! `fps 120` ([`FrameLimit`]) is Aurora's own: the Legacy Viewer has no
//! command for the frame rate limit.

pub mod calc;
pub mod dice;
mod scan;

use glam::Vec3;
use scan::Scanner;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The FSCmdLine* settings (defaults of Firestorm's settings.xml).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatCommandSettings {
    /// FSCmdLine: use the chat bar as a command line.
    pub enabled: bool,
    pub calc: String,
    pub draw_distance: String,
    /// Aurora's own, no FSCmdLine setting: the frame rate limit.
    pub frame_limit: String,
    pub bandwidth: String,
    pub copy_cam: String,
    pub paste_cam: String,
    pub ao: String,
    pub clear_chat: String,
    pub media: String,
    pub music: String,
    pub rez_platform: String,
    /// FSCmdLinePlatformSize: platform width (m) when none is given.
    pub platform_size: f32,
    pub key_to_name: String,
    pub roll_dice: String,
    pub track_pos: String,
    pub pos: String,
    pub ground: String,
    pub height: String,
    /// FSCmdTeleportToCam.
    pub teleport_to_cam: String,
    pub offer_tp: String,
    pub tp2: String,
    pub teleport_home: String,
    pub map_to: String,
    /// FSCmdLineMapToKeepPos: `mapto` keeps the current local position.
    pub map_to_keep_pos: bool,
    /// FSCmdLineAnnounceToChannel / FSCmdLineAnnounceChannel: also whisper
    /// the command output on a script channel.
    pub announce_to_channel: bool,
    pub announce_channel: i32,
}

impl Default for ChatCommandSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            calc: "calc".into(),
            draw_distance: "dd".into(),
            frame_limit: "fps".into(),
            bandwidth: "bw".into(),
            copy_cam: "cpcampos".into(),
            paste_cam: "pstcampos".into(),
            ao: "cao".into(),
            clear_chat: "clrchat".into(),
            media: "/media".into(),
            music: "/music".into(),
            rez_platform: "rezplat".into(),
            platform_size: 30.0,
            key_to_name: "key2name".into(),
            roll_dice: "rolld".into(),
            track_pos: "trkpos".into(),
            pos: "gtp".into(),
            ground: "flr".into(),
            height: "gth".into(),
            teleport_to_cam: "tp2cam".into(),
            offer_tp: "offertp".into(),
            tp2: "tp2".into(),
            teleport_home: "tph".into(),
            map_to: "mapto".into(),
            map_to_keep_pos: false,
            announce_to_channel: false,
            announce_channel: 362_395,
        }
    }
}

impl ChatCommandSettings {
    pub fn sanitize(&mut self) {
        self.platform_size = self.platform_size.clamp(5.0, 64.0);
    }
}

/// AvatarHoverOffsetStepSize (settings_per_account.xml): the step of
/// `/zoffset_up` and `/zoffset_down`, in metres.
pub const HOVER_STEP: f32 = 0.05;

/// A number typed as `12` (absolute) or `+12` / `-12` (relative to the
/// current value): parseAbsoluteOrRelativeF32.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Amount {
    pub value: f32,
    pub relative: bool,
}

impl Amount {
    fn parse(token: &str) -> Option<Amount> {
        let value = leading_f32(token)?;
        Some(Amount {
            value,
            relative: token.starts_with(['+', '-']),
        })
    }

    fn step(value: f32) -> Amount {
        Amount { value, relative: true }
    }

    pub fn apply(self, base: f32) -> f32 {
        if self.relative { base + self.value } else { self.value }
    }
}

/// What `fps` asks of the frame rate limit: `fps 120` sets it, a signed
/// number moves it (`fps +10`, `fps -10`), `fps 0` removes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameLimit {
    Off,
    Set(u32),
    Step(i32),
}

impl FrameLimit {
    /// The whole token must be a number: `120fps` or `59.9` is chat.
    fn parse(token: &str) -> Option<FrameLimit> {
        let value: i32 = token.parse().ok()?;
        Some(if token.starts_with(['+', '-']) {
            FrameLimit::Step(value)
        } else if value == 0 {
            FrameLimit::Off
        } else {
            FrameLimit::Set(value.unsigned_abs())
        })
    }
}

/// `sscanf("%f")`: the float at the start of `s`, ignoring what follows.
fn leading_f32(s: &str) -> Option<f32> {
    Scanner::new(s).float()
}

/// A camera view `<x, y, z>|<fx, fy, fz>|roll` in region coordinates
/// (CmdlineCameraSpec).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraSpec {
    pub pos: Vec3,
    pub focus: Option<Vec3>,
    pub roll: Option<f32>,
}

/// parseCameraPositionString: the focus and the roll are optional.
pub fn parse_camera(params: &str) -> Option<CameraSpec> {
    let mut parts = params.splitn(3, '|');
    let pos = parse_bracket_vec3(parts.next()?)?;
    let focus = match parts.next() {
        Some(f) => Some(parse_bracket_vec3(f)?),
        None => None,
    };
    let roll = match parts.next() {
        Some(r) => Some(leading_f32(r.trim())?),
        None => None,
    };
    Some(CameraSpec { pos, focus, roll })
}

/// parseBracketVector3: `<x, y, z>` (commas or spaces).
fn parse_bracket_vec3(segment: &str) -> Option<Vec3> {
    let t = segment.trim();
    if t.len() < 5 {
        return None;
    }
    let inner = t.strip_prefix('<')?.strip_suffix('>')?.replace(',', " ");
    let mut s = Scanner::new(&inner);
    Some(Vec3::new(s.float()?, s.float()?, s.float()?))
}

/// formatCameraPositionString.
pub fn format_camera(pos: Vec3, focus: Vec3, roll: f32) -> String {
    format!(
        "<{:.3}, {:.3}, {:.3}>|<{:.3}, {:.3}, {:.3}>|{roll:.3}",
        pos.x, pos.y, pos.z, focus.x, focus.y, focus.z
    )
}

/// cmdline_partial_name2key: the first avatar (in radar order) whose user
/// name ("jane doe", "jane" for a Resident) contains `partial`, ignoring
/// case; a `.` in the typed name stands for a space.
pub fn partial_name_match<'a>(partial: &str, candidates: impl IntoIterator<Item = (Uuid, &'a str)>) -> Option<Uuid> {
    let partial = partial.to_lowercase().replace('.', " ");
    candidates
        .into_iter()
        .find(|(_, user_name)| user_name.to_lowercase().contains(&partial))
        .map(|(id, _)| id)
}

/// A recognised command, to be run by the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Lines to report in the local chat (calc, rolld, usage texts…).
    Report(Vec<String>),
    /// `gtp x y [z]`: teleport within the region (z = current height).
    TeleportLocal {
        x: f32,
        y: f32,
        z: Option<f32>,
    },
    /// `dd [+-]meters`.
    DrawDistance(Amount),
    /// `fps [+-]n`, `fps 0`: the frame rate limit (Aurora's own).
    FrameLimit(FrameLimit),
    TeleportToCamera,
    /// `/media url type`: play a media URL as the parcel media.
    Media {
        url: String,
        mime: String,
    },
    /// `/music url`: play a music stream.
    Music(String),
    Ao(bool),
    AoSits(Option<bool>),
    /// `bw kbps`: the maximum bandwidth, within the range of the
    /// Preferences (Firestorm's command stops at 3,000).
    Bandwidth(u32),
    /// `/zoffset_up`, `/zoffset_down`, `/zoffset_reset`, `/zoffset [+-]z`:
    /// our avatar's hover height (AvatarHoverOffsetZ).
    HoverHeight(Amount),
    /// `key2name uuid`: tell the avatar name once known.
    KeyToName(Uuid),
    /// `/touch uuid`, `/siton uuid`, `/standup`.
    Touch(Uuid),
    SitOn(Uuid),
    StandUp,
    /// `offertp uuid`.
    OfferTeleport(Uuid),
    /// `flr [offset]`: teleport to the ground (offset ≥ 0 above it).
    Ground {
        offset: f32,
    },
    /// `gth [+-]z`.
    Height(Amount),
    TeleportHome,
    /// `rezplat [width]`: a flat box under the avatar.
    RezPlatform(Option<f32>),
    /// `mapto region[|x y z]`: `pos` is `None` without `|` (then the current
    /// position or 128, 128, 0 per FSCmdLineMapToKeepPos).
    MapTo {
        region: String,
        pos: Option<(i32, i32, i32)>,
    },
    /// `tp2 name`: teleport to a nearby avatar found by partial name.
    TeleportToAvatar(String),
    /// `trkpos <x, y, z>` (region coordinates) or `trkpos name`.
    TrackPosition(Vec3),
    TrackAvatar(String),
    ClearChat,
    CopyCamera,
    PasteCamera(CameraSpec),
}

fn hover_usage() -> &'static str {
    aurora_i18n::tr!("cmdline-mod-zoffset-usage")
}
fn camera_parse_error() -> &'static str {
    aurora_i18n::tr!("cmdline-mod-invalid-camera-position-expected-x-y-z-or-x")
}
fn track_usage() -> &'static str {
    aurora_i18n::tr!("cmdline-mod-track-a-position-or-avatar-on-the-world-map")
}

/// The command typed in `text` (local chat, already trimmed), or `None` when
/// the line must be sent as chat. `roll(n)` returns a random number in
/// `0..n` (calc's RAND and rolld).
pub fn parse(text: &str, s: &ChatCommandSettings, mut roll: impl FnMut(u32) -> u32) -> Option<Command> {
    if !s.enabled {
        return None;
    }
    let mut i = Scanner::new(text);
    let command = i.word()?;
    let is = |name: &str| command == name;
    // Text after "command " (the C++ `substr(command.length() + 1)`).
    let rest = || text.get(command.len() + 1..).filter(|r| !r.is_empty());

    if is(&s.pos) {
        let (x, y) = (i.float()?, i.float()?);
        return Some(Command::TeleportLocal { x, y, z: i.float() });
    }
    if is(&s.draw_distance) {
        return i.word().and_then(Amount::parse).map(Command::DrawDistance);
    }
    if is(&s.frame_limit) {
        // Stricter than the ported commands: a number and nothing after
        // it, so that "fps 20 here, and you?" still goes out as chat.
        let limit = i.word().and_then(FrameLimit::parse)?;
        return i.word().is_none().then_some(Command::FrameLimit(limit));
    }
    if is(&s.teleport_to_cam) {
        return Some(Command::TeleportToCamera);
    }
    if is(&s.media) {
        let (url, mime) = (i.word()?, i.word()?);
        return Some(Command::Media {
            url: url.into(),
            mime: mime.into(),
        });
    }
    if is(&s.music) {
        return i.word().map(|url| Command::Music(url.into()));
    }
    if is(&s.bandwidth) {
        return i
            .int()
            .map(|kbps| Command::Bandwidth(kbps.clamp(50, aurora_net::throttle::MAX_SETTING_KBPS as i32) as u32));
    }
    if is(&s.ao) {
        return Some(match i.word() {
            Some("on") => Command::Ao(true),
            Some("off") => Command::Ao(false),
            Some("sit") => match i.word() {
                // FSCmdLineAO: on/off refer to the stock sit, hence reversed.
                Some("off") => Command::AoSits(Some(true)),
                Some("on") => Command::AoSits(Some(false)),
                None => Command::AoSits(None),
                _ => Command::Report(Vec::new()),
            },
            _ => Command::Report(Vec::new()),
        });
    }
    if is(&s.key_to_name) {
        return Some(i.uuid().map_or(Command::Report(Vec::new()), Command::KeyToName));
    }
    match command {
        "/touch" => return Some(i.uuid().map_or(Command::Report(Vec::new()), Command::Touch)),
        "/siton" => return Some(i.uuid().map_or(Command::Report(Vec::new()), Command::SitOn)),
        "/standup" => return Some(Command::StandUp),
        // AvatarHoverOffsetStepSize up or down, 0, or a value or +delta;
        // a value that is not a number does nothing, like the Legacy Viewer.
        "/zoffset_up" => return Some(Command::HoverHeight(Amount::step(HOVER_STEP))),
        "/zoffset_down" => return Some(Command::HoverHeight(Amount::step(-HOVER_STEP))),
        "/zoffset_reset" => {
            return Some(Command::HoverHeight(Amount {
                value: 0.0,
                relative: false,
            }));
        }
        "/zoffset" => {
            return Some(match i.word() {
                Some(token) => Amount::parse(token).map_or(Command::Report(Vec::new()), Command::HoverHeight),
                None => Command::Report(vec![hover_usage().into()]),
            });
        }
        _ => {}
    }
    if is(&s.offer_tp) {
        return Some(i.uuid().map_or(Command::Report(Vec::new()), Command::OfferTeleport));
    }
    if is(&s.ground) {
        // parseTerrainOffsetF32, then never below the ground.
        let offset = i.word().and_then(leading_f32).unwrap_or(0.0).max(0.0);
        return Some(Command::Ground { offset });
    }
    if is(&s.height) {
        let token = i.word()?;
        return Some(Amount::parse(token).map_or(Command::Report(Vec::new()), Command::Height));
    }
    if is(&s.teleport_home) {
        return Some(Command::TeleportHome);
    }
    if is(&s.rez_platform) {
        return Some(Command::RezPlatform(i.float()));
    }
    if is(&s.map_to) {
        let Some(arg) = rest() else {
            return Some(Command::Report(Vec::new()));
        };
        return Some(match arg.split_once('|') {
            Some((region, coords)) => {
                let mut c = Scanner::new(coords);
                let pos = match (c.int(), c.int(), c.int()) {
                    (Some(x), Some(y), Some(z)) => (x, y, z),
                    _ => (128, 128, 0),
                };
                Command::MapTo {
                    region: region.trim().into(),
                    pos: Some(pos),
                }
            }
            None => Command::MapTo {
                region: arg.into(),
                pos: None,
            },
        });
    }
    if is(&s.calc) {
        let expr = rest()?.to_uppercase();
        let (expanded, errors) = calc::expand_rand(&expr, &mut roll);
        let mut out: Vec<String> = errors
            .into_iter()
            .map(|r| aurora_i18n::tr!("cmdline-mod-is-not-a-valid-rand-min-max-expression-max", r = r.to_string()))
            .collect();
        out.push(match calc::eval(&expanded) {
            Some(v) => format!("{expr} = {}", calc::format_result(v)),
            None => aurora_i18n::tr!("cmdline-mod-calculation-failed").into(),
        });
        return Some(Command::Report(out));
    }
    if is(&s.tp2) {
        return Some(rest().map_or(Command::Report(Vec::new()), |name| Command::TeleportToAvatar(name.into())));
    }
    if is(&s.track_pos) {
        let arg = rest().map(str::trim).unwrap_or_default();
        return Some(if arg.is_empty() {
            Command::Report(vec![track_usage().into()])
        } else if arg.starts_with('<') {
            parse_camera(arg).map_or_else(
                || {
                    Command::Report(vec![
                        aurora_i18n::tr!("cmdline-mod-invalid-position-use-cpcampos-format-x-y-z-or").into(),
                    ])
                },
                |spec| Command::TrackPosition(spec.pos),
            )
        } else {
            Command::TrackAvatar(arg.into())
        });
    }
    if is(&s.clear_chat) {
        return Some(Command::ClearChat);
    }
    if is(&s.copy_cam) {
        return Some(Command::CopyCamera);
    }
    if is(&s.paste_cam) {
        let spec = rest().map(str::trim).and_then(parse_camera);
        return Some(spec.map_or_else(|| Command::Report(vec![camera_parse_error().into()]), Command::PasteCamera));
    }
    if is(&s.roll_dice) {
        return Some(Command::Report(dice::roll_dice(command, rest().unwrap_or_default(), roll)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(text: &str) -> Option<Command> {
        parse(text, &ChatCommandSettings::default(), |_| 0)
    }

    #[test]
    fn plain_chat_is_not_a_command() {
        assert_eq!(cmd("hello there"), None);
        assert_eq!(cmd("ggtp 1 2"), None);
        let off = ChatCommandSettings {
            enabled: false,
            ..Default::default()
        };
        assert_eq!(parse("gtp 1 2 3", &off, |_| 0), None);
    }

    #[test]
    fn teleports() {
        assert_eq!(
            cmd("gtp 128 64 30"),
            Some(Command::TeleportLocal {
                x: 128.0,
                y: 64.0,
                z: Some(30.0)
            })
        );
        assert_eq!(
            cmd("gtp 128 64"),
            Some(Command::TeleportLocal {
                x: 128.0,
                y: 64.0,
                z: None
            })
        );
        // Missing coordinates: sent as chat, like Firestorm.
        assert_eq!(cmd("gtp 128"), None);
        assert_eq!(
            cmd("gth +10"),
            Some(Command::Height(Amount {
                value: 10.0,
                relative: true
            }))
        );
        assert_eq!(cmd("gth"), None);
        assert_eq!(cmd("flr"), Some(Command::Ground { offset: 0.0 }));
        assert_eq!(cmd("flr -5"), Some(Command::Ground { offset: 0.0 }));
        assert_eq!(cmd("flr 2.5"), Some(Command::Ground { offset: 2.5 }));
        assert_eq!(cmd("tph"), Some(Command::TeleportHome));
        assert_eq!(
            cmd("mapto Da Boom|10 20 30"),
            Some(Command::MapTo {
                region: "Da Boom".into(),
                pos: Some((10, 20, 30))
            })
        );
        assert_eq!(
            cmd("mapto Da Boom|x"),
            Some(Command::MapTo {
                region: "Da Boom".into(),
                pos: Some((128, 128, 0))
            })
        );
        assert_eq!(
            cmd("mapto Ahern"),
            Some(Command::MapTo {
                region: "Ahern".into(),
                pos: None
            })
        );
        assert_eq!(cmd("tp2 jane"), Some(Command::TeleportToAvatar("jane".into())));
    }

    #[test]
    fn settings_commands() {
        assert_eq!(
            cmd("dd 256"),
            Some(Command::DrawDistance(Amount {
                value: 256.0,
                relative: false
            }))
        );
        assert_eq!(
            cmd("dd -32"),
            Some(Command::DrawDistance(Amount {
                value: -32.0,
                relative: true
            }))
        );
        assert_eq!(
            Amount {
                value: -32.0,
                relative: true
            }
            .apply(128.0),
            96.0
        );
        assert_eq!(cmd("dd far"), None);
        assert_eq!(cmd("bw 500"), Some(Command::Bandwidth(500)));
        assert_eq!(cmd("bw 9000"), Some(Command::Bandwidth(4000)));
        assert_eq!(cmd("bw -4"), Some(Command::Bandwidth(50)));
        assert_eq!(cmd("bw"), None);
        assert_eq!(cmd("cao on"), Some(Command::Ao(true)));
        assert_eq!(cmd("cao off"), Some(Command::Ao(false)));
        assert_eq!(cmd("cao sit"), Some(Command::AoSits(None)));
        assert_eq!(cmd("cao sit off"), Some(Command::AoSits(Some(true))));
        assert_eq!(cmd("cao sit on"), Some(Command::AoSits(Some(false))));
        assert_eq!(cmd("rezplat"), Some(Command::RezPlatform(None)));
        assert_eq!(cmd("rezplat 12"), Some(Command::RezPlatform(Some(12.0))));
        assert_eq!(
            cmd("/media http://x.test/v.mp4 video/mp4"),
            Some(Command::Media {
                url: "http://x.test/v.mp4".into(),
                mime: "video/mp4".into()
            })
        );
        assert_eq!(cmd("/media http://x.test/v.mp4"), None);
        assert_eq!(cmd("/music http://x.test:8000"), Some(Command::Music("http://x.test:8000".into())));
    }

    #[test]
    fn frame_limit_command() {
        let limit = |text: &str| match cmd(text) {
            Some(Command::FrameLimit(limit)) => Some(limit),
            other => {
                assert_eq!(other, None, "{text}");
                None
            }
        };
        assert_eq!(limit("fps 120"), Some(FrameLimit::Set(120)));
        assert_eq!(limit("fps +10"), Some(FrameLimit::Step(10)));
        assert_eq!(limit("fps -10"), Some(FrameLimit::Step(-10)));
        assert_eq!(limit("fps 0"), Some(FrameLimit::Off));
        // a step of nothing is still a step: it turns the limit back on
        assert_eq!(limit("fps +0"), Some(FrameLimit::Step(0)));
        // anything else is chat
        for chat in [
            "fps",
            "fps high",
            "fps 120fps",
            "fps 59.9",
            "fps 20 here",
            "fps 99999999999",
            "fps?",
            "FPS 120",
        ] {
            assert_eq!(limit(chat), None, "{chat}");
        }
        let renamed = ChatCommandSettings {
            frame_limit: "/fps".into(),
            ..Default::default()
        };
        assert_eq!(parse("fps 120", &renamed, |_| 0), None);
        assert_eq!(parse("/fps 120", &renamed, |_| 0), Some(Command::FrameLimit(FrameLimit::Set(120))));
    }

    #[test]
    fn renamed_command() {
        let s = ChatCommandSettings {
            pos: "goto".into(),
            ..Default::default()
        };
        assert_eq!(parse("gtp 1 2", &s, |_| 0), None);
        assert!(parse("goto 1 2", &s, |_| 0).is_some());
    }

    #[test]
    fn calc_reports() {
        assert_eq!(cmd("calc sin(2+2)"), Some(Command::Report(vec!["SIN(2+2) = 0.0697565".into()])));
        assert_eq!(
            cmd("calc 2+"),
            Some(Command::Report(vec![aurora_i18n::tr!("cmdline-mod-calculation-failed").into()]))
        );
        assert_eq!(cmd("calc rand(1,6)*2"), Some(Command::Report(vec!["RAND(1,6)*2 = 2".into()])));
        assert_eq!(cmd("calc"), None);
    }

    #[test]
    fn ids() {
        let id = Uuid::from_u128(0x1234);
        assert_eq!(cmd(&format!("key2name {id}")), Some(Command::KeyToName(id)));
        assert_eq!(cmd("key2name nope"), Some(Command::Report(Vec::new())));
        assert_eq!(cmd(&format!("offertp {id}")), Some(Command::OfferTeleport(id)));
        assert_eq!(cmd(&format!("/siton {id}")), Some(Command::SitOn(id)));
    }

    #[test]
    fn hover_height_commands() {
        let amount = |value, relative| Some(Command::HoverHeight(Amount { value, relative }));
        assert_eq!(cmd("/zoffset_up"), amount(HOVER_STEP, true));
        assert_eq!(cmd("/zoffset_down"), amount(-HOVER_STEP, true));
        assert_eq!(cmd("/zoffset_reset"), amount(0.0, false));
        assert_eq!(cmd("/zoffset 0.25"), amount(0.25, false));
        assert_eq!(cmd("/zoffset +0.1"), amount(0.1, true));
        assert_eq!(cmd("/zoffset -0.1"), amount(-0.1, true));
        assert_eq!(cmd("/zoffset high"), Some(Command::Report(Vec::new())));
        assert_eq!(cmd("/zoffset"), Some(Command::Report(vec![hover_usage().into()])));
        // inside FSCmdLine, like every command of cmd_line_chat
        let off = ChatCommandSettings {
            enabled: false,
            ..Default::default()
        };
        assert_eq!(parse("/zoffset_up", &off, |_| 0), None);
    }

    #[test]
    fn camera_strings() {
        let spec = parse_camera("<1, 2, 3>|<4 5 6>|0.5").expect("valid");
        assert_eq!(spec.pos, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(spec.focus, Some(Vec3::new(4.0, 5.0, 6.0)));
        assert_eq!(spec.roll, Some(0.5));
        assert_eq!(parse_camera("<1, 2, 3>").map(|s| s.focus), Some(None));
        assert_eq!(parse_camera("1, 2, 3"), None);
        assert_eq!(parse_camera("<1, 2>"), None);
        assert_eq!(
            format_camera(Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, 5.0, 6.0), 0.0),
            "<1.000, 2.000, 3.000>|<4.000, 5.000, 6.000>|0.000"
        );
        assert_eq!(
            cmd("trkpos <10, 20, 30>"),
            Some(Command::TrackPosition(Vec3::new(10.0, 20.0, 30.0)))
        );
        assert_eq!(cmd("trkpos Jane"), Some(Command::TrackAvatar("Jane".into())));
        assert!(matches!(cmd("pstcampos nope"), Some(Command::Report(_))));
    }

    #[test]
    fn partial_names() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let list = [(a, "jane doe"), (b, "bob")];
        assert_eq!(partial_name_match("Jane.D", list), Some(a));
        assert_eq!(partial_name_match("BO", list), Some(b));
        assert_eq!(partial_name_match("carl", list), None);
    }
}
