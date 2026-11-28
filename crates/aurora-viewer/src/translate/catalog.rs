//! The models Preferences › Chat › Translation offers to download: one row
//! each, pinned to a commit of its Hugging Face repository, with the size
//! and SHA-256 of the file published there (its LFS object). Nothing else
//! is ever kept: a download whose size or hash differs is deleted
//! (`download.rs`). A new model is one more row; a family the engine does
//! not load yet also needs its loader (`aurora_translate::Architecture`).

use aurora_translate::Architecture;
use std::path::{Path, PathBuf};

/// A model of the catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    /// Stable, and the name of its folder under the models' folder: a
    /// `tokenizer.json` beside one model is never taken for another
    /// (`aurora_translate::engine::tokenizer_beside`).
    pub id: &'static str,
    /// As its authors name it (not translated).
    pub name: &'static str,
    /// The GGUF file, as published.
    pub file: &'static str,
    pub size: u64,
    /// Hex, the file's LFS object id.
    pub sha256: &'static str,
    /// `https://huggingface.co/<repo>/resolve/<commit>/<file>`: a fixed
    /// revision, never `main`.
    pub url: &'static str,
    /// The Hugging Face repository, shown as its source.
    pub repo: &'static str,
    /// Its licence, as its repository states it (SPDX).
    pub license: &'static str,
    pub architecture: Architecture,
    /// Shown first, and marked.
    pub recommended: bool,
    /// The catalogue key of its one-line description.
    pub description: &'static str,
}

/// The models offered, in this order after the recommended one. Sizes and
/// hashes from the Hugging Face API (`/api/models/<repo>/tree/<commit>`),
/// checked against the files.
pub const MODELS: &[Model] = &[
    Model {
        id: "qwen2.5-1.5b-instruct-q4_k_m",
        name: "Qwen2.5 1.5B Instruct",
        file: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
        size: 1_117_320_736,
        sha256: "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e",
        url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/91cad51170dc346986eccefdc2dd33a9da36ead9/qwen2.5-1.5b-instruct-q4_k_m.gguf",
        repo: "Qwen/Qwen2.5-1.5B-Instruct-GGUF",
        license: "Apache-2.0",
        architecture: Architecture::Qwen2,
        recommended: true,
        description: "ui-options-translate-model-qwen25-1-5b-memory",
    },
    // (mostly Q5_0, its width not being a multiple of 256: in this engine
    // its first token comes later than the 1.5B's, not sooner)
    Model {
        id: "qwen2.5-0.5b-instruct-q4_k_m",
        name: "Qwen2.5 0.5B Instruct",
        file: "qwen2.5-0.5b-instruct-q4_k_m.gguf",
        size: 491_400_032,
        sha256: "74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db",
        url: "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/9217f5db79a29953eb74d5343926648285ec7e67/qwen2.5-0.5b-instruct-q4_k_m.gguf",
        repo: "Qwen/Qwen2.5-0.5B-Instruct-GGUF",
        license: "Apache-2.0",
        architecture: Architecture::Qwen2,
        recommended: false,
        description: "ui-options-translate-model-qwen25-0-5b",
    },
    // Unsloth's quantization of Qwen/Qwen3-4B-Instruct-2507 (Qwen publishes
    // no GGUF of the 2507 instruct): the non-thinking instruct, ChatML.
    // Better translations than the 1.5B (examples/spike.rs, 30 chat lines
    // into German and English: 37 of 45 right against 27), at 2.5 times the
    // time a line and, in the viewer, 7.3 GiB of working set against 2.9
    // (10.6 GiB of commit against 3.2).
    Model {
        id: "qwen3-4b-instruct-2507-q4_k_m",
        name: "Qwen3 4B Instruct 2507",
        file: "Qwen3-4B-Instruct-2507-Q4_K_M.gguf",
        size: 2_497_281_120,
        sha256: "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597",
        url: "https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF/resolve/a06e946bb6b655725eafa393f4a9745d460374c9/Qwen3-4B-Instruct-2507-Q4_K_M.gguf",
        repo: "unsloth/Qwen3-4B-Instruct-2507-GGUF",
        license: "Apache-2.0",
        architecture: Architecture::Qwen3,
        recommended: false,
        description: "ui-options-translate-model-qwen3-4b",
    },
];

/// The catalogue's model of that id.
pub fn get(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.id == id)
}

/// The models as Preferences lists them: the recommended one first.
pub fn ordered() -> impl Iterator<Item = &'static Model> {
    MODELS
        .iter()
        .filter(|m| m.recommended)
        .chain(MODELS.iter().filter(|m| !m.recommended))
}

/// The model offered when nothing else is chosen.
pub fn recommended() -> &'static Model {
    ordered().next().expect("the catalogue is not empty")
}

impl Model {
    /// Where it is once downloaded under `models`.
    pub fn path_in(&self, models: &Path) -> PathBuf {
        models.join(self.id).join(self.file)
    }

    /// Its one-line description, in the interface's language.
    pub fn description(&self) -> &'static str {
        aurora_i18n::text(self.description)
    }

    /// The SHA-256 a download must have.
    pub fn sha256_bytes(&self) -> Option<[u8; 32]> {
        let hex = self.sha256.as_bytes();
        if hex.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, byte) in out.iter_mut().enumerate() {
            let pair = std::str::from_utf8(&hex[i * 2..i * 2 + 2]).ok()?;
            *byte = u8::from_str_radix(pair, 16).ok()?;
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_pinned_to_a_commit_with_its_size_and_hash() {
        for m in MODELS {
            let commit = m
                .url
                .strip_prefix(&format!("https://huggingface.co/{}/resolve/", m.repo))
                .and_then(|rest| rest.strip_suffix(&format!("/{}", m.file)))
                .unwrap_or_else(|| panic!("{}: not https://huggingface.co/<repo>/resolve/<commit>/<file>", m.id));
            assert!(
                commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
                "{}: {commit} is no commit",
                m.id
            );
            assert!(m.sha256_bytes().is_some(), "{}: its SHA-256", m.id);
            assert!(m.sha256.bytes().all(|b| !b.is_ascii_uppercase()));
            assert!(m.size > 0 && m.file.ends_with(".gguf"));
            assert!(!m.license.is_empty() && !m.name.is_empty());
            assert!(
                m.id.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b)),
                "{}: a folder name on every system",
                m.id
            );
        }
    }

    #[test]
    fn ids_and_files_are_unique_and_one_model_is_recommended() {
        let mut ids: Vec<_> = MODELS.iter().map(|m| m.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), MODELS.len());
        let mut files: Vec<_> = MODELS.iter().map(|m| m.file).collect();
        files.sort_unstable();
        files.dedup();
        assert_eq!(files.len(), MODELS.len());
        assert_eq!(MODELS.iter().filter(|m| m.recommended).count(), 1);
        assert!(recommended().recommended);
        assert_eq!(ordered().count(), MODELS.len());
        assert_eq!(get(MODELS[1].id), Some(&MODELS[1]));
        assert_eq!(get("nothing"), None);
    }

    #[test]
    fn each_model_lives_in_its_own_folder() {
        let root = Path::new("models");
        for m in MODELS {
            let path = m.path_in(root);
            assert_eq!(path.parent().and_then(Path::file_name), Some(std::ffi::OsStr::new(m.id)));
            assert_eq!(path.file_name(), Some(std::ffi::OsStr::new(m.file)));
        }
    }

    #[test]
    fn every_description_is_in_the_english_catalogue() {
        for m in MODELS {
            assert!(aurora_i18n::lookup(m.description).is_some(), "{}: {}", m.id, m.description);
        }
    }

    #[test]
    fn every_family_has_a_loader() {
        for m in MODELS {
            assert_eq!(Architecture::from_gguf_name(m.architecture.gguf_name()), Some(m.architecture));
        }
    }
}
