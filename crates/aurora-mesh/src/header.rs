// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llmeshrepository.h
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llmeshrepository.h
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, the mesh creator for
//     export)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The header map at the start of a mesh asset: where its sections are.
//!
//! Follows `LLMeshHeader::fromLLSD` and `LLMeshRepoThread::headerReceived` (Second Life viewer, indra/newview/llmeshrepository.cpp,
//! originally LGPL 2.1).

use crate::llsd::{Node, Reader, View};
use crate::{COSTS, DecodeError};

const HEADER: &str = "mesh header";
/// Assets of a later version are refused.
pub const MAX_VERSION: i32 = 999;

/// Sections are (absolute offset, size) pairs, not checked against the length of the asset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshHeader {
    pub header_size: usize,
    /// Lowest to high.
    pub lods: [Option<(usize, usize)>; 4],
    pub skin: Option<(usize, usize)>,
    pub physics_convex: Option<(usize, usize)>,
    pub physics_mesh: Option<(usize, usize)>,
    pub version: i32,
    /// The UUID's bytes, nil when the header names none.
    pub creator: [u8; 16],
}

/// `data` is the asset from its first byte, as much of it as is there: what follows the header is ignored.
pub fn parse_header(data: &[u8]) -> Result<MeshHeader, DecodeError> {
    let fail = |e| DecodeError::llsd(e, HEADER);
    let mut reader = Reader::new(data, COSTS).map_err(fail)?;
    let mut sections = [View::default(); 7];
    let (mut version, mut creator, mut deleted) = (View::default(), View::default(), false);
    let root = reader.enter(0).map_err(fail)?;
    let Node::Map(count) = root else {
        reader.finish(root, 0).map_err(fail)?;
        return Err(DecodeError::Invalid("mesh header is not a map"));
    };
    for _ in 0..count {
        let key = reader.key().map_err(fail)?;
        let value = reader.value(1).map_err(fail)?;
        // The last of repeated keys wins.
        match key {
            b"lowest_lod" => sections[0] = value,
            b"low_lod" => sections[1] = value,
            b"medium_lod" => sections[2] = value,
            b"high_lod" => sections[3] = value,
            b"skin" => sections[4] = value,
            b"physics_convex" => sections[5] = value,
            b"physics_mesh" => sections[6] = value,
            b"version" => version = value,
            b"creator" => creator = value,
            b"404" => deleted = true,
            _ => {}
        }
    }
    reader.leave_map().map_err(fail)?;
    let version = version.as_i32();
    if version > MAX_VERSION {
        return Err(DecodeError::UnsupportedVersion(version));
    }
    if deleted {
        return Err(DecodeError::Invalid("mesh header marked 404"));
    }
    let header_size = reader.position();
    let [l0, l1, l2, l3, skin, physics_convex, physics_mesh] = sections.map(|s| section(s, header_size));
    let lods = [l0, l1, l2, l3];
    if lods.iter().all(Option::is_none) {
        return Err(DecodeError::Invalid("mesh header has no LOD"));
    }
    Ok(MeshHeader {
        header_size,
        lods,
        skin,
        physics_convex,
        physics_mesh,
        version,
        creator: creator.as_uuid(),
    })
}

fn section(v: View<'_>, header_size: usize) -> Option<(usize, usize)> {
    let (mut offset, mut size) = (View::default(), View::default());
    for (key, value) in v.entries() {
        match key {
            b"offset" => offset = value,
            b"size" => size = value,
            _ => {}
        }
    }
    let offset = usize::try_from(offset.as_i32()).ok()?;
    let size = usize::try_from(size.as_i32()).ok().filter(|&s| s > 0)?;
    Some((header_size.checked_add(offset)?, size))
}
