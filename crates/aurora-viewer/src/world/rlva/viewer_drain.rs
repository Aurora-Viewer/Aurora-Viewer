// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/rlvextensions.cpp
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Drain one owned viewer item at a time. The caller keeps the batch
//! and handles other commands before advancing to the next item.
use super::{Command, Param, Rlva, Uuid};

impl Rlva {
    pub(crate) fn drain_version(&mut self, actor: Uuid, command: &Command) -> bool {
        let Param::Reply(channel) = command.param else { return false };
        let Some(kind) = super::dictionary::version_kind(&command.behaviour) else {
            return false;
        };
        let text = self.version.answer(actor, kind, command);
        if let Some(text) = text {
            self.publish_inline(channel, &command.behaviour, text);
            return true;
        }
        false
    }
}

/// Sampled for one command, so a write can affect the very next read.
pub(crate) struct ViewerFacts {
    pub aspect: f32,
    pub distance: f32,
    pub fov: f32,
    pub pelvis: f32,
}

pub(crate) enum ViewerStep {
    Handled,
    HeightChanged,
    Camera,
}

impl crate::world::World {
    pub(crate) fn rlva_viewer_step(&mut self, actor: Uuid, c: &Command, facts: ViewerFacts) -> ViewerStep {
        if self.rlva.drain_version(actor, c) {
            return ViewerStep::Handled;
        }
        if let Param::Reply(channel) = c.param {
            let reply = if let Some(text) = self.rlva.inline_at_receipt(actor, c) {
                Some(text)
            } else if c.behaviour.starts_with("getdebug_") {
                let text = match c.behaviour.as_str() {
                    "getdebug_avatarsex" => self.rlva.pseudo_sex.as_deref().map_or_else(
                        || {
                            self.visual_params(&self.agent_id)
                                .map(|values| {
                                    u8::from(self.avatar_lib.shape_params.weights(values).get(&80).copied().unwrap_or(0.0) > 0.5)
                                        .to_string()
                                })
                                .unwrap_or_default()
                        },
                        str::to_owned,
                    ),
                    "getdebug_aspectratio" => {
                        format!("{:.3}", facts.aspect)
                    }
                    "getdebug_renderresolutiondivisor" => self.rlva.resolution_divisor.unwrap_or(1).to_string(),
                    "getdebug_windlightuseatmosshaders" => "1".to_owned(),
                    "getdebug_restrainedloveforbidgivetorlv" => u8::from(!self.rlva.preferences.allow_shared_offers).to_string(),
                    "getdebug_restrainedlovenosetenv" => u8::from(!self.rlva.preferences.allow_environment_locks).to_string(),
                    _ => String::new(),
                };

                Some(text)
            } else if c.behaviour == "getheightoffset" {
                Some(if c.option.is_empty() {
                    format!("{:.2}", self.hover_height.value() * 100.0)
                } else {
                    String::new()
                })
            } else {
                self.rlva.camera_reply(c, facts.distance, facts.fov)
            };
            if let Some(text) = reply {
                self.rlva.reply(channel, &c.behaviour, text);
            }
            return ViewerStep::Handled;
        }
        if self.rlva.debug_force(actor, c) || self.rlva.camera_force(actor, c) {
            return ViewerStep::Handled;
        }
        if c.behaviour == "adjustheight" {
            if self.hover_height_available()
                && let Some(height) = super::camera::height_offset(&c.option, facts.pelvis)
            {
                self.hover_height.preview(height);
                self.hover_height.commit();
                return ViewerStep::HeightChanged;
            }
            return ViewerStep::Handled;
        }
        ViewerStep::Camera
    }
}
