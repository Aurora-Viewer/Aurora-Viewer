// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llgesturemgr.cpp, newview/llgesturemgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLGestureMgr activation and sound protocol (Firestorm, LGPL 2.1).
//! Asset loading and parsing stay on the network/worker runtimes.
use super::{Session, emit};
use crate::types::NetEvent;
use aurora_msg::msgs::{ActivateGestures, DeactivateGestures, SoundTrigger, activate_gestures, deactivate_gestures};
use glam::Vec3;
use uuid::Uuid;

impl Session<'_> {
    pub(super) fn load_gesture(&self, item: Uuid, asset: Uuid, urgent: bool) {
        let Some(cap) = self.main_cap("ViewerAsset") else {
            emit(
                self.sh,
                NetEvent::GestureLoaded {
                    item,
                    asset,
                    raw: Vec::new(),
                    result: Err(aurora_i18n::tr!("gesture-load-unavailable").into()),
                },
            );
            return;
        };
        let http = self.sh.caps_http.clone();
        let events = self.sh.events.clone();
        tokio::spawn(async move {
            let loaded = crate::inventory::operations::preview_retried(&http, &cap, "gesture_id", asset, urgent).await;
            let (raw, result) = match loaded {
                Ok(data) => tokio::task::spawn_blocking(move || {
                    let result = aurora_assets::gesture::Gesture::decode(&data).map_err(|error| {
                        log::warn!("gesture asset {asset}: {error}");
                        aurora_i18n::tr!("gesture-invalid").to_owned()
                    });
                    (data, result)
                })
                .await
                .unwrap_or_else(|_| (Vec::new(), Err(aurora_i18n::tr!("gesture-invalid").into()))),
                Err(error) => (Vec::new(), Err(error)),
            };
            events.send(NetEvent::GestureLoaded { item, asset, raw, result });
        });
    }

    pub(super) fn set_gesture_active(&mut self, item: Uuid, asset: Uuid, active: bool) {
        if item.is_nil() {
            return;
        }
        if active {
            let mut message = ActivateGestures::default();
            message.agent_data.agent_id = self.agent_id();
            message.agent_data.session_id = self.session_id();
            message.data.push(activate_gestures::Data {
                item_id: item,
                asset_id: asset,
                gesture_flags: 0,
            });
            self.send_main(&message, true);
        } else {
            let mut message = DeactivateGestures::default();
            message.agent_data.agent_id = self.agent_id();
            message.agent_data.session_id = self.session_id();
            message.data.push(deactivate_gestures::Data {
                item_id: item,
                gesture_flags: 0,
            });
            self.send_main(&message, true);
        }
    }

    pub(super) fn gesture_sound(&mut self, asset: Uuid, position: Vec3) {
        if asset.is_nil() || !position.is_finite() {
            return;
        }
        let Some(sim) = self.main.and_then(|addr| self.sims.get(&addr)) else {
            return;
        };
        let mut message = SoundTrigger::default();
        message.sound_data.sound_id = asset;
        message.sound_data.handle = sim.handle;
        message.sound_data.position = position;
        message.sound_data.gain = 1.0;
        self.send_main(&message, false);
    }
}
