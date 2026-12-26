//! Folder imports retain mesh families, separately selectable glTF materials,
//! and materials made from loose map images (loose_material).
use super::*;

pub(in crate::imports) fn load(root: &Path, prefs: &Preferences, options: import_texture::Options, sound_limit: u32) -> Vec<Entry> {
    load_within(root, prefs, options, sound_limit, Budget::default())
}

pub(in crate::imports) fn load_within(
    root: &Path,
    prefs: &Preferences,
    options: import_texture::Options,
    sound_limit: u32,
    mut budget: Budget,
) -> Vec<Entry> {
    let discovered = match folders::discover(root) {
        Ok(files) if !files.is_empty() => files,
        Ok(_) => {
            return vec![Entry::new(
                root.to_owned(),
                Err(aurora_i18n::tr!("import-folders-empty").into()),
                options,
            )];
        }
        Err(reason) => return vec![Entry::new(root.to_owned(), Err(reason), options)],
    };
    let paths: Vec<_> = discovered.iter().map(|(path, _)| path.clone()).collect();
    let scanned: Arc<Path> = root.into();
    let (materials, mut consumed) = super::loose_material::extract_within(&paths, Some(&scanned), options, &mut budget);
    let mut consumed: HashSet<_> = consumed.drain().map(|path| lods::identity(&path)).collect();
    let mut loaded_rows = Vec::new();
    // each material in the place of its first map
    for (first, mut entry) in materials {
        if let Some(index) = discovered.iter().position(|(path, _)| *path == first) {
            entry.source_folders.clone_from(&discovered[index].1);
            loaded_rows.push((index, vec![entry]));
        }
    }
    for index in lods::order(&paths, prefs) {
        let (path, relative) = &discovered[index];
        if consumed.contains(&lods::identity(path)) {
            continue;
        }
        let mut loaded = super::load_selected(path, Choice::Bulk, options, sound_limit, prefs, false, [true; 5])
            .unwrap_or_else(|error| vec![Entry::new(path.clone(), Err(load_error(error)), options)]);
        for entry in &mut loaded {
            entry.source_folders.clone_from(relative);
            entry.scanned = Some(scanned.clone());
            // each file's pixels go before the next one is decoded
            budget.admit(entry);
            if let Some(Source::Mesh(draft)) = &entry.source {
                let own = lods::identity(path);
                for companion in draft.lods[..3]
                    .iter()
                    .filter(|lod| lod.file.is_some())
                    .filter_map(|lod| lod.path.as_ref())
                    .chain(draft.physics_path.iter().filter(|_| draft.physics_file.is_some()))
                {
                    let companion = lods::identity(companion);
                    if companion != own {
                        consumed.insert(companion);
                    }
                }
            }
        }
        loaded_rows.push((index, loaded));
    }
    loaded_rows.sort_by_key(|(index, _)| *index);
    let entries: Vec<_> = loaded_rows.into_iter().flat_map(|(_, rows)| rows).collect();
    log_loaded(&entries);
    entries
}

#[cfg(test)]
mod tests;
