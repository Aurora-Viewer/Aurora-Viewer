// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llplugin/llpluginclassmedia.cpp, llplugin/llpluginclassmedia.h,
//   llplugin/llpluginprocessparent.cpp, llplugin/llpluginprocessparent.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora Viewer media plugin host.
//!
//! Second Life viewers render web pages and videos in separate processes:
//! `SLPlugin` loads a media plugin library (`media_plugin_cef` for the web
//! through Dullahan / CEF; for video and audio streams `media_plugin_libvlc`
//! on macOS and `media_plugin_gstreamer` on Linux) and talks to the viewer
//! through LLSD XML messages on a loopback TCP socket; pixels arrive in a
//! shared memory segment. On Windows the browser plays the streams too. This crate is the viewer side
//! of that protocol, so the very same plugins as Firestorm's are used:
//!
//! * [`process::PluginProcess`]: LLPluginProcessParent (launch, handshake,
//!   heartbeat, shared memory, shutdown).
//! * [`media::MediaPlugin`]: LLPluginClassMedia (size negotiation, frames,
//!   events, input, navigation, transport, volume).
//! * `player`: the page of our own in which the browser plays a video or a
//!   sound.
//! * [`process::PluginPaths`]: where SLPlugin and the plugins are found
//!   (a folder chosen by the user, the viewer's own, else Aurora's pack).
//! * `cef_profile`: a folder of its own for each web page plugin's browser
//!   profile, removed once its process has ended; [`sweep_browser_profiles`]
//!   removes at start those no running viewer holds.
//! * `stream_volume` (Linux): a web page's volume, on the sound server.
//! * `sandbox` (Linux): no web page without Chromium's sandbox, nor past a
//!   memory limit.
//!
//! Derived from indra/llplugin of the Second Life / Firestorm viewer source,
//! Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project,
//! originally LGPL 2.1.

mod cef_profile;
mod file_picker;
pub mod media;
pub mod message;
mod player;
pub mod process;
#[cfg(target_os = "linux")]
mod sandbox;
mod shm;
#[cfg(target_os = "linux")]
mod stream_volume;

pub use cef_profile::{Locked, in_use as browser_profile_in_use, sweep as sweep_browser_profiles};
pub use media::{
    BrowserSettings, Cookie, EditCommand, Frame, KeyEvent, MediaEvent, MediaHost, MediaPlugin, MediaStatus, Modifiers, MouseEvent,
    Priority, Rect, browser_plays_video, host_for_mime, mime_from_scheme, next_power_of_2,
};
pub use message::PluginMessage;
pub use process::{PageStop, PluginPaths, PluginProcess, ProcState, WebPages};
