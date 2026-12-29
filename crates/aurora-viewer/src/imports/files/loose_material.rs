// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llmaterialeditor.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Materials made from loose image files: the maps a texturing tool writes
//! side by side ("Dress_BaseColor.png", "Dress_Normal.png", "Dress_ORM.png"
//! or separate roughness, metallic and occlusion maps) become one material,
//! instead of as many textures.
//!
//! An Aurora addition (human design, 2026-11-28, kits from a folder): the
//! Second Life viewer builds a material only from a glTF file. The material is
//! the same as LLMaterialEditor would make from a glTF naming those maps:
//! its maps go up first as its textures, named like a glTF import's
//! (texture_names), then their ids are written into it. Maps it uses are not
//! also listed as textures, so nothing is paid for twice.

use super::*;

#[cfg(test)]
mod tests;

/// What one image file is for, from the end of its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Role {
    Base,
    /// A normal map; true when it is in the DirectX convention.
    Normal(bool),
    /// Occlusion, roughness and metallic already packed (ORM, or ARM, the
    /// same layout).
    Orm,
    /// glTF's metallic-roughness map: green roughness, blue metallic, and a
    /// red channel nothing reads, so not taken as occlusion.
    MetallicRoughness,
    Roughness,
    Metallic,
    Occlusion,
    Emissive,
}

/// Name endings, longest first so "base_color" wins over "color". Compared
/// with every separator ('-', '.', ' ') read as '_'.
const ENDINGS: &[(&str, Role)] = &[
    ("occlusion_roughness_metallic", Role::Orm),
    ("occlusionroughnessmetallic", Role::Orm),
    ("ambient_occlusion", Role::Occlusion),
    ("ambientocclusion", Role::Occlusion),
    ("metallic_roughness", Role::MetallicRoughness),
    ("metallicroughness", Role::MetallicRoughness),
    ("normal_directx", Role::Normal(true)),
    ("normal_opengl", Role::Normal(false)),
    ("normaldirectx", Role::Normal(true)),
    ("normalopengl", Role::Normal(false)),
    ("base_colour", Role::Base),
    ("basecolour", Role::Base),
    ("base_color", Role::Base),
    ("basecolor", Role::Base),
    ("normal_dx", Role::Normal(true)),
    ("normal_gl", Role::Normal(false)),
    ("normaldx", Role::Normal(true)),
    ("normalgl", Role::Normal(false)),
    ("metalness", Role::Metallic),
    ("roughness", Role::Roughness),
    ("occlusion", Role::Occlusion),
    ("emissive", Role::Emissive),
    ("emission", Role::Emissive),
    ("metallic", Role::Metallic),
    ("diffuse", Role::Base),
    ("albedo", Role::Base),
    ("colour", Role::Base),
    ("normal", Role::Normal(false)),
    ("color", Role::Base),
    ("rough", Role::Roughness),
    ("metal", Role::Metallic),
    ("emit", Role::Emissive),
    ("base", Role::Base),
    ("orm", Role::Orm),
    ("arm", Role::Orm),
    ("nrm", Role::Normal(false)),
    ("ao", Role::Occlusion),
];

/// The base of a map's name and what it is for: "Dress_BaseColor" gives
/// ("Dress", Base). None for a name with no known ending, or nothing before
/// it.
pub(super) fn classify(stem: &str) -> Option<(String, Role)> {
    let normalized: String = stem
        .chars()
        .map(|c| {
            if matches!(c, '-' | '.' | ' ') {
                '_'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    for (ending, role) in ENDINGS {
        let Some(before) = normalized.strip_suffix(ending) else { continue };
        // a whole word: "Carpet" does not end in "arm"
        let Some(before) = before.strip_suffix('_') else { continue };
        // the original letters, ASCII endings keep the byte lengths
        let base = stem[..before.len()].trim_end_matches(['_', '-', '.', ' ']).trim();
        if !base.is_empty() {
            return Some((base.to_owned(), *role));
        }
    }
    None
}

/// The maps of one material: the same folder, the same base name.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Group {
    pub name: String,
    pub maps: Vec<(Role, PathBuf)>,
}

impl Group {
    fn map(&self, role: Role) -> Option<&PathBuf> {
        self.maps.iter().find(|(found, _)| *found == role).map(|(_, path)| path)
    }
    fn normal(&self) -> Option<(&PathBuf, bool)> {
        self.maps.iter().find_map(|(role, path)| match role {
            Role::Normal(directx) => Some((path, *directx)),
            _ => None,
        })
    }
    /// The packed map it takes, ORM before metallic-roughness.
    fn packed(&self) -> Option<(&PathBuf, Role)> {
        [Role::Orm, Role::MetallicRoughness]
            .into_iter()
            .find_map(|role| self.map(role).map(|path| (path, role)))
    }
    /// The files the material reads, which are then not loaded as
    /// textures: separate roughness and metallic maps are left out when a
    /// packed map already gives them (they then load as textures), and a
    /// separate occlusion map goes into the packed one.
    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        let packed = self.packed().map(|(_, role)| role);
        self.maps
            .iter()
            .filter(move |(role, _)| match role {
                Role::Orm | Role::MetallicRoughness => Some(*role) == packed,
                Role::Roughness | Role::Metallic => packed.is_none(),
                _ => true,
            })
            .map(|(_, path)| path)
    }
    /// The files `build_slots` reads for one slot.
    pub fn slot_paths(&self, slot: usize) -> Vec<PathBuf> {
        let of = |roles: &[Role]| roles.iter().filter_map(|role| self.map(*role)).cloned().collect();
        match slot {
            0 => of(&[Role::Base]),
            1 => self.normal().map(|(path, _)| path.clone()).into_iter().collect(),
            2 => match self.packed() {
                Some((_, role)) => of(&[role, Role::Occlusion]),
                None => of(&[Role::Occlusion, Role::Roughness, Role::Metallic]),
            },
            _ => of(&[Role::Emissive]),
        }
    }
}

const IMAGES: [&str; 5] = ["png", "jpg", "jpeg", "tga", "bmp"];

/// The materials among `paths`: image files of one folder sharing a base
/// name, with a base colour map and at least one other map. A base colour
/// alone stays a texture. The first file of each role wins.
pub(super) fn group(paths: &[PathBuf]) -> Vec<Group> {
    let mut groups: Vec<(PathBuf, String, Group)> = Vec::new();
    for path in paths {
        let image = path
            .extension()
            .is_some_and(|extension| IMAGES.iter().any(|known| extension.eq_ignore_ascii_case(known)));
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()).filter(|_| image) else {
            continue;
        };
        let Some((base, role)) = classify(stem) else { continue };
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let key = base.to_lowercase();
        let index = match groups.iter().position(|(dir, name, _)| *dir == folder && *name == key) {
            Some(index) => index,
            None => {
                groups.push((
                    folder,
                    key,
                    Group {
                        name: base,
                        maps: Vec::new(),
                    },
                ));
                groups.len() - 1
            }
        };
        let maps = &mut groups[index].2.maps;
        let same = |found: &Role| match (found, role) {
            (Role::Normal(_), Role::Normal(_)) => true,
            (found, role) => *found == role,
        };
        if !maps.iter().any(|(found, _)| same(found)) {
            maps.push((role, path.clone()));
        }
    }
    groups
        .into_iter()
        .map(|(_, _, group)| group)
        .filter(|group| group.map(Role::Base).is_some() && group.maps.len() > 1)
        .collect()
}

/// The material entry of a group: its maps read and decoded, separate
/// roughness, metallic and occlusion packed into one ORM map, a DirectX
/// normal turned to OpenGL.
pub(super) fn build(group: &Group, options: import_texture::Options) -> Result<Entry, AssetError> {
    build_slots(group, options, [true; 4])
}

/// `build` for the slots `wanted` alone: a saved material's slots given
/// another file, an inventory texture or nothing are never read from the
/// group (its file may be gone), and are left empty for the caller to fill.
pub(super) fn build_slots(group: &Group, options: import_texture::Options, wanted: [bool; 4]) -> Result<Entry, AssetError> {
    let decode = |path: &PathBuf, map: bool| -> Result<DecodedImage, AssetError> {
        let bytes = super::read(path)?;
        if map {
            import_texture::decode_map(&bytes)
        } else {
            import_texture::decode(&bytes)
        }
    };
    let label = |path: &PathBuf| path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let named = |pixels: DecodedImage, path: Option<&PathBuf>, slot: usize, label: &str| {
        let mut image = local_image(pixels, texture_names::texture_name(label, texture_names::SLOT_TYPES[slot]));
        image.path = path.cloned();
        image.from_group = true;
        image
    };
    let mut images: [Option<LocalImage>; 4] = [None, None, None, None];
    let base = group
        .map(Role::Base)
        .ok_or_else(|| AssetError::invalid("material has no base colour map"))?;
    if wanted[0] {
        images[0] = Some(named(decode(base, false)?, Some(base), 0, &label(base)));
    }
    if wanted[1]
        && let Some((path, directx)) = group.normal()
    {
        let pixels = decode(path, true)?;
        let pixels = if directx {
            aurora_assets::import_material::flip_green(&pixels)?
        } else {
            aurora_assets::import_material::rgb(&pixels)?
        };
        images[1] = Some(named(pixels, Some(path), 1, &label(path)));
    }
    let read = |role| group.map(role).map(|path| decode(path, true)).transpose();
    if wanted[2] {
        if let Some((path, role)) = group.packed() {
            // a separate occlusion map takes the red channel, as a glTF import
            // merges one; without it an ORM keeps its own red, and a
            // metallic-roughness map's unused red becomes no occlusion (white)
            let occlusion = read(Role::Occlusion)?;
            let keep_red = role == Role::Orm || occlusion.is_some();
            let pixels = aurora_assets::import_material::orm(Some(&decode(path, true)?), occlusion.as_ref(), keep_red)?
                .ok_or_else(|| AssetError::invalid("metallic-roughness map"))?;
            images[2] = Some(named(pixels, Some(path), 2, &label(path)));
        } else {
            let (occlusion, roughness, metallic) = (read(Role::Occlusion)?, read(Role::Roughness)?, read(Role::Metallic)?);
            if let Some(packed) = aurora_assets::import_material::pack(occlusion.as_ref(), roughness.as_ref(), metallic.as_ref())? {
                // packed from several files: named after the material, like an
                // occlusion map alone in a glTF import
                images[2] = Some(named(packed, None, 2, &group.name));
            }
        }
    }
    if wanted[3]
        && let Some(path) = group.map(Role::Emissive)
    {
        let pixels = aurora_assets::import_material::rgb(&decode(path, false)?)?;
        images[3] = Some(named(pixels, Some(path), 3, &label(path)));
    }
    let value = PbrMaterial {
        // without a metallic-roughness map the factors alone apply: a
        // material that has none is not metal
        metallic_factor: if images[2].is_some() { 1.0 } else { 0.0 },
        emissive_factor: if images[3].is_some() { [1.0; 3] } else { [0.0; 3] },
        alpha_mode: if images[0]
            .as_ref()
            .is_some_and(|image| matches!(image.pixels.components, 2 | 4) && !image.empty_alpha)
        {
            aurora_assets::AlphaMode::Blend
        } else {
            aurora_assets::AlphaMode::Opaque
        },
        ..Default::default()
    };
    let mut entry = Entry::new(
        base.clone(),
        Ok(Source::Material {
            value,
            images: Box::new(images),
        }),
        options,
    );
    entry.name = crate::text_validation::generated_name(&group.name, 63);
    entry.loose_maps = group.paths().cloned().collect();
    Ok(entry)
}

/// Splits `paths` into the materials they make and the files left to load
/// one by one. A material that cannot be read gives its files back. Past the
/// budget, a material lets go of its maps before the next one is decoded.
/// `scanned` is the folder the paths were found in (`Entry::scanned`).
pub(super) fn extract_within(
    paths: &[PathBuf],
    scanned: Option<&Arc<Path>>,
    options: import_texture::Options,
    budget: &mut Budget,
) -> (Vec<(PathBuf, Entry)>, HashSet<PathBuf>) {
    let mut materials = Vec::new();
    let mut consumed = HashSet::new();
    for group in group(paths) {
        let started = std::time::SystemTime::now();
        let (built, before) = recording(|| build(&group, options));
        match built {
            Ok(mut entry) => {
                stamp_read(&mut entry, &before, started);
                entry.scanned = scanned.cloned();
                budget.admit(&mut entry);
                consumed.extend(group.paths().cloned());
                let first = group.paths().min().cloned().unwrap_or_default();
                materials.push((first, entry));
            }
            Err(error) => log::warn!("import: the maps of {} load as textures: {error}", group.name),
        }
    }
    (materials, consumed)
}

#[cfg(test)]
fn extract(paths: &[PathBuf], options: import_texture::Options) -> (Vec<(PathBuf, Entry)>, HashSet<PathBuf>) {
    extract_within(paths, None, options, &mut Budget::default())
}
