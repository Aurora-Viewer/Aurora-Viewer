//! Edits of a face's Blinn-Phong material wait until that material is known.
//!
//! An edit replaces the whole material: made before the face's own is loaded,
//! it would start from an empty one, or from one sent before somebody else
//! changed the face, and the region would lose every other setting. On
//! purpose, unlike the Second Life viewer and Firestorm
//! (LLSelectMgr::selectionSetMaterialParams, which starts from what the
//! viewer has at that moment). The edit is not kept for later either: its
//! values would come from the defaults the panel shows meanwhile.
//!
//! The user's own edits do not wait: the material just sent stands in until
//! the region's new one is loaded (`legacy_pending`).

use super::texture::Sel;
use crate::build::BuildTool;
use crate::scene::{Scene, legacy_mat::LegacyMaterial};
use crate::world::World;
use aurora_net::{NetCommand, build::BuildCmd};
use aurora_prim::te::TextureFace;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Updates of the object with the material of an edit before the last one can
/// still arrive this long after the region answered the last one.
const LATE_UPDATE: Duration = Duration::from_secs(10);

/// What the region answered to the materials sent for a face.
#[derive(Clone, Default)]
pub(in crate::build) struct SentMaterials {
    /// The requests, the last one at the end; those answered or given up are
    /// no longer in `BuildTool::caps`.
    pub tags: Vec<u64>,
    /// The material ids the region gave the face for them.
    pub ids: Vec<Uuid>,
    /// The answer to the last request: the id is not known when the answer
    /// does not name it.
    pub answered: Option<(Instant, Option<Uuid>)>,
    /// The last request failed: refused, or its answer was lost.
    pub failed: bool,
}

impl SentMaterials {
    /// The answer to one of the requests, with the material id it names for
    /// the face. Whether it was the first answer to the last one.
    pub fn answer(&mut self, tag: u64, new_id: Option<Uuid>, stored: bool) -> bool {
        self.ids.extend(new_id);
        if self.tags.last() != Some(&tag) || self.answered.is_some() || self.failed {
            return false;
        }
        if stored {
            self.answered = Some((Instant::now(), new_id));
        } else {
            self.failed = true;
        }
        true
    }
}

/// Whether a face's material is one sent from here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SentHere {
    Yes,
    /// The region gave the face a new material after one was sent, and did
    /// not say (yet) which one that is.
    Likely,
    No,
}

impl BuildTool {
    fn sent_here(&self, object: Uuid, face: u8, material: Uuid) -> SentHere {
        let key = (object, face);
        let Some((sent_for, sent)) = self.ui.legacy_pending.get(&key) else {
            return SentHere::No;
        };
        if *sent_for == material {
            return SentHere::Yes;
        }
        // a colour still being tried was not sent: the new material can only
        // be one sent before it
        let (sent, requests) = match self.ui.legacy_requests.get(&key) {
            Some(requests) if self.is_queued(requests) => match self.ui.before_preview.get(&key) {
                Some((Some((_, sent)), requests)) => (sent, requests.as_ref()),
                _ => return SentHere::No,
            },
            requests => (sent, requests),
        };
        let Some(requests) = requests else {
            return SentHere::Likely;
        };
        if requests.failed {
            return SentHere::No;
        }
        let open = requests.tags.iter().filter(|tag| self.caps.contains_key(tag)).count();
        match requests.answered {
            Some((_, last)) if last == Some(material) => SentHere::Yes,
            Some((at, _)) if requests.ids.contains(&material) && at.elapsed() < LATE_UPDATE => SentHere::Yes,
            // answers can arrive in another order than the edits were sent
            Some(_) if open > 0 => SentHere::Yes,
            Some((_, last)) if last.is_some() || sent.is_none() => SentHere::No,
            Some(_) => SentHere::Likely,
            // the last one is not answered: an earlier one's material, when
            // the region named it or has not answered that one either
            None if open > 1 || requests.ids.contains(&material) => SentHere::Yes,
            None => SentHere::Likely,
        }
    }

    /// The material last sent for a face, while it still counts although the
    /// face has another material id, loaded or not: one of an earlier edit.
    pub(super) fn newer_than_loaded(&self, object: Uuid, face: u8, material: Uuid) -> Option<&Option<LegacyMaterial>> {
        let key = (object, face);
        let last = self.ui.legacy_requests.get(&key).and_then(|requests| requests.answered?.1);
        if last == Some(material) || self.sent_here(object, face, material) != SentHere::Yes {
            return None;
        }
        self.ui.legacy_pending.get(&key).map(|(_, sent)| sent)
    }

    /// The material a resize starts from: the last one sent from here while it
    /// counts, else the region's. One that only may be sent from here does not
    /// count, also when the region does not know the one the face has now.
    pub(in crate::build) fn material_to_resize(
        &self,
        scene: Option<&Scene>,
        object: Uuid,
        face: u8,
        material: Uuid,
    ) -> Option<LegacyMaterial> {
        let sent = self.ui.legacy_pending.get(&(object, face));
        if let Some((_, sent)) = sent.filter(|(sent_for, _)| *sent_for == material) {
            return sent.clone();
        }
        if let Some(sent) = self.newer_than_loaded(object, face, material) {
            return sent.clone();
        }
        if let Some(loaded) = scene.and_then(|scene| scene.legacy_mats.peek(&material)) {
            return Some((*loaded).clone());
        }
        let own = self.sent_here(object, face, material) == SentHere::Yes;
        sent.filter(|_| own).and_then(|(_, sent)| sent.clone())
    }

    /// The face's own material is not known yet: it is neither loaded nor
    /// sent from here. One the region does not know, or cannot give, does not
    /// count: there is nothing to wait for.
    pub(super) fn material_loading(&self, scene: &Scene, world: &World, idx: usize, face: u8, te: &TextureFace) -> bool {
        self.material_unknown(scene, world, idx, face, te, false)
    }

    /// The same for a change that comes with another one: the alpha mode that
    /// follows a new picture, the repeats that follow a resize. The first can
    /// wait for the region's answer and the second can be left out, so a guess
    /// is not enough.
    pub(in crate::build) fn material_unsure(&self, scene: &Scene, world: &World, idx: usize, face: u8, te: &TextureFace) -> bool {
        self.material_unknown(scene, world, idx, face, te, true)
    }

    fn material_unknown(&self, scene: &Scene, world: &World, idx: usize, face: u8, te: &TextureFace, sure: bool) -> bool {
        let Some(object) = world.objects.get(idx) else { return false };
        self.material_missing(scene, world, idx, te)
            && match self.sent_here(object.full_id, face, te.material_id) {
                SentHere::Yes => false,
                SentHere::Likely => sure,
                SentHere::No => true,
            }
    }

    /// The region has a material for the face that is not loaded, and can
    /// still give it.
    pub(super) fn material_missing(&self, scene: &Scene, world: &World, idx: usize, te: &TextureFace) -> bool {
        let id = te.material_id;
        if id.is_nil() || scene.legacy_mats.peek(&id).is_some() || scene.legacy_mats.is_unknown(&id) {
            return false;
        }
        let region = world.objects.get(idx).map(|object| world.regions.get(&object.key.region));
        region.is_some_and(|region| region.is_none_or(|r| r.caps.is_empty() || r.caps.contains_key("RenderMaterials")))
    }

    /// Whether the material of one of these faces is still loading.
    pub(super) fn materials_loading(&self, scene: &Scene, world: &World, sel: &[Sel]) -> bool {
        sel.iter().any(|s| self.material_loading(scene, world, s.idx, s.face, &s.te))
    }

    /// The same before an edit: the user is told why nothing happens.
    pub(super) fn edit_must_wait(&mut self, scene: &Scene, world: &World, sel: &[Sel]) -> bool {
        let wait = self.materials_loading(scene, world, sel);
        if wait {
            self.say_material_loading();
        }
        wait
    }

    pub(super) fn say_material_loading(&mut self) {
        self.status = aurora_i18n::tr!("build-material-loading-wait").into();
    }

    /// The same after something else was done: a resize, or a Cancel.
    pub(in crate::build) fn say_material_left(&mut self) {
        self.status = aurora_i18n::tr!("build-material-loading-left").into();
    }

    /// The material an edit without a scene at hand starts from (the specular
    /// colour picker, `follow_color_materials`), `None` while it is loading.
    pub(super) fn color_material(&self, object: Uuid, face: u8, material: Uuid) -> Option<Option<LegacyMaterial>> {
        let key = (object, face);
        let sent = self.ui.legacy_pending.get(&key).map(|(_, sent)| sent.clone());
        let origin = self.sent_here(object, face, material);
        let loaded = self.ui.color_materials.get(&key);
        match loaded.filter(|(id, _)| *id == material).and_then(|(_, loaded)| loaded.as_ref()) {
            _ if origin == SentHere::Yes => sent,
            Some(loaded) => Some(loaded.clone()),
            None if origin == SentHere::Likely => sent,
            None if loaded.is_some() || sent.is_some() => None,
            None => Some(None),
        }
    }

    /// The face's material is certainly not one sent from here.
    pub(super) fn is_from_elsewhere(&self, object: Uuid, face: u8, material: Uuid) -> bool {
        self.sent_here(object, face, material) == SentHere::No
    }

    /// The last request is that of a colour still being tried, not sent yet.
    fn is_queued(&self, requests: &SentMaterials) -> bool {
        let last = requests.tags.last();
        self.color_preview
            .iter()
            .any(|command| matches!(command, NetCommand::Build(BuildCmd::Cap { tag, .. }) if Some(tag) == last))
    }

    /// Before a specular colour is tried on a face: what counts as sent from
    /// here now, for `take_back_preview`.
    pub(super) fn note_before_preview(&mut self, object: Uuid, face: u8) {
        let key = (object, face);
        let request = self.ui.legacy_requests.get(&key);
        if request.is_some_and(|request| self.is_queued(request)) {
            return;
        }
        let before = (self.ui.legacy_pending.get(&key).cloned(), request.cloned());
        self.ui.before_preview.insert(key, before);
    }

    /// The colour being tried is not sent any more, and the faces that show
    /// it go back to what they had before it.
    pub(super) fn take_back_preview(&mut self) {
        let faces: Vec<_> = self
            .ui
            .legacy_requests
            .iter()
            .filter(|(_, request)| self.is_queued(request))
            .map(|(key, _)| *key)
            .collect();
        for key in faces {
            let (sent, request) = self.ui.before_preview.remove(&key).unwrap_or_default();
            self.ui.legacy_pending.remove(&key);
            self.ui.legacy_requests.remove(&key);
            self.ui.legacy_pending.extend(sent.map(|sent| (key, sent)));
            self.ui.legacy_requests.extend(request.map(|request| (key, request)));
        }
        self.discard_color_edit();
    }

    /// Ask the region for the materials the Texture tab waits for: the scene
    /// asks only for those it draws, not for the one under a PBR material.
    pub(super) fn ask_for_materials(&self, scene: &mut Scene, world: &World, sel: &[Sel]) -> bool {
        let mut loading = false;
        for s in sel {
            if self.material_loading(scene, world, s.idx, s.face, &s.te)
                && let Some(object) = world.objects.get(s.idx)
            {
                loading = true;
                let cap = crate::scene::materials_cap(world, &object.key.region);
                scene.legacy_mats.get(&s.te.material_id, cap);
            }
        }
        loading
    }
}

/// The materials of the faces of an open specular colour picker, with their
/// ids: the last ones known. The inner `None` is a face without one, the
/// outer one a face whose material has not been loaded since it was opened.
pub(super) type LoadedMaterials = HashMap<(Uuid, u8), (Uuid, Option<Option<LegacyMaterial>>)>;

/// The faces a specular colour is being tried on, with what `legacy_pending`
/// and `legacy_requests` had for them before it.
pub(super) type BeforePreview = HashMap<(Uuid, u8), (Option<(Uuid, Option<LegacyMaterial>)>, Option<SentMaterials>)>;
