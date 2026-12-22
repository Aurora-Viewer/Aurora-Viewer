//! The Dev Toolbox's "Debug to log" / "Debug to clipboard" (J1, J2): what
//! the scene draws of the target (the avatars near us, or the selection),
//! face by face, or of the objects and worn items around when there is no
//! target, so that a rendering report from the grid can be read from the
//! log or from a pasted copy alone. Faces and prims that read the same are
//! written once. It only reads the scene: nothing here changes what is
//! drawn.

use super::jobs::AlphaKind;
use super::{FaceDraw, GeomState, GpuGeom, ObjGpu, Pass, Scene, avatar, classify, legacy_mat, te_invisible};
use crate::world::World;
use crate::world::inventory::asset_ids::AssetIds;
use crate::world::objects::Object;
use aurora_prim::te::{TRANSPARENT_TEXTURE, TextureFace};
use aurora_render::Renderer;
use glam::Vec3;
use std::time::Instant;
use uuid::Uuid;

/// How the face of vertices `a` lies on the face of vertices `b` of the same
/// prim, placed by `model`: how many vertices of `a` are vertices of `b` too
/// (the same triangles given to two faces share them all), and, for a sample
/// of those that are not, the median distance (m) to the nearest vertex of
/// `b`: about the gap between two shells cut alike.
fn layer_gap(a: &[[f32; 3]], b: &[[f32; 3]], model: glam::Mat4) -> (usize, f32) {
    let bits = |p: &[f32; 3]| p.map(f32::to_bits);
    let of_b: std::collections::HashSet<[u32; 3]> = b.iter().map(bits).collect();
    let apart: Vec<&[f32; 3]> = a.iter().filter(|p| !of_b.contains(&bits(p))).collect();
    let shared = a.len() - apart.len();
    let placed: Vec<Vec3> = b.iter().map(|p| model.transform_point3(Vec3::from_array(*p))).collect();
    let step = apart.len().div_ceil(32).max(1);
    let mut gaps: Vec<f32> = apart
        .iter()
        .step_by(step)
        .map(|p| {
            let p = model.transform_point3(Vec3::from_array(**p));
            placed.iter().map(|q| q.distance_squared(p)).fold(f32::INFINITY, f32::min).sqrt()
        })
        .filter(|d| d.is_finite())
        .collect();
    gaps.sort_by(f32::total_cmp);
    (shared, gaps.get(gaps.len() / 2).copied().unwrap_or(0.0))
}

/// Avatars nearer than this (m) get every face of what they wear written,
/// when nothing is selected.
pub const DETAIL_RADIUS: f32 = 3.0;
/// Avatars whose attachments get their summary line (m).
pub const WORN_RADIUS: f32 = 10.0;
/// Prim lines per attachment and per press: a mesh body of a few hundred
/// prims keeps the log readable.
const PRIMS_PER_ATTACHMENT: usize = 64;
const PRIMS_PER_PRESS: usize = 600;

/// The name of a worn or selected object (ObjectProperties), when known.
pub type Names<'a> = &'a dyn Fn(&Uuid) -> Option<String>;

/// What a press writes face by face: the selected linksets when the build
/// tools have a selection, else what the avatars within [`DETAIL_RADIUS`]
/// wear. Taken at the press, written once the names asked have come.
#[derive(Debug, Clone, Default)]
pub struct DescribeScope {
    /// Roots of the selected linksets (object slots).
    pub selected: Vec<usize>,
    /// The avatars whose attachments are detailed.
    pub avatars: Vec<Uuid>,
}

impl DescribeScope {
    /// Nothing to detail: the press then writes the objects and the worn
    /// items around instead.
    pub fn is_empty(&self) -> bool {
        self.selected.is_empty() && self.avatars.is_empty()
    }

    /// The first line of a press: what it details (`me`: our agent, the
    /// Dev Toolbox's "My avatar" target).
    pub fn summary(&self, me: Uuid) -> String {
        if self.selected.is_empty() && self.avatars == [me] {
            return "describe: our own avatar, detailed face by face".to_string();
        }
        format!(
            "describe: {} selected linksets, {} avatars within {DETAIL_RADIUS} m detailed face by face",
            self.selected.len(),
            self.avatars.len()
        )
    }

    /// Roots of the linksets the press details.
    pub fn roots(&self, world: &World) -> Vec<usize> {
        let mut out = self.selected.clone();
        for id in &self.avatars {
            if let Some(av) = world.objects.index_of_uuid(id).and_then(|i| world.objects.get(i)) {
                out.extend_from_slice(world.objects.children_of(&av.key));
            }
        }
        out
    }
}

/// The prims of a linkset, root first (seated avatars left out).
fn linkset(world: &World, root: usize) -> Vec<usize> {
    let mut prims = vec![root];
    if let Some(o) = world.objects.get(root) {
        prims.extend(
            world
                .objects
                .children_of(&o.key)
                .iter()
                .copied()
                .filter(|&i| world.objects.get(i).is_some_and(|c| !c.is_avatar())),
        );
    }
    prims
}

/// The root of the linkset of a prim: the prim whose parent is an avatar
/// (an attachment) or nothing.
fn linkset_root(world: &World, mut idx: usize) -> usize {
    for _ in 0..super::sync_sets::MAX_DEPTH {
        let Some(parent) = world.objects.get(idx).and_then(|o| world.objects.parent_of(o)) else {
            break;
        };
        if world.objects.get(parent).is_none_or(|p| p.is_avatar()) {
            break;
        }
        idx = parent;
    }
    idx
}

fn legacy_mode(mode: u8) -> &'static str {
    match mode {
        legacy_mat::alpha_mode::NONE => "none",
        legacy_mat::alpha_mode::BLEND => "blend",
        legacy_mat::alpha_mode::MASK => "mask",
        legacy_mat::alpha_mode::EMISSIVE => "emissive",
        _ => "unknown",
    }
}

fn gltf_mode(mode: u8) -> &'static str {
    match mode {
        0 => "opaque",
        1 => "blend",
        2 => "mask",
        _ => "unknown",
    }
}

/// A texture-entry color: rgb, and the alpha as received with three
/// decimals (0.004 is the smallest non-zero one).
fn rgba(c: [f32; 4]) -> String {
    format!("{:.2},{:.2},{:.2},{:.3}", c[0], c[1], c[2], c[3])
}

/// Face indices as ranges ("0-3,6"), from sorted indices.
fn index_ranges(ix: &[usize]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < ix.len() {
        let start = ix[i];
        while i + 1 < ix.len() && ix[i + 1] == ix[i] + 1 {
            i += 1;
        }
        if !out.is_empty() {
            out.push(',');
        }
        if ix[i] == start {
            out.push_str(&start.to_string());
        } else {
            out.push_str(&format!("{start}-{}", ix[i]));
        }
        i += 1;
    }
    out
}

/// The faces of a prim, those that read the same written once with their
/// indices: a mesh body's eight faces hidden alike make one bracket, which
/// keeps a copy short enough to paste in a message.
fn grouped_faces(faces: &[(usize, String)]) -> String {
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (fi, desc) in faces {
        match groups.iter_mut().find(|(d, _)| *d == desc.as_str()) {
            Some((_, ix)) => ix.push(*fi),
            None => groups.push((desc, vec![*fi])),
        }
    }
    groups.iter().map(|(d, ix)| format!(" [{} {d}]", index_ranges(ix))).collect()
}

/// Prim lines that read the same but for the prim's id, written once with
/// how many more there are (the prims of a mesh body hidden by its HUD).
fn merge_alike(lines: Vec<(Uuid, String)>) -> Vec<String> {
    let mut groups: Vec<(Uuid, String, usize)> = Vec::new();
    for (id, body) in lines {
        match groups.iter_mut().find(|(_, b, _)| *b == body) {
            Some(g) => g.2 += 1,
            None => groups.push((id, body, 0)),
        }
    }
    groups
        .into_iter()
        .map(|(id, body, more)| match more {
            0 => format!("prim {id} {body}"),
            n => format!("prim {id} and {n} more alike {body}"),
        })
        .collect()
}

impl Scene {
    /// Scene-space position of an object as drawn.
    fn drawn_position(world: &World, idx: usize) -> Option<Vec3> {
        Self::object_transform(world, idx, Instant::now(), 0).map(|t| t.0)
    }

    /// The other avatars within `radius` m of ours, nearest first (drawn
    /// positions: a seated avatar's own position is relative to its seat).
    pub fn avatars_near(world: &World, radius: f32) -> Vec<(f32, Uuid)> {
        let Some(me) = world
            .objects
            .index_of_uuid(&world.agent_id)
            .and_then(|i| Self::drawn_position(world, i))
        else {
            return Vec::new();
        };
        let mut near: Vec<(f32, Uuid)> = world
            .objects
            .iter()
            .filter(|(_, o)| o.is_avatar() && o.full_id != world.agent_id)
            .filter_map(|(i, o)| Some((Self::drawn_position(world, i)?.distance(me), o.full_id)))
            .filter(|(d, _)| *d < radius)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near
    }

    /// What a press of the button details (`selected`: the slots the build
    /// tools have selected).
    pub fn describe_scope(&self, world: &World, selected: &[usize]) -> DescribeScope {
        if !selected.is_empty() {
            let mut roots: Vec<usize> = Vec::new();
            for &i in selected {
                let root = linkset_root(world, i);
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
            return DescribeScope {
                selected: roots,
                avatars: Vec::new(),
            };
        }
        DescribeScope {
            selected: Vec::new(),
            avatars: Self::avatars_near(world, DETAIL_RADIUS).into_iter().map(|(_, id)| id).collect(),
        }
    }

    /// The worn part of a press: the selected linksets face by face, then
    /// the attachments of the avatars of `scope` face by face; with an empty
    /// scope, those of the avatars within [`WORN_RADIUS`] summed up.
    pub fn describe_worn(&self, world: &World, renderer: &Renderer, scope: &DescribeScope, names: Names, ids: &AssetIds) {
        log::info!("{}", scope.summary(world.agent_id));
        let mut budget = PRIMS_PER_PRESS;
        for &root in &scope.selected {
            self.log_selected(world, renderer, root, names, ids, &mut budget);
        }
        // the Dev Toolbox's "My avatar": ours, which `avatars_near` leaves out
        if scope.avatars.contains(&world.agent_id) {
            self.log_attachments(world, world.agent_id, renderer, names, ids, Some(&mut budget));
        }
        for (_, id) in Self::avatars_near(world, WORN_RADIUS) {
            let detail = scope.avatars.contains(&id);
            // a press with a target writes that target only
            if !detail && !scope.is_empty() {
                continue;
            }
            self.log_attachments(world, id, renderer, names, ids, detail.then_some(&mut budget));
        }
    }

    /// Diagnostic: [`Self::log_attachments`] of the other avatars within
    /// `radius` m of ours, the nearest first, without the faces.
    pub fn log_attachments_near(&self, world: &World, radius: f32, renderer: &Renderer, ids: &AssetIds) {
        for (_, id) in Self::avatars_near(world, radius) {
            self.log_attachments(world, id, renderer, &|_| None, ids, None);
        }
    }

    /// A selected linkset, face by face: as an attachment of its wearer, or
    /// as an object of the world.
    fn log_selected(&self, world: &World, renderer: &Renderer, root: usize, names: Names, ids: &AssetIds, budget: &mut usize) {
        let Some(o) = world.objects.get(root) else {
            return;
        };
        let wearer = world
            .objects
            .parent_of(o)
            .and_then(|p| world.objects.get(p))
            .filter(|p| p.is_avatar());
        match wearer {
            Some(av) => {
                log::info!("selected: worn by {}", Self::avatar_label(world, av));
                self.log_attachment(world, renderer, root, names, ids, Some(budget));
            }
            None => {
                let prims = linkset(world, root);
                log::info!(
                    "selected object '{}' {}: {} prims",
                    names(&o.full_id).unwrap_or_else(|| "?".into()),
                    o.full_id,
                    prims.len()
                );
                let lines: Vec<(Uuid, String)> = prims
                    .iter()
                    .filter_map(|&i| {
                        let o = world.objects.get(i)?;
                        Some((o.full_id, self.prim_faces_body(world, renderer, o, self.gpu.get(i)?, ids)))
                    })
                    .collect();
                Self::log_prim_lines(&merge_alike(lines), Some(budget));
            }
        }
    }

    /// An avatar for the log: display and user names, legacy name, id.
    fn avatar_label(world: &World, av: &Object) -> String {
        format!(
            "'{}' (legacy name {}, {})",
            world.social.name_of(&av.full_id),
            av.display_name().unwrap_or_default(),
            av.full_id
        )
    }

    /// Diagnostic: one log line per attachment of an avatar (name, mesh /
    /// rigged, faces drawn and left out, position relative to the avatar),
    /// then the faces whose base texture does not show (not loaded, slot
    /// not the streamer's, or the renderer still holding the placeholder).
    /// `detail`: every prim's faces too, within that many prim lines left.
    pub fn log_attachments(
        &self,
        world: &World,
        avatar: Uuid,
        renderer: &Renderer,
        names: Names,
        ids: &AssetIds,
        mut detail: Option<&mut usize>,
    ) {
        let Some(aidx) = world.objects.index_of_uuid(&avatar) else {
            return;
        };
        let Some(av) = world.objects.get(aidx) else {
            return;
        };
        let me = world
            .objects
            .index_of_uuid(&world.agent_id)
            .and_then(|i| Self::drawn_position(world, i));
        let distance = Self::drawn_position(world, aidx).zip(me).map_or(0.0, |(a, b)| a.distance(b));
        log::info!(
            "attachments of {} ({distance:.1} m away, faces {}): root offset {:.3} m, appearance params {}",
            Self::avatar_label(world, av),
            if detail.is_some() { "detailed" } else { "summed up" },
            world.avatar_shape_dz.get(&avatar).copied().unwrap_or(0.0) + world.appearance_hover(&avatar),
            world.visual_params(&avatar).map(|v| v.len()).unwrap_or(0)
        );
        // issue #2747: an avatar in its system body, as if nothing it wears
        // came; the list tells which of the simulator's never arrived
        if let Some(worn) = world.worn_vs_listed(aidx) {
            log::info!("  {}", worn.line());
        }
        for (te, name, _) in avatar::BAKES {
            if let Some(t) = world.bake_texture(aidx, te) {
                // our own bakes are ours; those of the others follow the rule
                let shown = if avatar == world.agent_id {
                    t.to_string()
                } else {
                    ids.id(t).to_string()
                };
                log::info!("  bake {name}: {shown} — {}", self.textures.describe(&t));
            }
        }
        for &att in world.objects.children_of(&av.key) {
            self.log_attachment(world, renderer, att, names, ids, detail.as_deref_mut());
        }
    }

    /// One attachment: its summary line, then its prims face by face when
    /// `detail` is given or when it shows the head bake.
    fn log_attachment(&self, world: &World, renderer: &Renderer, att: usize, names: Names, ids: &AssetIds, detail: Option<&mut usize>) {
        let Some(root) = world.objects.get(att).filter(|o| !o.is_avatar()) else {
            return;
        };
        let table = &renderer.textures;
        let wearer = world.objects.parent_of(root).and_then(|p| world.objects.get(p));
        let apos = world
            .objects
            .parent_of(root)
            .and_then(|p| Self::drawn_position(world, p))
            .unwrap_or(Vec3::ZERO);
        // our own attachments: the inventory item; the others': the name
        // ObjectProperties gave (asked by the press, app/describe.rs)
        let name = root
            .attachment_item_id()
            .and_then(|id| world.inventory.items.get(&id))
            .map(|i| i.name.clone())
            .or_else(|| names(&root.full_id))
            .unwrap_or_else(|| "?".into());
        let prims = linkset(world, att);
        // a linkset showing the head bake is always detailed
        let head_set = prims.iter().any(|&i| {
            world
                .objects
                .get(i)
                .and_then(|o| o.te.as_ref())
                .is_some_and(|t| t.faces.iter().any(|f| f.texture == avatar::BAKES[0].2))
        });
        let alpha = &self.textures.alpha_by_slot;
        let (mut meshes, mut rigged, mut faces, mut shown, mut pending, mut empty) = (0, 0, 0, 0, 0, 0);
        let (mut te_zero, mut no_tris) = (0, 0);
        let mut suspects: Vec<String> = Vec::new();
        // (prim, face, description): faces of a prim alike are written once
        let mut gltf_faces: Vec<(Uuid, usize, String)> = Vec::new();
        let mut prim_lines: Vec<(Uuid, String)> = Vec::new();
        let mut layer_lines: Vec<String> = Vec::new();
        let mut far = 0.0f32;
        for &i in &prims {
            let Some(o) = world.objects.get(i) else {
                continue;
            };
            if o.visual_volume().is_mesh() {
                meshes += 1;
                if o.visual_volume()
                    .sculpt
                    .and_then(|s| self.meshes.meta(&s.texture))
                    .is_some_and(|m| m.skin.is_some())
                {
                    rigged += 1;
                }
            }
            let Some(g) = self.gpu.get(i) else {
                continue;
            };
            if g.geom.is_none() {
                pending += 1;
            }
            if g.faces.is_empty() {
                empty += 1;
            }
            let (zero, none) = self.left_out(o, g);
            te_zero += zero;
            no_tris += none;
            for f in &g.faces {
                let fi = f.te_index as usize;
                faces += 1;
                let a = alpha.get(f.base_slot as usize).copied().unwrap_or(AlphaKind::Opaque);
                if classify(f, a) != Pass::Hidden {
                    shown += 1;
                }
                let gltf = self.gltf_face_desc(world, o, fi, ids);
                if let Some(why) = self.textures.face_problem(&f.tex_id, f.base_slot, table) {
                    suspects.push(format!(
                        "  face {} #{fi}: {why} — tex {} ({}), slot {} = {}, maps {:?}, {}",
                        o.full_id,
                        ids.id(f.tex_id),
                        self.textures.describe(&f.tex_id),
                        f.base_slot,
                        table.describe(f.base_slot),
                        f.aux_tex.map(|t| ids.id(t)),
                        gltf.as_deref().unwrap_or("no glTF material")
                    ));
                }
                if let Some(desc) = gltf {
                    let tf = o.te.as_ref().map(|t| *t.face(fi)).unwrap_or_default();
                    gltf_faces.push((
                        o.full_id,
                        fi,
                        format!(
                            "{desc}, drawn with base {} ({}), maps {:?}, texture entry {} unused",
                            ids.id(f.tex_id),
                            self.textures.describe(&f.tex_id),
                            f.aux_tex.map(|t| ids.id(t)),
                            ids.id(tf.texture)
                        ),
                    ));
                }
            }
            if !g.faces.is_empty() {
                far = far.max(g.center.distance(apos));
            }
            layer_lines.extend(self.blended_layers(renderer, o, g));
            if head_set || detail.is_some() {
                prim_lines.push((o.full_id, self.prim_faces_body(world, renderer, o, g, ids)));
            }
        }
        log::info!(
            "attachment '{name}' {} point {}: {} prims ({meshes} mesh, {rigged} rigged, {pending} without geometry, {empty} with no face drawn), faces {shown}/{faces} drawn, left out {te_zero} with texture-entry alpha 0 and {no_tris} without triangles, farthest center {far:.2} m from the avatar, root offset {:.3?} on its point",
            root.full_id,
            root.attachment_point(),
            prims.len(),
            root.position
        );
        for line in &layer_lines {
            log::info!("{line}");
        }
        // the head linkset is detailed outside the budget, as before
        Self::log_prim_lines(&merge_alike(prim_lines), detail.filter(|_| !head_set));
        // legacy materials of our own attachments (normal / specular maps)
        if wearer.is_some_and(|w| w.full_id == world.agent_id) {
            let mut seen: Vec<Uuid> = Vec::new();
            for &i in &prims {
                let Some(te) = world.objects.get(i).and_then(|o| o.te.as_ref()) else {
                    continue;
                };
                for f in &te.faces {
                    if f.material_id.is_nil() || seen.contains(&f.material_id) {
                        continue;
                    }
                    seen.push(f.material_id);
                    if let Some(lm) = self.legacy_mats.peek(&f.material_id) {
                        log::info!(
                            "  material {}: normal {} ({}) x{:.2?}, specular {} ({}) x{:.2?}, color {:?} exp {} env {} alpha mode {}",
                            ids.id(f.material_id),
                            ids.id(lm.normal_map),
                            self.textures.describe(&lm.normal_map),
                            &lm.normal_st[..2],
                            ids.id(lm.specular_map),
                            self.textures.describe(&lm.specular_map),
                            &lm.specular_st[..2],
                            lm.specular_color,
                            lm.specular_exp,
                            lm.env_intensity,
                            lm.diffuse_alpha_mode
                        );
                    }
                }
            }
        }
        let more = suspects.len().saturating_sub(24);
        for line in suspects.iter().take(24) {
            log::info!("{line}");
        }
        if more > 0 {
            log::info!("  … {more} more faces with a texture problem");
        }
        // glTF faces: material, whether it loaded, override (they are
        // drawn with the material's base color texture, never with the
        // texture entry's); the faces of a prim alike on one line
        let mut grouped: Vec<(Uuid, &str, Vec<usize>)> = Vec::new();
        for (id, fi, desc) in &gltf_faces {
            match grouped.iter_mut().find(|(i, d, _)| i == id && *d == desc.as_str()) {
                Some((_, _, ix)) => ix.push(*fi),
                None => grouped.push((*id, desc, vec![*fi])),
            }
        }
        let more = grouped.len().saturating_sub(24);
        for (id, desc, ix) in grouped.iter().take(24) {
            log::info!("  glTF face {id} #{}: {desc}", index_ranges(ix));
        }
        if more > 0 {
            log::info!("  … {more} more glTF faces");
        }
    }

    /// Prim lines within the budget (all of them without one).
    fn log_prim_lines(lines: &[String], budget: Option<&mut usize>) {
        let shown = match budget {
            Some(left) => {
                let n = lines.len().min(PRIMS_PER_ATTACHMENT).min(*left);
                *left -= n;
                n
            }
            None => lines.len(),
        };
        for line in &lines[..shown] {
            log::info!("  {line}");
        }
        if lines.len() > shown {
            log::info!(
                "  … {} more prims not detailed (at most {PRIMS_PER_ATTACHMENT} per attachment and {PRIMS_PER_PRESS} per press)",
                lines.len() - shown
            );
        }
    }

    /// The geometry of a prim, when built.
    fn ready_geom(&self, g: &ObjGpu) -> Option<&GpuGeom> {
        match &self.geoms.get(&g.geom?)?.state {
            GeomState::Ready(geom) => Some(&**geom),
            _ => None,
        }
    }

    fn geom_state(&self, g: &ObjGpu) -> &'static str {
        match g.geom.map(|k| self.geoms.get(&k).map(|e| &e.state)) {
            None => "none",
            Some(None) => "released",
            Some(Some(GeomState::Pending)) => "pending",
            Some(Some(GeomState::Refused)) => "waiting for GPU memory",
            Some(Some(GeomState::Failed)) => "failed",
            Some(Some(GeomState::Ready(_))) => "ready",
        }
    }

    /// Faces of a prim that `rebuild_faces` left out: (texture-entry alpha
    /// 0 without a glTF material, LL's PASS_ALPHA_INVISIBLE; without
    /// triangles at the level of detail drawn).
    fn left_out(&self, o: &Object, g: &ObjGpu) -> (usize, usize) {
        let Some(geom) = self.ready_geom(g) else {
            return (0, 0);
        };
        let (mut zero, mut none) = (0, 0);
        for (fi, face) in geom.faces.iter().enumerate() {
            if g.faces.iter().any(|f| f.te_index as usize == fi) {
                continue;
            }
            match face {
                None => none += 1,
                Some(_) if te_invisible(o, fi) => zero += 1,
                Some(_) => {}
            }
        }
        (zero, none)
    }

    /// A texture for the log: a bake slot by name, the transparent texture
    /// called so, else its id and state.
    fn texture_label(&self, id: &Uuid, ids: &AssetIds) -> String {
        if let Some((_, name)) = avatar::bake_slot_for(id) {
            return format!("bake:{name}");
        }
        let transparent = if *id == TRANSPARENT_TEXTURE { "transparent texture, " } else { "" };
        format!("{} ({transparent}{})", ids.id(*id), self.textures.describe(id))
    }

    /// One prim, every face of its texture entry: drawn (with everything
    /// that chose its pass) or left out (and why), so that a see-through or
    /// missing part can be told from a creator's choice.
    /// The line after the prim's id (see [`merge_alike`]); the faces that
    /// read the same are written once (see [`grouped_faces`]).
    fn prim_faces_body(&self, world: &World, renderer: &Renderer, o: &Object, g: &ObjGpu, ids: &AssetIds) -> String {
        let geom = self.ready_geom(g);
        let te_faces = o.te.as_ref().map_or(0, |t| t.faces.len());
        let count = geom.map_or(te_faces, |geom| geom.faces.len());
        let volume = o.visual_volume();
        let kind = match (volume.is_mesh(), g.rigged, volume.sculpt.is_some()) {
            (true, true, _) => "rigged mesh",
            (true, false, _) => "mesh",
            (false, _, true) => "sculpt",
            _ => "prim",
        };
        let alpha = &self.textures.alpha_by_slot;
        let (mut zero, mut none, mut hidden) = (0, 0, 0);
        let mut faces: Vec<(usize, String)> = Vec::with_capacity(count);
        for fi in 0..count {
            let tf = o.visual_texture_face(fi);
            if let Some(f) = g.faces.iter().find(|f| f.te_index as usize == fi) {
                let a = alpha.get(f.base_slot as usize).copied().unwrap_or(AlphaKind::Opaque);
                let pass = classify(f, a);
                if pass == Pass::Hidden {
                    hidden += 1;
                }
                faces.push((fi, self.drawn_face(world, renderer, o, fi, &tf, f, a, pass, ids)));
                continue;
            }
            let why = match geom.map(|geom| geom.faces[fi].is_some()) {
                None => "no geometry",
                Some(false) => {
                    none += 1;
                    "no triangles at this level of detail"
                }
                Some(true) if te_invisible(o, fi) => {
                    // its texture and material do not show: the alpha only
                    // (0.004 is the smallest one a creator can set)
                    zero += 1;
                    faces.push((fi, format!("left out: texture-entry alpha {:.3}", tf.color[3])));
                    continue;
                }
                Some(true) => "not built",
            };
            let legacy = if tf.material_id.is_nil() {
                "-".to_string()
            } else {
                ids.id(tf.material_id).to_string()
            };
            let gltf = o.visual_material(fi).map_or_else(|| "-".to_string(), |id| ids.id(id).to_string());
            faces.push((
                fi,
                format!(
                    "left out: {why}, tex {}, rgba {}, legacy material {legacy}, glTF material {gltf}",
                    self.texture_label(&tf.texture, ids),
                    rgba(tf.color)
                ),
            ));
        }
        // geometry and counts only when they say something
        let geometry = match self.geom_state(g) {
            "ready" => String::new(),
            state => format!(", geometry {state}"),
        };
        let mut head = format!("({kind}, lod {}{geometry})", g.lod);
        if count > 0 && zero == count {
            // a prim a body HUD hid whole: one short line, merged with the
            // others alike (see `merge_alike`)
            return format!("{head}: all {count} faces left out for texture-entry alpha 0");
        }
        if g.hud {
            head.push_str(&self.hud_geometry(world, renderer, o, g, ids));
        }
        let mut counts = vec![if g.faces.is_empty() {
            "no faces drawn".to_string()
        } else {
            format!("{}/{count} faces drawn", g.faces.len())
        }];
        for (n, what) in [
            (zero, "left out for texture-entry alpha 0"),
            (none, "without triangles"),
            (hidden, "hidden"),
        ] {
            if n > 0 {
                counts.push(format!("{n} {what}"));
            }
        }
        format!("{head}: {}:{}", counts.join(", "), grouped_faces(&faces))
    }

    /// The blended faces of a prim that is not rigged, when it has several:
    /// their size, and how each pair lies on one another (`layer_gap`). Layers
    /// at the same place have no order of their own: the sorted order draws
    /// them face by face, as the Legacy Viewer, and a report on worn layers
    /// (eyes, jewels) reads from this line whether they are such layers.
    fn blended_layers(&self, renderer: &Renderer, o: &Object, g: &ObjGpu) -> Option<String> {
        use std::fmt::Write as _;

        if g.rigged || g.hud {
            return None;
        }
        let geom = self.ready_geom(g)?;
        let alpha = &self.textures.alpha_by_slot;
        let blended: Vec<(usize, &super::picking::PickFace, glam::Mat4)> = g
            .faces
            .iter()
            .filter_map(|f| {
                let a = alpha.get(f.base_slot as usize).copied().unwrap_or(AlphaKind::Opaque);
                if classify(f, a) != Pass::Blend {
                    return None;
                }
                let fi = f.te_index as usize;
                let face = geom.pick_faces.get(fi)?.as_ref()?;
                let model = glam::Mat4::from_cols_array_2d(&renderer.records.get(f.record)?.model);
                Some((fi, face, model))
            })
            .collect();
        if blended.len() < 2 {
            return None;
        }
        let mut text = format!("  blended faces of prim {} (not rigged):", o.full_id);
        for (fi, face, model) in &blended {
            let size = glam::Mat3::from_mat4(*model) * (face.bounds.half * 2.0);
            let _ = write!(
                text,
                " #{fi} {} vertices {:.1}x{:.1}x{:.1} mm;",
                face.positions.len(),
                size.x.abs() * 1000.0,
                size.y.abs() * 1000.0,
                size.z.abs() * 1000.0
            );
        }
        for (i, (fa, a, model)) in blended.iter().enumerate() {
            for (fb, b, _) in &blended[i + 1..] {
                let (shared, gap) = layer_gap(&a.positions, &b.positions, *model);
                let _ = write!(
                    text,
                    " #{fa}/#{fb}: {shared} of {} vertices at the same place, the others {:.3} mm from the nearest;",
                    a.positions.len(),
                    gap * 1000.0
                );
            }
        }
        Some(text)
    }

    /// Read the actual HUD draw matrices without changing its placement.
    /// Four vertices per face identify the edges of small panel meshes;
    /// bounding this sample also keeps the live inspector inexpensive.
    fn hud_geometry(&self, world: &World, renderer: &Renderer, o: &Object, g: &ObjGpu, ids: &AssetIds) -> String {
        use std::fmt::Write as _;

        let mut text = format!(
            "\n    HUD geometry: local position {:.8?}, rotation xyzw {:.8?}, reported size {:.8?}, visual size {:.8?}",
            o.position.to_array(),
            o.rotation.to_array(),
            o.scale.to_array(),
            o.visual_scale_at(Instant::now()).to_array()
        );
        // The mesh or sculpt map is the HUD maker's asset: its id follows the
        // same rule as every other id of these lines (AssetIds), so a copy to
        // the clipboard never hands out someone's mesh id.
        if let Some(sculpt) = o.visual_volume().sculpt {
            let _ = write!(text, ", asset {}", ids.id(sculpt.texture));
        }
        if let Some(idx) = world.objects.index_of_uuid(&o.full_id)
            && crate::build::root_of(world, idx) == idx
        {
            let _ = write!(
                text,
                "\n    HUD edit: effective flags {:#010x}, whole move {}, whole rotate {}, stretch {}, linked move {}",
                o.update_flags,
                crate::build::can_transform(world, idx, false, crate::build::EditMode::Move),
                crate::build::can_transform(world, idx, false, crate::build::EditMode::Rotate),
                crate::build::can_transform(world, idx, false, crate::build::EditMode::Stretch),
                crate::build::can_transform(world, idx, true, crate::build::EditMode::Move)
            );
        }
        let Some(geom) = self.ready_geom(g) else { return text };
        let _ = write!(
            text,
            "\n    HUD local bounds: {:.8?} .. {:.8?}",
            geom.min.to_array(),
            geom.max.to_array()
        );
        let Some(view) = self.lists.hud_view else { return text };
        let scale = world.objects.index_of_uuid(&o.full_id).map_or(1.0, |idx| world.hud_scale(idx));
        let _ = write!(
            text,
            "\n    HUD projection: window {:.0}x{:.0}, area {:.4?}, pixels per unit {:.8}, view zoom {:.8}, object zoom {:.8}",
            view.width,
            view.height,
            view.area,
            view.unit(),
            view.zoom,
            scale
        );
        for (fi, face) in geom.pick_faces.iter().enumerate().take(64) {
            let Some(face) = face else { continue };
            let record = g
                .faces
                .iter()
                .find(|draw| usize::from(draw.te_index) == fi)
                .and_then(|draw| renderer.records.get(draw.record));
            let Some(record) = record else { continue };
            let model = glam::Mat4::from_cols_array_2d(&record.model);
            let _ = write!(
                text,
                "\n    HUD face {fi}: model {:.8?}, vertex samples local -> pixel",
                record.model
            );
            for p in face.positions.iter().take(4) {
                let pixel = view.pixel(model.transform_point3(Vec3::from_array(*p)));
                let _ = write!(text, " [{p:.8?} -> {pixel:.8?}]");
            }
        }
        text
    }

    /// A drawn face: texture entry as received, what the draw record holds,
    /// the material's alpha mode, the texture's alpha class, the pass.
    #[allow(clippy::too_many_arguments)]
    fn drawn_face(
        &self,
        world: &World,
        renderer: &Renderer,
        o: &Object,
        fi: usize,
        tf: &TextureFace,
        f: &FaceDraw,
        tex_alpha: AlphaKind,
        pass: Pass,
        ids: &AssetIds,
    ) -> String {
        let mut tex = self.texture_label(&tf.texture, ids);
        if f.tex_id != tf.texture && !f.tex_id.is_nil() {
            tex.push_str(&format!(" drawn with {} ({})", ids.id(f.tex_id), self.textures.describe(&f.tex_id)));
        }
        let record = renderer.records.get(f.record);
        // the alpha the shader multiplies by: the glTF base color factor's,
        // or the texture entry's
        let drawn_alpha = record
            .map(|r| r.base_color[3])
            .filter(|a| (a - tf.color[3]).abs() > 0.001)
            .map(|a| format!(" drawn alpha {a:.3}"))
            .unwrap_or_default();
        let cutoff = record.map_or(0.0, |r| r.params[3]);
        let material = match f.pbr_alpha {
            Some(mode) => format!(
                "glTF {} cutoff {cutoff:.2} ({})",
                gltf_mode(mode),
                self.gltf_face_desc(world, o, fi, ids).unwrap_or_default()
            ),
            None if tf.material_id.is_nil() => "no material".to_string(),
            None => match self.legacy_mats.peek(&tf.material_id) {
                Some(lm) => format!(
                    "legacy {} alpha {} cutoff {}{}",
                    ids.id(tf.material_id),
                    legacy_mode(lm.diffuse_alpha_mode),
                    lm.alpha_cutoff,
                    if f.legacy_alpha.is_none() { " (not loaded when built)" } else { "" }
                ),
                None => format!("legacy {} not loaded", ids.id(tf.material_id)),
            },
        };
        let cached = if f.pass != pass {
            format!(" (cached {:?})", f.pass)
        } else {
            String::new()
        };
        format!(
            "tex {tex} rgba {}{drawn_alpha} {material} tex alpha {tex_alpha:?}{} -> {pass:?}{cached}",
            rgba(tf.color),
            if f.two_sided { " two-sided" } else { "" }
        )
    }

    /// Diagnostic: the glTF material of a face (id, loading state, the
    /// override's base color), None for a Blinn-Phong face.
    fn gltf_face_desc(&self, world: &World, o: &Object, fi: usize, ids: &AssetIds) -> Option<String> {
        let mid = o
            .extra
            .render_materials
            .iter()
            .find(|(t, _)| *t as usize == fi)
            .map(|(_, id)| *id)
            .filter(|id| !id.is_nil())?;
        let ov = world
            .gltf_overrides
            .get(&o.key)
            .and_then(|s| s.iter().rev().find(|(f, _)| *f as usize == fi))
            .map(|(_, ov)| ov);
        let ov = match ov {
            Some(ov) => {
                let tex = ov.textures[aurora_assets::material::TEXTURE_BASE_COLOR];
                let tex = if tex.is_nil() {
                    "-".to_string()
                } else {
                    format!("{} ({})", ids.id(tex), self.textures.describe(&tex))
                };
                format!("override base tex {tex} factor {:?}", ov.base_color_factor)
            }
            None => "no override".into(),
        };
        Some(format!("glTF material {} ({}), {ov}", ids.id(mid), self.materials.describe(&mid)))
    }

    /// Diagnostic: the objects (not avatars nor their attachments) within
    /// `radius` m of `center`: lights and every face's texture entry, as
    /// the build floater would show them. Distances only, never a position:
    /// a tester pastes these lines in public (docs/DEV_TOOLBOX.md).
    pub fn log_nearby(&self, world: &World, center: Vec3, radius: f32, ids: &AssetIds) {
        let alpha = &self.textures.alpha_by_slot;
        let mut n = 0;
        for (idx, o) in world.objects.iter() {
            let Some(g) = self.gpu.get(idx) else {
                continue;
            };
            if g.is_avatar || g.owner_avatar.is_some() || g.hud || g.faces.is_empty() {
                continue;
            }
            if g.center.distance(center) - g.radius > radius {
                continue;
            }
            n += 1;
            log::info!(
                "object {} local {}: {} material {} scale {:.2?} center {:.1} m away, {} faces, light {:?}",
                o.full_id,
                o.key.local_id,
                if o.visual_volume().is_mesh() { "mesh" } else { "prim" },
                o.prim_material,
                o.visual_scale(),
                g.center.distance(center),
                g.faces.len(),
                o.extra.light
            );
            let te = o.te.as_ref();
            let mut mats: Vec<Uuid> = Vec::new();
            let mut pbr_mats: Vec<Uuid> = Vec::new();
            // a face left out (texture-entry alpha 0) shifts the drawn ones:
            // the texture entry is read at the face's own index
            for f in &g.faces {
                let fi = f.te_index as usize;
                let tf = te.map(|t| *t.face(fi)).unwrap_or_default();
                let a = alpha.get(f.base_slot as usize).copied().unwrap_or(AlphaKind::Opaque);
                let pbr = o.extra.render_materials.iter().find(|(t, _)| *t as usize == fi).map(|(_, id)| *id);
                log::info!(
                    "  face {fi}: tex {} ({}), color {:.2?}, glow {:.2}, fullbright {}, shiny {}, bump {}, planar {}, repeats {:.2}x{:.2}, material {}, pbr {:?}, pass {:?}",
                    ids.id(tf.texture),
                    self.textures.describe(&tf.texture),
                    tf.color,
                    tf.glow,
                    tf.fullbright(),
                    tf.shiny(),
                    tf.bump(),
                    tf.planar(),
                    tf.scale_s,
                    tf.scale_t,
                    ids.id(tf.material_id),
                    pbr.map(|id| ids.id(id)),
                    classify(f, a)
                );
                if !tf.material_id.is_nil() && !mats.contains(&tf.material_id) {
                    mats.push(tf.material_id);
                }
                if let Some(id) = pbr.filter(|id| !id.is_nil() && !pbr_mats.contains(id)) {
                    pbr_mats.push(id);
                }
            }
            // a map of a PBR material with its load state, as a face's texture
            let map = |t: Option<Uuid>| t.map_or_else(|| "none".to_string(), |t| format!("{} ({})", ids.id(t), self.textures.describe(&t)));
            for id in pbr_mats {
                let shown = ids.id(id);
                match self.materials.peek(&id) {
                    Some(m) => log::info!(
                        "  pbr {shown}: base {}, normal {}, orm {}, emissive {}, transforms (scale, offset, rotation) {:?}",
                        map(m.base_color_texture),
                        map(m.normal_texture),
                        map(m.metallic_roughness_texture),
                        map(m.emissive_texture),
                        m.transforms.map(|t| (t.scale, t.offset, t.rotation))
                    ),
                    None => log::info!("  pbr {shown}: {} (drawn with the default material)", self.materials.describe(&id)),
                }
            }
            for (face, ov) in world.gltf_overrides.get(&o.key).iter().flat_map(|s| s.iter()) {
                log::info!("  pbr override face {face}: {}", override_text(ov, ids));
            }
            for id in mats {
                let shown = ids.id(id);
                match self.legacy_mats.peek(&id) {
                    Some(lm) => log::info!(
                        "  material {shown}: normal {} x{:.2?} rot {:.2}, specular {} x{:.2?} rot {:.2}, color {:?} exp {} env {} alpha mode {}",
                        ids.id(lm.normal_map),
                        &lm.normal_st[..2],
                        lm.normal_rot,
                        ids.id(lm.specular_map),
                        &lm.specular_st[..2],
                        lm.specular_rot,
                        lm.specular_color,
                        lm.specular_exp,
                        lm.env_intensity,
                        lm.diffuse_alpha_mode
                    ),
                    None => log::info!("  material {shown}: not loaded"),
                }
            }
        }
        log::info!("nearby objects: {n} within {radius} m");
        // faces with glow worn by the avatars around (what feeds the glow pass)
        for (idx, o) in world.objects.iter() {
            let Some(g) = self.gpu.get(idx) else {
                continue;
            };
            if g.owner_avatar.is_none() || g.hud || g.center.distance(center) > radius {
                continue;
            }
            let te = o.te.as_ref();
            for f in &g.faces {
                let fi = f.te_index as usize;
                let tf = te.map(|t| *t.face(fi)).unwrap_or_default();
                if tf.glow <= 0.0 {
                    continue;
                }
                let a = alpha.get(f.base_slot as usize).copied().unwrap_or(AlphaKind::Opaque);
                // the attachment root: the prim whose parent is the avatar
                let mut root = o;
                for _ in 0..256 {
                    match world.objects.parent_of(root).and_then(|p| world.objects.get(p)) {
                        Some(p) if !p.is_avatar() => root = p,
                        _ => break,
                    }
                }
                let item = root
                    .attachment_item_id()
                    .and_then(|id| world.inventory.items.get(&id))
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| "?".into());
                log::info!(
                    "  worn glow: '{item}' prim {} face {fi}: glow {:.2}, tex {} ({}, {:?}, alpha channel {}), color {:.2?}, fullbright {}, material {} legacy alpha {:?}, pass {:?}, two sided {}",
                    o.full_id,
                    tf.glow,
                    ids.id(tf.texture),
                    self.textures.describe(&tf.texture),
                    a,
                    self.textures
                        .alpha_channel_by_slot
                        .get(f.base_slot as usize)
                        .copied()
                        .unwrap_or(false),
                    tf.color,
                    tf.fullbright(),
                    ids.id(tf.material_id),
                    f.legacy_alpha,
                    classify(f, a),
                    f.two_sided
                );
            }
        }
    }
}

/// A glTF override for the log, its textures written by the asset id rule.
fn override_text(ov: &aurora_assets::material::PbrOverride, ids: &AssetIds) -> String {
    format!(
        "textures {:?}, base color {:?}, emissive {:?}, metallic {:?}, roughness {:?}, alpha mode {:?} cutoff {:?}, double sided {:?}, transforms {:?}",
        ov.textures.map(|t| ids.id(t)),
        ov.base_color_factor,
        ov.emissive_factor,
        ov.metallic_factor,
        ov.roughness_factor,
        ov.alpha_mode,
        ov.alpha_cutoff,
        ov.double_sided,
        ov.transforms
    )
}

/// One attachment of an avatar, for the Dev Toolbox's L2.
#[derive(Debug, Clone)]
pub struct WornRow {
    pub root: Uuid,
    /// The inventory item's name for ours, else the ObjectProperties name.
    pub name: Option<String>,
    pub point: u8,
    pub prims: usize,
    pub faces_drawn: usize,
    /// Faces `rebuild_faces` left out (texture-entry alpha 0, no triangles).
    pub left_out: usize,
}

impl Scene {
    /// The Dev Toolbox's L1: one prim, every face, as "Debug to log" writes
    /// it for a detailed prim.
    pub fn describe_prim(&self, world: &World, renderer: &Renderer, idx: usize, ids: &AssetIds) -> Option<String> {
        let o = world.objects.get(idx)?;
        Some(format!(
            "prim {} {}",
            o.full_id,
            self.prim_faces_body(world, renderer, o, self.gpu.get(idx)?, ids)
        ))
    }

    /// The pass and drawn alpha of one face, for the L1 button ("Blend ·
    /// alpha 1.000"); None when the face is not drawn.
    pub fn face_brief(&self, renderer: &Renderer, idx: usize, face: usize) -> Option<(Pass, f32)> {
        let g = self.gpu.get(idx)?;
        let f = g.faces.iter().find(|f| f.te_index as usize == face)?;
        let a = self
            .textures
            .alpha_by_slot
            .get(f.base_slot as usize)
            .copied()
            .unwrap_or(AlphaKind::Opaque);
        let alpha = renderer.records.get(f.record).map_or(f.te_alpha, |r| r.base_color[3]);
        Some((classify(f, a), alpha))
    }

    /// The Dev Toolbox's L2: the attachments of an avatar with their faces
    /// drawn and left out, the most left out first.
    pub fn worn_rows(&self, world: &World, avatar: Uuid, names: Names) -> Vec<WornRow> {
        let Some(av) = world.objects.index_of_uuid(&avatar).and_then(|i| world.objects.get(i)) else {
            return Vec::new();
        };
        let mut rows: Vec<WornRow> = world
            .objects
            .children_of(&av.key)
            .iter()
            .filter_map(|&att| {
                let root = world.objects.get(att).filter(|o| !o.is_avatar())?;
                let prims = linkset(world, att);
                let (mut drawn, mut left) = (0, 0);
                for &i in &prims {
                    if let (Some(o), Some(g)) = (world.objects.get(i), self.gpu.get(i)) {
                        drawn += g.faces.len();
                        let (zero, none) = self.left_out(o, g);
                        left += zero + none;
                    }
                }
                let name = root
                    .attachment_item_id()
                    .and_then(|id| world.inventory.items.get(&id))
                    .map(|i| i.name.clone())
                    .or_else(|| names(&root.full_id));
                Some(WornRow {
                    root: root.full_id,
                    name,
                    point: root.attachment_point(),
                    prims: prims.len(),
                    faces_drawn: drawn,
                    left_out: left,
                })
            })
            .collect();
        rows.sort_by(|a, b| b.left_out.cmp(&a.left_out).then(b.prims.cmp(&a.prims)));
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_names_our_own_avatar() {
        let me = Uuid::from_u128(1);
        let mine = DescribeScope {
            selected: Vec::new(),
            avatars: vec![me],
        };
        assert_eq!(mine.summary(me), "describe: our own avatar, detailed face by face");
        let near = DescribeScope {
            selected: Vec::new(),
            avatars: vec![Uuid::from_u128(2)],
        };
        assert_eq!(
            near.summary(me),
            "describe: 0 selected linksets, 1 avatars within 3 m detailed face by face"
        );
        let selected = DescribeScope {
            selected: vec![4, 5],
            avatars: Vec::new(),
        };
        assert_eq!(
            selected.summary(me),
            "describe: 2 selected linksets, 0 avatars within 3 m detailed face by face"
        );
    }

    #[test]
    fn layers_given_the_same_triangles_share_every_vertex() {
        let face = [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.5, 0.5, 0.25]];
        let model = glam::Mat4::from_scale(Vec3::splat(0.04));
        assert_eq!(layer_gap(&face, &face, model), (4, 0.0));
        assert_eq!(layer_gap(&[], &face, model), (0, 0.0));
    }

    #[test]
    fn shells_apart_give_their_gap_as_placed() {
        // the same quad 0.25 above itself, on an object 4 cm across: 1 cm
        let quad = [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.5, 0.5, 0.0]];
        let over = quad.map(|[x, y, z]| [x, y, z + 0.25]);
        let (shared, gap) = layer_gap(&over, &quad, glam::Mat4::from_scale(Vec3::splat(0.04)));
        assert_eq!(shared, 0);
        assert!((gap - 0.01).abs() < 1.0e-6, "{gap}");
        // one vertex of four moved: the three others are counted as shared
        let mut moved = quad;
        moved[3][2] = 0.5;
        let (shared, gap) = layer_gap(&moved, &quad, glam::Mat4::from_scale(Vec3::splat(0.04)));
        assert_eq!(shared, 3);
        assert!((gap - 0.02).abs() < 1.0e-6, "{gap}");
    }

    #[test]
    fn index_ranges_join_neighbours() {
        assert_eq!(index_ranges(&[0, 1, 2, 3, 6]), "0-3,6");
        assert_eq!(index_ranges(&[4]), "4");
        assert_eq!(index_ranges(&[0, 2, 3]), "0,2-3");
        assert_eq!(index_ranges(&[]), "");
    }

    #[test]
    fn faces_alike_are_written_once() {
        let hidden = "left out: texture-entry alpha 0".to_string();
        let drawn = "tex a -> Mask".to_string();
        let faces = vec![
            (0, drawn.clone()),
            (1, hidden.clone()),
            (2, hidden.clone()),
            (3, drawn),
            (4, hidden),
        ];
        assert_eq!(
            grouped_faces(&faces),
            " [0,3 tex a -> Mask] [1-2,4 left out: texture-entry alpha 0]"
        );
    }

    #[test]
    fn prims_alike_are_written_once() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let lines = merge_alike(vec![(a, "(mesh): x".into()), (b, "(mesh): y".into()), (c, "(mesh): x".into())]);
        assert_eq!(
            lines,
            vec![format!("prim {a} and 1 more alike (mesh): x"), format!("prim {b} (mesh): y")]
        );
    }
}
