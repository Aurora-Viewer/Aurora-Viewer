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
    pub architecture: Architecture,
    /// Shown first, and marked.
    pub recommended: bool,
    /// The catalogue key of its one-line description.
    pub description: &'static str,
}

/// The specialized translation models offered, ordered from smallest to
/// largest with no single model marked recommended. Sizes and hashes from
/// the Hugging Face API (`/api/models/<repo>/tree/<commit>`), checked
/// against the files.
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
        architecture: Architecture::HunyuanDense,
        recommended: false,
        description: "ui-options-translate-model-hy-mt3-1-8b",
    },
    // Google TranslateGemma 4B IT quantized to Q4_K_M GGUF (Gemma 3, 55 languages).
    Model {
        id: "translategemma-4b-it-q4_k_m",
        name: "TranslateGemma 4B IT",
        file: "translategemma-4b-it.Q4_K_M.gguf",
        size: 2_489_909_760,
        sha256: "81200d03e843d2ec1ece6eeafe7d13cb6e5211e1fcd336ade55790b683a08330",
        url: "https://huggingface.co/mradermacher/translategemma-4b-it-GGUF/resolve/d37868f759d2f817a43d28dd80cf9f982ffa62fd/translategemma-4b-it.Q4_K_M.gguf",
        extra_files: &[],
        repo: "mradermacher/translategemma-4b-it-GGUF",
        license: "Gemma",
        architecture: Architecture::Gemma3,
        recommended: false,
        description: "ui-options-translate-model-translategemma-4b",
    },
    // Meta NLLB-200 Distilled 1.3B (M2M100 encoder-decoder, safetensors PR #5
    // on facebook/nllb-200-distilled-1.3B, with its tokenizer.json beside it).
    Model {
        id: "nllb-200-distilled-1.3b",
        name: "NLLB-200 Distilled 1.3B",
        file: "model.safetensors",
        size: 5_482_673_832,
        sha256: "b1906bf1213d4a5a2762dcde6a78805a32b9e827d6118856a59afc901fc93b5d",
        url: "https://huggingface.co/facebook/nllb-200-distilled-1.3B/resolve/f9e6ff7fc090740fcce5af7d7636cb27a33d0f18/model.safetensors",
        extra_files: &[ExtraFile {
            file: "tokenizer.json",
            size: 17_331_176,
            sha256: "e316b82de11d0f951f370943b3c438311629547285129b0b81dadabd01bca665",
            url: "https://huggingface.co/facebook/nllb-200-distilled-1.3B/resolve/f9e6ff7fc090740fcce5af7d7636cb27a33d0f18/tokenizer.json",
        }],
        repo: "facebook/nllb-200-distilled-1.3B",
        license: "CC-BY-NC-4.0",
        architecture: Architecture::Nllb,
        recommended: false,
        description: "ui-options-translate-model-nllb-1-3b",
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
        assert!(MODELS.iter().filter(|m| m.recommended).count() <= 1);
        assert_eq!(recommended().id, ordered().next().unwrap().id);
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
