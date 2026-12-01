//! The models Preferences › Chat › Translation offers to download: one row
//! each, pinned to a commit of its Hugging Face repository, with the size
//! and SHA-256 of the file published there (its LFS object). Nothing else
//! is ever kept: a download whose size or hash differs is deleted
//! (`download.rs`). A new model is one more row; a family the engine does
//! not load yet also needs its loader (`aurora_translate::Architecture`).

use aurora_translate::Architecture;
use std::path::{Path, PathBuf};

/// A companion file downloaded beside the model in its folder (such as
/// `tokenizer.json` for safetensors models).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtraFile {
    pub file: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub url: &'static str,
}

impl ExtraFile {
    pub fn sha256_bytes(&self) -> Option<[u8; 32]> {
        parse_sha256(self.sha256)
    }
}

/// A model of the catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    /// Stable, and the name of its folder under the models' folder: a
    /// `tokenizer.json` beside one model is never taken for another
    /// (`aurora_translate::engine::tokenizer_beside`).
    pub id: &'static str,
    /// As its authors name it (not translated).
    pub name: &'static str,
    /// The model file (GGUF or safetensors), as published.
    pub file: &'static str,
    pub size: u64,
    /// Hex, the file's LFS object id.
    pub sha256: &'static str,
    /// `https://huggingface.co/<repo>/resolve/<commit>/<file>`: a fixed
    /// revision, never `main`.
    pub url: &'static str,
    /// Companion files downloaded into the same folder before the model.
    pub extra_files: &'static [ExtraFile],
    /// The Hugging Face repository, shown as its source.
    pub repo: &'static str,
    /// Its licence, as its repository states it (SPDX).
    pub license: &'static str,
    /// Pinned raw URL to the model's full licence text (`resolve/<commit>/...`).
    pub license_url: &'static str,
    pub architecture: Architecture,
    /// Shown first, and marked.
    pub recommended: bool,
    /// The catalogue key of its one-line description.
    pub description: &'static str,
}

/// The open-source specialized translation models offered (OSI-approved
/// licences only; manual local GGUF / safetensors files remain supported via
/// "Choose a file…"). Sizes and hashes from the Hugging Face API
/// (`/api/models/<repo>/tree/<commit>`), checked against the files.
pub const MODELS: &[Model] = &[
    // Tencent Hy-MT3 1.8B imatrix Q4_K_M GGUF (hunyuan-dense, Apache-2.0,
    // 102 languages including all 16 chat languages).
    Model {
        id: "hy-mt3-1.8b-q4_k_m",
        name: "Hy-MT3 1.8B",
        file: "Hy-MT3-1.8B-Q4_K_M.gguf",
        size: 1_348_432_160,
        sha256: "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942",
        url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/Hy-MT3-1.8B-Q4_K_M.gguf",
        extra_files: &[],
        repo: "tencent/Hy-MT3-1.8B-GGUF",
        license: "Apache-2.0",
        license_url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/LICENSE.txt",
        architecture: Architecture::HunyuanDense,
        recommended: true,
        description: "ui-options-translate-model-hy-mt3-1-8b",
    },
    // Tencent Hy-MT3 1.8B Q8_0 GGUF (hunyuan-dense, Apache-2.0, 102 languages,
    // higher-precision intermediate tier between 1.8B Q4_K_M and 7B Q4_K_M).
    Model {
        id: "hy-mt3-1.8b-q8_0",
        name: "Hy-MT3 1.8B (Q8_0)",
        file: "Hy-MT3-1.8B-Q8_0.gguf",
        size: 1_908_528_448,
        sha256: "03e246991a57d31fe01ac203331e032eabd327ffd0098e570411b811f6119af8",
        url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/Hy-MT3-1.8B-Q8_0.gguf",
        extra_files: &[],
        repo: "tencent/Hy-MT3-1.8B-GGUF",
        license: "Apache-2.0",
        license_url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/LICENSE.txt",
        architecture: Architecture::HunyuanDense,
        recommended: false,
        description: "ui-options-translate-model-hy-mt3-1-8b-q8",
    },
    // Tencent Hy-MT3 7B imatrix Q4_K_M GGUF (hunyuan-dense, Apache-2.0,
    // 102 languages, flagship specialized translation quality).
    Model {
        id: "hy-mt3-7b-q4_k_m",
        name: "Hy-MT3 7B",
        file: "Hy-MT3-7B-Q4_K_M.gguf",
        size: 5_145_531_232,
        sha256: "e08a5098918c6615e1a84fbe714637237bfdc832e17761bdde4bb65878eb17c9",
        url: "https://huggingface.co/tencent/Hy-MT3-7B-GGUF/resolve/4447cb3fa166b0a9b7219fe942a7fa979ac46423/Hy-MT3-7B-Q4_K_M.gguf",
        extra_files: &[],
        repo: "tencent/Hy-MT3-7B-GGUF",
        license: "Apache-2.0",
        license_url: "https://huggingface.co/tencent/Hy-MT3-7B-GGUF/resolve/4447cb3fa166b0a9b7219fe942a7fa979ac46423/LICENSE.txt",
        architecture: Architecture::HunyuanDense,
        recommended: false,
        description: "ui-options-translate-model-hy-mt3-7b",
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

fn parse_sha256(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.as_bytes();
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

impl Model {
    /// Where it is once downloaded under `models`.
    pub fn path_in(&self, models: &Path) -> PathBuf {
        models.join(self.id).join(self.file)
    }

    /// Combined size of the model file and any companion files.
    pub fn total_size(&self) -> u64 {
        self.size + self.extra_files.iter().map(|f| f.size).sum::<u64>()
    }

    /// Its one-line description, in the interface's language.
    pub fn description(&self) -> &'static str {
        aurora_i18n::text(self.description)
    }

    /// The SHA-256 a download must have.
    pub fn sha256_bytes(&self) -> Option<[u8; 32]> {
        parse_sha256(self.sha256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_pinned_to_a_commit_with_its_size_and_hash() {
        let check_pinned = |id: &str, repo: &str, file: &str, url: &str, sha256: &str, size: u64| {
            let commit = url
                .strip_prefix(&format!("https://huggingface.co/{repo}/resolve/"))
                .and_then(|rest| rest.strip_suffix(&format!("/{file}")))
                .unwrap_or_else(|| panic!("{id}/{file}: not https://huggingface.co/<repo>/resolve/<commit>/<file>"));
            assert!(
                commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
                "{id}/{file}: {commit} is no commit",
            );
            assert!(parse_sha256(sha256).is_some(), "{id}/{file}: its SHA-256");
            assert!(sha256.bytes().all(|b| !b.is_ascii_uppercase()));
            assert!(size > 0);
        };
        for m in MODELS {
            check_pinned(m.id, m.repo, m.file, m.url, m.sha256, m.size);
            assert!(m.file.ends_with(".gguf") || m.file.ends_with(".safetensors"));
            for extra in m.extra_files {
                check_pinned(m.id, m.repo, extra.file, extra.url, extra.sha256, extra.size);
            }
            assert!(!m.license.is_empty() && m.license_url.starts_with("https://") && !m.name.is_empty());
            assert!(
                matches!(m.license, "Apache-2.0" | "MIT" | "GPL-3.0"),
                "{}: open-source licence",
                m.id
            );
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
        assert!(MODELS.iter().filter(|m| m.recommended).count() <= 1);
        assert_eq!(recommended().id, ordered().next().unwrap().id);
        assert_eq!(ordered().count(), MODELS.len());
        assert_eq!(get(MODELS[0].id), Some(&MODELS[0]));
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
