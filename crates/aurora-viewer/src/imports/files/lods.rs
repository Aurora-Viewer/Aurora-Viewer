// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llmodelpreview.cpp, newview/llmodelpreview.h
//     Copyright (C) 2020, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, configurable LOD suffixes)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Configured companion naming follows LLModelPreview::lookupLODModelFiles
//! (indra/newview/llmodelpreview.cpp).
use super::*;
use std::collections::BTreeSet;

pub(super) fn candidates(path: &Path, prefs: &Preferences) -> Vec<(usize, PathBuf)> {
    let extension = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    if !matches!(extension.as_str(), "dae" | "gltf" | "glb") {
        return Vec::new();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    [2, 1, 0, 4]
        .into_iter()
        .filter_map(|level| {
            let name = companion_name(&stem, &extension, &prefs.mesh_suffixes, level)?;
            let candidate = path.with_file_name(name);
            (candidate != path).then_some((level, candidate))
        })
        .collect()
}

/// The file a companion slot (0 to 2 the lower levels, 4 the physics) is
/// looked for under, beside a High file of `stem`: the High file's name
/// without its own ending, then the slot's. None when the slot's ending is
/// empty or not a plain name, or when it names the High file itself (two
/// slots sharing an ending): that slot is not looked for. The window's File
/// names card shows the same names.
pub(crate) fn companion_name(stem: &str, extension: &str, suffixes: &[String; 5], slot: usize) -> Option<String> {
    let high = &suffixes[3];
    let base = if high.is_empty() {
        stem
    } else {
        stem.strip_suffix(&format!("_{high}")).unwrap_or(stem)
    };
    let suffix = &suffixes[slot];
    if suffix.is_empty() || suffix.contains(['/', '\\', ':']) {
        return None;
    }
    let name = format!("{base}_{suffix}");
    (name != stem).then(|| format!("{name}.{extension}"))
}

pub(super) fn identity(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

/// Parents load before possible companions; failed associations are never hidden.
pub(super) fn order(paths: &[PathBuf], prefs: &Preferences) -> Vec<usize> {
    let indices: HashMap<_, _> = paths.iter().enumerate().map(|(i, p)| (identity(p), i)).collect();
    let mut children = vec![BTreeSet::new(); paths.len()];
    let mut incoming = vec![0usize; paths.len()];
    for (parent, path) in paths.iter().enumerate() {
        for (_, candidate) in candidates(path, prefs) {
            if let Some(&child) = indices.get(&identity(&candidate))
                && child != parent
                && children[parent].insert(child)
            {
                incoming[child] += 1;
            }
        }
    }
    let mut ready: BTreeSet<_> = incoming
        .iter()
        .enumerate()
        .filter_map(|(i, count)| (*count == 0).then_some(i))
        .collect();
    let mut ordered = Vec::with_capacity(paths.len());
    while let Some(index) = ready.pop_first() {
        ordered.push(index);
        for &child in &children[index] {
            incoming[child] -= 1;
            if incoming[child] == 0 {
                ready.insert(child);
            }
        }
    }
    // Conflicting custom suffixes cannot discard a source or loop forever.
    ordered.extend((0..paths.len()).filter(|index| incoming[*index] > 0));
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names companions are looked for under: the High file's name
    /// without its own ending, then the slot's; a slot with no ending is not
    /// looked for.
    #[test]
    fn companion_names_drop_the_high_ending_and_skip_empty_slots() {
        let games = ["LOD3", "LOD2", "LOD1", "LOD0", "PHYS"].map(String::from);
        assert_eq!(companion_name("Chair_LOD0", "dae", &games, 1).as_deref(), Some("Chair_LOD2.dae"));
        assert_eq!(companion_name("Chair_LOD0", "dae", &games, 4).as_deref(), Some("Chair_PHYS.dae"));
        let sl = ["LOD0", "LOD1", "LOD2", "", "PHYS"].map(String::from);
        assert_eq!(companion_name("Chair", "dae", &sl, 2).as_deref(), Some("Chair_LOD2.dae"));
        let mut none = sl.clone();
        none[0] = String::new();
        assert_eq!(companion_name("Chair", "dae", &none, 0), None, "not looked for");
        // High and Low sharing LOD0: the High file is not its own companion,
        // for the File names card as for discovery
        let shared = ["LOD0", "LOD1", "LOD2", "LOD0", "PHYS"].map(String::from);
        assert_eq!(companion_name("Chair_LOD0", "dae", &shared, 0), None, "the High file itself");
        assert_eq!(
            companion_name("Chair_LOD0", "dae", &shared, 1).as_deref(),
            Some("Chair_LOD1.dae"),
            "the other slots still are"
        );
        let shared_prefs = Preferences {
            mesh_suffixes: shared,
            ..Default::default()
        };
        assert!(
            candidates(Path::new("Chair_LOD0.dae"), &shared_prefs)
                .iter()
                .all(|(level, _)| *level != 0)
        );
        let prefs = Preferences {
            mesh_suffixes: games,
            ..Default::default()
        };
        let found = candidates(Path::new("Chair_LOD0.dae"), &prefs);
        assert!(
            found.contains(&(1, PathBuf::from("Chair_LOD2.dae"))),
            "discovery uses the same names"
        );
    }
}
