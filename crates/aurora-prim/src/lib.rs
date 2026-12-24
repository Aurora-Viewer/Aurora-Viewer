// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Prim data model: volume parameters, texture entries, extra parameters,
//! and procedural geometry generation (port of `llprimitive` and
//! `llmath/llvolume.cpp` from the Second Life viewer, originally LGPL 2.1).

pub mod extra;
pub mod flexible;
pub mod grass;
pub mod noise;
mod pack;
pub mod params;
pub mod particles;
pub mod sculpt;
pub mod te;
pub mod tree;
pub mod volume;

pub use extra::{ExtraParams, LightParams, parse_extra_params};
pub use params::{PathParams, ProfileParams, RawShape, SculptParams, VolumeParams};
pub use sculpt::{generate_sculpt, sculpt_placeholder};
pub use te::{TextureEntry, TextureFace, parse_texture_entry};
pub use volume::{VolumeFace, VolumeMesh, generate_volume, lod_triangle_counts, num_faces};
