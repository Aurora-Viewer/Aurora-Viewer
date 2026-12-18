// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llavatarpropertiesprocessor.cpp,
//   newview/llavatarpropertiesprocessor.h, newview/llviewermenu.cpp,
//   newview/llvoavatarself.cpp, newview/llvoavatarself.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Refresh textures" and "Force appearance update (rebake)", after
//! Firestorm's Object.TexRefresh / Avatar.TexRefresh and
//! handle_rebake_textures (indra/newview/llviewermenu.cpp, originally LGPL
//! 2.1): the textures are forgotten and downloaded again
//! (`TextureStreamer::refresh`), and for a rebake the server is asked to
//! bake our outfit again (`World::rebake`) — or, on a region without a
//! baking of its own, our own bakes are composed and uploaded again
//! (`local_bakes.rs`).

use super::App;
use crate::scene::avatar;
use aurora_net::NetCommand;
use std::time::Instant;
use uuid::Uuid;

impl App {
    /// Object.TexRefresh (handle_object_tex_refresh): every texture of the
    /// linkset, those of its faces, of their materials (normal, specular,
    /// glTF maps) and its sculpt map, as the selection a right click makes.
    pub(super) fn refresh_object_textures(&mut self, id: Uuid) {
        let Some(idx) = self.world.objects.index_of_uuid(&id) else {
            return;
        };
        let root = super::context_menu::linkset_root(&self.world, idx);
        let mut ids: Vec<Uuid> = Vec::new();
        for prim in crate::build::family(&self.world, root) {
            for t in self.scene.gpu.get(prim).map_or(&[][..], |g| &g.tex_ids[..]) {
                if !ids.contains(t) {
                    ids.push(*t);
                }
            }
        }
        let asked = ids.iter().filter(|t| self.scene.textures.refresh(t)).count();
        log::info!("refresh textures of object {id}: {asked} textures");
    }

    /// Avatar.TexRefresh (avatar_tex_refresh): its bakes are downloaded
    /// again, and the simulator is asked for its appearance anew
    /// (sendAvatarTexturesRequest).
    pub(super) fn refresh_avatar_textures(&mut self, id: Uuid) {
        let Some(idx) = self.world.objects.index_of_uuid(&id) else {
            return;
        };
        let bakes = avatar::refreshable_bakes(|te| self.world.bake_texture(idx, te));
        let asked = bakes.iter().filter(|t| self.scene.textures.refresh(t)).count();
        log::info!("refresh textures of avatar {id}: {asked} bakes");
        self.send(NetCommand::AvatarTexturesRequest(id));
    }

    /// Advanced.RebakeTextures (handle_rebake_textures): the server bakes
    /// our outfit again (`World::rebake`) and our bakes are downloaded again
    /// (FIRE-11800). Its local parts have no counterpart here: the mesh LOD
    /// reset and the region-crossing flag are not ported. On a region
    /// without a baking of its own there is no server to ask: the bakes are
    /// composed and uploaded again, as its RebakeAvatarTextures does
    /// (`local_bakes.rs`).
    pub(super) fn rebake(&mut self) {
        if !self.in_world() {
            return;
        }
        if self.world.bakes_locally() {
            if self.local_bakes.rebake(Instant::now()) {
                log::info!("rebake: baking our own appearance again");
            }
        } else {
            log::info!("rebake: asking the server for a new appearance");
            self.world.rebake();
            for cmd in std::mem::take(&mut self.world.outfit.commands) {
                self.send(cmd);
            }
        }
        let me = self.world.agent_id;
        self.refresh_avatar_textures(me);
    }
}
