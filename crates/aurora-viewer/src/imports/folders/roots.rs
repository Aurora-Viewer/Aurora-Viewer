//! Optional, editable source-directory wrappers shared by every layout.

use super::*;

#[derive(Clone)]
pub struct SourceRoots {
    pub include: bool,
    pub loose: Option<String>,
    names: HashMap<String, String>,
}

impl Default for SourceRoots {
    fn default() -> Self {
        Self {
            include: true,
            loose: None,
            names: HashMap::new(),
        }
    }
}

impl SourceRoots {
    fn wrapper(&self, entry: &Entry) -> Option<String> {
        match entry.source_folders.first() {
            Some(source) => self.include.then(|| self.name(source)),
            None => self.loose.clone(),
        }
    }

    /// Forget the renames of roots no row has any more, so a new folder that
    /// gets the same root name does not take an old rename over.
    pub(in crate::imports) fn keep_sources(&mut self, sources: &BTreeSet<String>) {
        self.names.retain(|source, _| sources.contains(source));
    }

    /// Inventory folder names the roots already use besides their own: the
    /// user's renames and the loose files' folder.
    pub(in crate::imports) fn names_in_use(&self) -> Vec<String> {
        self.names.values().chain(&self.loose).cloned().collect()
    }

    pub fn name(&self, source: &str) -> String {
        self.names.get(source).cloned().unwrap_or_else(|| folder_name(source))
    }

    pub(in crate::imports) fn layout_path(&self, entry: &Entry, layout: Layout) -> Vec<String> {
        let mut path: Vec<_> = self.wrapper(entry).into_iter().collect();
        match layout {
            Layout::Mirror => path.extend(entry.source_folders.iter().skip(1).map(|part| folder_name(part))),
            Layout::Flat => {}
            Layout::Type => path.push(type_folder(entry.source.as_ref().map(Source::kind))),
        }
        path
    }
}

/// The folder of a file type: its word in the user's language, or the English
/// one where an inventory name cannot hold that word.
fn type_folder(kind: Option<Kind>) -> String {
    let key = match kind {
        Some(Kind::Texture | Kind::Snapshot) => "import-folders-textures",
        Some(Kind::Sound) => "import-folders-sounds",
        Some(Kind::Animation) => "import-folders-animations",
        Some(Kind::Material) => "import-folders-materials",
        Some(Kind::Mesh) => "import-folders-meshes",
        None => "import-folders-other",
    };
    type_folder_name(crate::text_validation::default_name(key), key)
}

/// `word`, or the English one of `key` where it is no name of one folder: a
/// "/" would make it two.
fn type_folder_name(word: &str, key: &'static str) -> String {
    let name = folder_name(word);
    if valid_path(std::slice::from_ref(&name)) {
        name
    } else {
        folder_name(aurora_i18n::text_in("en", key))
    }
}

impl Imports {
    /// An empty enabled name is an unfinished draft: path validation blocks upload.
    pub fn set_loose_folder(&mut self, name: Option<&str>) -> bool {
        if self.busy() || self.confirm {
            return false;
        }
        let loose = match name {
            None => None,
            Some("") => Some(String::new()),
            Some(name) => {
                let Some(path) = parse_path(name).filter(|path| path.len() == 1) else {
                    return false;
                };
                Some(path[0].clone())
            }
        };
        let mut roots = self.folders.roots.clone();
        roots.loose = loose;
        self.update_source_roots(roots);
        true
    }

    pub fn source_roots(&self) -> BTreeSet<String> {
        self.entries
            .iter()
            .filter(|e| !e.local)
            .filter_map(|e| e.source_folders.first().cloned())
            .collect()
    }

    pub fn rename_source_root(&mut self, source: &str, name: &str) -> bool {
        if self.busy() || self.confirm || !self.source_roots().contains(source) {
            return false;
        }
        let Some(path) = parse_path(name).filter(|p| p.len() == 1) else {
            return false;
        };
        let mut roots = self.folders.roots.clone();
        roots.names.insert(source.into(), path[0].clone());
        self.update_source_roots(roots);
        true
    }

    /// Keep manual inner paths while replacing only the known wrapper.
    pub(super) fn update_source_roots(&mut self, mut roots: SourceRoots) {
        let sources = self.source_roots();
        roots.names.retain(|source, _| sources.contains(source));
        let previous = &self.folders.roots;
        let mut changed = false;
        for entry in self.entries.iter_mut().filter(|e| !e.local) {
            let old = previous.wrapper(entry);
            let new = roots.wrapper(entry);
            if old == new {
                continue;
            }
            let Some(path) = &mut entry.upload_path else { continue };
            if old.as_ref().is_some_and(|old| path.first() == Some(old)) {
                path.remove(0);
            }
            if let Some(new) = new {
                path.insert(0, new);
            }
            if let Some(Source::Mesh(draft)) = &mut entry.source {
                draft.invalidate_quote();
                entry.preview_generation += 1;
            }
            changed = true;
        }
        self.folders.roots = roots;
        if changed {
            self.folders.collapsed.clear();
        }
    }
}

#[cfg(test)]
mod tests;
