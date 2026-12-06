// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltexturecache.cpp, newview/lltexturecache.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The codestreams the pnj2k trial reads (`examples/pnj2k_compare.rs`,
//! `aurora-assets/examples/pnj2k_encode.rs`): plain `.j2c` / `.j2k` files of
//! folders, or the textures of a Firestorm texture cache, read where they
//! are. Aurora's own store is sealed and is never read here.
//!
//! A Firestorm cache follows `LLTextureCache` (lltexturecache.h): the file
//! `texture.entries` holds an `EntriesInfo` (version, address size, 32
//! bytes of encoder name, the entry count: 44 bytes) and then one `Entry` a
//! texture (its id, the image's whole size, the size of its body file, a
//! time: 28 bytes); `texture.cache` holds the first
//! `TEXTURE_CACHE_ENTRY_SIZE` (600) bytes of entry `i` at `i * 600`, and
//! `<first hex digit of the id>/<id>.texture` the bytes after them.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `TEXTURE_CACHE_ENTRY_SIZE` (`FIRST_PACKET_SIZE`, lltexturecache.cpp).
const ENTRY_HEADER: usize = 600;
/// `sizeof(EntriesInfo)`.
const INFO_SIZE: usize = 44;
/// `sizeof(Entry)`.
const ENTRY_SIZE: usize = 28;

/// One texture of the corpus, read on demand. Its name is a short tag, not
/// its asset id: these are other residents' textures, whose ids the tools
/// never print (AGENTS.md section 2, "No side route"), as the viewer writes
/// an id it may not show (`hidden-` and a tag).
pub struct Texture {
    pub name: String,
    source: Source,
}

enum Source {
    File(PathBuf),
    Firestorm {
        headers: Arc<Vec<u8>>,
        index: usize,
        image_size: usize,
        body: Option<PathBuf>,
    },
}

impl Texture {
    /// Its bytes, and whether they are the whole codestream. A plain file
    /// is taken as whole: a decode that finds it cut says so.
    pub fn read(&self) -> Option<(Vec<u8>, bool)> {
        match &self.source {
            Source::File(path) => std::fs::read(path).ok().map(|d| (d, true)),
            Source::Firestorm {
                headers,
                index,
                image_size,
                body,
            } => {
                let start = index * ENTRY_HEADER;
                let head_len = ENTRY_HEADER.min(*image_size);
                let mut data = headers.get(start..start + head_len)?.to_vec();
                if let Some(body) = body {
                    data.extend_from_slice(&std::fs::read(body).ok()?);
                }
                // SOC then SIZ
                if !data.starts_with(&[0xFF, 0x4F, 0xFF, 0x51]) {
                    return None;
                }
                let whole = data.len() == *image_size;
                Some((data, whole))
            }
        }
    }
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

/// `hidden-` and eight hex digits of a hash of `id`: stable from run to
/// run, so that a texture named by one tool is found by another.
fn hidden(id: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    format!("hidden-{:08x}", h.finish() as u32)
}

fn uuid(b: &[u8]) -> String {
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

fn firestorm(dir: &Path) -> Vec<Texture> {
    let (Ok(entries), Ok(headers)) = (std::fs::read(dir.join("texture.entries")), std::fs::read(dir.join("texture.cache"))) else {
        eprintln!("{}: no texture.entries or texture.cache", dir.display());
        return Vec::new();
    };
    let headers = Arc::new(headers);
    let count = le32(&entries, 40).unwrap_or(0) as usize;
    let count = count.min(entries.len().saturating_sub(INFO_SIZE) / ENTRY_SIZE);
    let mut out = Vec::new();
    for index in 0..count {
        let e = &entries[INFO_SIZE + index * ENTRY_SIZE..INFO_SIZE + (index + 1) * ENTRY_SIZE];
        if e[..16].iter().all(|&b| b == 0) {
            continue;
        }
        let id = uuid(&e[..16]);
        let image_size = i32::from_le_bytes(e[16..20].try_into().unwrap_or_default());
        let body_size = i32::from_le_bytes(e[20..24].try_into().unwrap_or_default());
        let Ok(image_size) = usize::try_from(image_size) else { continue };
        if image_size == 0 || (index + 1) * ENTRY_HEADER > headers.len() {
            continue;
        }
        let body = (body_size > 0).then(|| dir.join(&id[..1]).join(format!("{id}.texture")));
        if body.as_ref().is_some_and(|b| !b.is_file()) {
            continue;
        }
        out.push(Texture {
            name: hidden(&id),
            source: Source::Firestorm {
                headers: Arc::clone(&headers),
                index,
                image_size,
                body,
            },
        });
    }
    out
}

/// The textures of `paths` (folders or files) and of a Firestorm texture
/// cache, sorted by name, then `sample` of them evenly over that order.
pub fn load(paths: &[PathBuf], firestorm_cache: Option<&Path>, sample: usize) -> Vec<Texture> {
    let mut out = Vec::new();
    for p in paths {
        let files: Vec<PathBuf> = if p.is_dir() {
            std::fs::read_dir(p)
                .map(|d| d.flatten().map(|e| e.path()).collect())
                .unwrap_or_default()
        } else {
            vec![p.clone()]
        };
        for path in files {
            if matches!(path.extension().and_then(|e| e.to_str()), Some("j2c" | "j2k")) {
                let name = hidden(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                out.push(Texture {
                    name,
                    source: Source::File(path),
                });
            }
        }
    }
    if let Some(dir) = firestorm_cache {
        out.extend(firestorm(dir));
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    if out.len() > sample {
        let step = out.len() as f64 / sample as f64;
        let picks: Vec<usize> = (0..sample).map(|i| (i as f64 * step) as usize).collect();
        let mut keep = picks.into_iter().peekable();
        out = out
            .into_iter()
            .enumerate()
            .filter_map(|(i, t)| {
                if keep.peek() == Some(&i) {
                    keep.next();
                    Some(t)
                } else {
                    None
                }
            })
            .collect();
    }
    out
}
