//! Try it on, Preview and On my selection, from the queue
//! (human design, 2026-12-04): a row of the import window is shown in the
//! world, in this viewer only, before anything is paid. The local previews
//! of `local` do the showing, as the local mesh and local textures of other
//! viewers do: a row gets a private local copy (its twin), hidden from the
//! queue, which takes the row's source again whenever its settings change,
//! so the worn or placed preview follows the levels, the size and the
//! options being chosen. Nothing is sent: the twin is a local preview like
//! any other, and goes with its row.

use super::*;
use std::sync::atomic::{AtomicBool, AtomicU32};

/// What the build selection offers, set by the app each frame before the
/// window is drawn: the buttons are greyed out with the reason when it
/// offers nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// A prim we wear is selected: a rigged mesh can be tried on it.
    pub worn: bool,
    /// An object (a prim) is selected: a mesh can take its place.
    pub object: bool,
    /// Faces are selected: a texture or a material can go on them.
    pub faces: bool,
}

/// How a row is tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// A rigged mesh, on a prim we wear (it then follows the body).
    WearOn,
    /// A static mesh: on the selected object, or on a plain cube placed for
    /// it with a click (its preview anchor).
    Place,
    /// A texture or a material, on the selected faces.
    Faces,
}

impl Way {
    pub fn of(entry: &Entry) -> Option<Self> {
        match &entry.source {
            Some(Source::Mesh(draft)) if draft.options.skin && Self::rigged(entry, draft) => Some(Self::WearOn),
            Some(Source::Mesh(_)) => Some(Self::Place),
            Some(Source::Texture(_) | Source::Stored(..) | Source::Material { .. }) => Some(Self::Faces),
            _ => None,
        }
    }

    /// Whether what the row shows is rigged: the instance chosen in a local
    /// preview's list when it shows one (the model `target_local` places),
    /// else any model of the file.
    fn rigged(entry: &Entry, draft: &mesh::Draft) -> bool {
        if entry.local && !(entry.local_scene && local::scene::supported(draft)) {
            draft
                .scene
                .models
                .get(local::instance_model(entry))
                .is_some_and(|model| model.skin.is_some())
        } else {
            draft.scene.models.iter().any(|model| model.skin.is_some())
        }
    }
}

/// A copy of a source that shares no job state with the original: its own
/// cancel flag and progress, no request or quote of its own under way. The
/// prepared geometry is kept: it does not change once made, and a local
/// preview reuses it instead of preparing the levels again.
pub(super) fn detached(source: &Source) -> Source {
    let mut source = source.clone();
    if let Source::Mesh(draft) = &mut source {
        draft.cancel = Arc::new(AtomicBool::new(false));
        draft.progress = Arc::new(AtomicU32::new(0));
        draft.quote = None;
        draft.quoted_at = None;
        draft.previous_quote = None;
        draft.pending = None;
        draft.discarded_quotes.clear();
    }
    source
}

impl Imports {
    /// The local preview that shows a row in the world: the row itself when
    /// it is a local preview, else its twin, if it was tried.
    pub fn shown_by(&self, id: Uuid) -> Option<Uuid> {
        let entry = self.entries.iter().find(|e| e.id == id)?;
        if entry.local {
            return Some(id);
        }
        self.entries.iter().find(|e| e.twin_of == Some(id)).map(|e| e.id)
    }

    /// The row's local preview, made for it the first time it is tried.
    pub fn ensure_twin(&mut self, id: Uuid) -> Option<Uuid> {
        if let Some(shown) = self.shown_by(id) {
            return Some(shown);
        }
        let row = self.entries.iter().find(|e| e.id == id)?;
        let source = detached(row.source.as_ref()?);
        let mut twin = Entry::with_cached_alpha(row.path.clone(), Ok(source), row.options, Some(row.empty_alpha));
        twin.name.clone_from(&row.name);
        twin.description.clone_from(&row.description);
        twin.material_index = row.material_index;
        twin.loose_maps.clone_from(&row.loose_maps);
        twin.image_size_limit = row.image_size_limit;
        twin.local_model = row.local_model;
        twin.local_use_scale = row.local_use_scale;
        twin.local_scene = row.local_scene;
        twin.full_look = row.full_look;
        // its source is the row's, read when the row's was
        twin.read_stamp.clone_from(&row.read_stamp);
        twin.fingerprint.clone_from(&row.fingerprint);
        twin.local = true;
        twin.selected = false;
        twin.twin_of = Some(id);
        twin.twin_synced = row.preview_generation;
        let twin_id = twin.id;
        self.entries.push(twin);
        Some(twin_id)
    }

    /// Each frame: a twin whose row changed takes the row's source again (a
    /// new generation, which `publish_local` shows in place of the old one);
    /// the twins whose row is gone are returned, for the app to take them
    /// off what they are shown on and remove them, except a staged local
    /// preview, which becomes one of its own again (`stage::unstage`).
    pub fn sync_twins(&mut self) -> Vec<Uuid> {
        let mut orphans = Vec::new();
        type Row = (
            u64,
            Option<Source>,
            (usize, bool, bool, bool),
            import_texture::Options,
            (local::Stamp, Option<stored::Fingerprint>),
        );
        let rows: HashMap<Uuid, Row> = self
            .entries
            .iter()
            .filter(|e| e.twin_of.is_none() && self.entries.iter().any(|t| t.twin_of == Some(e.id)))
            .map(|e| {
                (
                    e.id,
                    (
                        e.preview_generation,
                        e.source.as_ref().map(detached),
                        (e.local_model, e.local_use_scale, e.local_scene, e.full_look),
                        e.options,
                        (e.read_stamp.clone(), e.fingerprint.clone()),
                    ),
                )
            })
            .collect();
        for twin in self.entries.iter_mut() {
            let Some(row) = twin.twin_of else { continue };
            let Some((generation, source, (model, use_scale, scene, full_look), options, (read, fingerprint))) = rows.get(&row) else {
                // a local preview of its own before Add to the upload stays
                // one when its row is gone by any way (uploaded and retired)
                if twin.staged {
                    twin.twin_of = None;
                    twin.staged = false;
                    // the file's watch went with the row: a new one from
                    // the stamps of what the twin shows (read when the row
                    // last gave it its source), so a version saved since
                    // is loaded at the next check; its refresh off until
                    // turned on again
                    twin.watch = Some(super::local::Watch::new(super::files::watch_paths(twin), &twin.read_stamp));
                    twin.local_live = false;
                } else {
                    orphans.push(twin.id);
                }
                continue;
            };
            twin.local_model = *model;
            twin.local_use_scale = *use_scale;
            twin.local_scene = *scene;
            twin.full_look = *full_look;
            if twin.twin_synced == *generation {
                continue;
            }
            twin.twin_synced = *generation;
            if let Some(source) = source {
                twin.source = Some(source.clone());
                twin.read_stamp.clone_from(read);
                twin.fingerprint.clone_from(fingerprint);
                twin.options = *options;
                twin.preview_generation += 1;
                twin.local_failed_generation = None;
                twin.preview_error = None;
            }
        }
        orphans
    }

    /// How many objects show the row (or its twin) in this viewer.
    pub fn shown_on(&self, id: Uuid) -> usize {
        let Some(shown) = self.shown_by(id) else { return 0 };
        let mut objects: HashSet<Uuid> = self
            .local_targets
            .iter()
            .filter(|(_, target)| target.entry == shown)
            .map(|(object, _)| *object)
            .collect();
        objects.extend(
            self.local_appearance_targets
                .iter()
                .filter(|(_, appearance)| appearance.contains(shown))
                .map(|((object, _), _)| *object),
        );
        objects.len()
    }

    /// The rows shown in the world or being placed (`shown_on` above zero,
    /// or `placing`), found once for a whole queue: only local previews
    /// show anything, so the walk is over them and the world's targets,
    /// never the queue once per row.
    pub fn shown_rows(&self) -> HashSet<Uuid> {
        let mut showing: HashSet<Uuid> = self.local_targets.values().map(|target| target.entry).collect();
        showing.extend(self.local_rez.as_ref().map(|rez| rez.entry));
        let mut rows = HashSet::new();
        for entry in self.entries.iter().filter(|entry| entry.local) {
            let shows = showing.contains(&entry.id)
                || self
                    .local_appearance_targets
                    .values()
                    .any(|appearance| appearance.contains(entry.id));
            if shows {
                // a local preview's own row, or the row its twin shows
                rows.insert(entry.twin_of.unwrap_or(entry.id));
            }
        }
        rows
    }

    /// Whether the preview anchor being created (or the next prim rezzed
    /// with the Create tool) takes this row.
    pub fn placing(&self, id: Uuid) -> bool {
        self.shown_by(id)
            .is_some_and(|shown| self.local_rez.as_ref().is_some_and(|rez| rez.entry == shown))
    }

    /// Rows of the queue, and the local previews of their own (from the
    /// texture picker, kept from an earlier session): not the twins.
    pub fn listed(entry: &Entry) -> bool {
        entry.twin_of.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows shown in the world, found once for the queue, are the rows
    /// `shown_on` and `placing` name one by one: a row through its twin
    /// (on an object, as an appearance, or being placed), a local preview
    /// through itself, and no row that is not shown.
    #[test]
    fn the_shown_rows_are_those_each_row_s_test_names() {
        let mut imports = Imports::default();
        let worn = mesh_row(&mut imports);
        let painted = mesh_row(&mut imports);
        let placed = mesh_row(&mut imports);
        let idle = mesh_row(&mut imports);
        let own = mesh_row(&mut imports);
        let tried = mesh_row(&mut imports);
        let twin = |imports: &mut Imports, row| imports.ensure_twin(row).expect("twin");
        let worn_twin = twin(&mut imports, worn);
        let painted_twin = twin(&mut imports, painted);
        let placed_twin = twin(&mut imports, placed);
        twin(&mut imports, tried);
        imports.entries.iter_mut().find(|e| e.id == own).expect("own").local = true;
        let target = |entry| local::Target {
            entry,
            model: 0,
            use_scale: false,
            scene: false,
        };
        imports.local_targets.insert(Uuid::from_u128(1), target(worn_twin));
        imports.local_targets.insert(Uuid::from_u128(2), target(own));
        imports.local_appearance_targets.insert(
            (Uuid::from_u128(3), None),
            crate::world::objects::LocalAppearance::Texture(painted_twin),
        );
        imports.local_rez = Some(local::Rez {
            entry: placed_twin,
            known: Default::default(),
            anchor: None,
            scale: None,
            point: None,
        });
        let rows = imports.shown_rows();
        for row in [worn, painted, placed, idle, own, tried] {
            let one_by_one = imports.shown_on(row) > 0 || imports.placing(row);
            assert_eq!(rows.contains(&row), one_by_one, "row {row}");
        }
        assert_eq!(rows.len(), 4, "worn, painted, placed and the local preview");
    }

    fn mesh_row(imports: &mut Imports) -> Uuid {
        let draft = super::super::tests::mesh_fixture();
        let entry = Entry::new(PathBuf::from("dress.dae"), Ok(Source::Mesh(Box::new(draft))), Default::default());
        let id = entry.id;
        imports.entries.push(entry);
        id
    }

    #[test]
    fn a_tried_row_gets_one_hidden_twin_that_follows_its_settings() {
        let mut imports = Imports::default();
        let row = mesh_row(&mut imports);
        assert_eq!(imports.shown_by(row), None, "not tried yet");
        let twin = imports.ensure_twin(row).expect("twin");
        assert_eq!(imports.ensure_twin(row), Some(twin), "tried again: the same twin");
        assert_eq!(imports.entries.len(), 2);
        let copy = imports.entries.iter().find(|e| e.id == twin).expect("twin");
        assert!(copy.local && !copy.selected && copy.twin_of == Some(row));
        assert!(!Imports::listed(copy), "hidden from the queue");
        // its own job state: cancelling the row's work leaves the twin's
        let (Some(Source::Mesh(a)), Some(Source::Mesh(b))) = (&imports.entries[0].source, &copy.source) else {
            panic!("meshes")
        };
        assert!(!Arc::ptr_eq(&a.cancel, &b.cancel) && !Arc::ptr_eq(&a.progress, &b.progress));
        // nothing changed: nothing to take again
        let generation = copy.preview_generation;
        assert!(imports.sync_twins().is_empty());
        assert_eq!(imports.entries[1].preview_generation, generation);
        // the row's settings change: the twin takes its source again
        if let Some(Source::Mesh(draft)) = &mut imports.entries[0].source {
            draft.options.lock_scale = !draft.options.lock_scale;
        }
        let lock = matches!(&imports.entries[0].source, Some(Source::Mesh(d)) if d.options.lock_scale);
        imports.entries[0].preview_generation += 1;
        imports.entries[0].local_use_scale = true;
        assert!(imports.sync_twins().is_empty());
        let copy = &imports.entries[1];
        assert_eq!(copy.preview_generation, generation + 1, "a new generation to show");
        assert!(matches!(&copy.source, Some(Source::Mesh(d)) if d.options.lock_scale == lock));
        assert!(copy.local_use_scale);
        // the look switch follows at once, without preparing again
        imports.entries[0].full_look = false;
        assert!(imports.sync_twins().is_empty());
        assert!(!imports.entries[1].full_look);
        assert_eq!(imports.entries[1].preview_generation, generation + 1);
    }

    #[test]
    fn a_twin_without_its_row_is_handed_back_and_a_local_row_is_its_own() {
        let mut imports = Imports::default();
        let row = mesh_row(&mut imports);
        let twin = imports.ensure_twin(row).expect("twin");
        imports.entries.retain(|e| e.id != row);
        assert_eq!(imports.sync_twins(), vec![twin], "the app takes it off and removes it");
        // a local preview of its own shows itself
        let local = mesh_row(&mut imports);
        imports.entries.last_mut().expect("row").local = true;
        assert_eq!(imports.ensure_twin(local), Some(local));
        assert_eq!(imports.entries.iter().filter(|e| e.twin_of.is_some()).count(), 1);
    }

    #[test]
    fn the_way_follows_the_kind() {
        let mut imports = Imports::default();
        let row = mesh_row(&mut imports);
        let entry = imports.entries.iter().find(|e| e.id == row).expect("row");
        assert_eq!(Way::of(entry), Some(Way::Place), "a static mesh is placed");
        let skeleton = aurora_assets::Skeleton::parse(include_bytes!("../../assets/character/avatar_skeleton.xml")).expect("skeleton");
        let scene = aurora_assets::import_mesh::collada::parse(demo::tail_dae().as_bytes(), &skeleton).expect("rigged");
        let mut draft = mesh::Draft::new(scene, HashMap::new());
        draft.options.skin = true;
        let rigged = Entry::new(PathBuf::from("tail.dae"), Ok(Source::Mesh(Box::new(draft))), Default::default());
        assert_eq!(Way::of(&rigged), Some(Way::WearOn), "a rigged mesh is worn");
        let texture = Entry::new(
            PathBuf::from("a.png"),
            Ok(Source::Texture(Arc::new(aurora_assets::DecodedImage {
                width: 1,
                height: 1,
                components: 3,
                data: vec![255; 3],
                discard: 0,
            }))),
            Default::default(),
        );
        assert_eq!(Way::of(&texture), Some(Way::Faces));
    }
}
