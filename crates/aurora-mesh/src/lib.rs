//! From the bytes of a Second Life mesh asset to what the GPU draws, in Rust alone.
//!
//! A section is decompressed ([`inflate`]). Its binary LLSD is validated and picked in one forward pass, without a tree ([`llsd`]), its
//! streams go straight from the document into the vectors of a [`MeshFace`] ([`unpack`], [`weights`]). [`build`] then makes what the GPU
//! draws of the face: vertices ([`vertices`]) with their tangents ([`tangents`]), skin records ([`skin_records`]) and an ordered triangle
//! list ([`order`]).
//!
//! Every step has one result, that of the plain rule its module describes, and several ways to it chosen by what the processor has
//! ([`cpu`]).
#![warn(clippy::undocumented_unsafe_blocks)]

pub mod build;
pub mod cpu;
pub mod header;
mod hidden;
pub mod inflate;
pub mod llsd;
pub mod lod;
pub mod order;
pub mod skin;
mod skin_records;
pub mod tangents;
pub mod unpack;
pub mod vertex;
mod vertices;
pub mod weights;

pub use header::{MeshHeader, parse_header};
pub use lod::{FaceCount, LodDecoder, MeshFace, Warning, decode_lod, decode_lod_with, lod_face_count, probe_face_count};
pub use skin::{SkinInfo, decode_skin, decode_skin_with};

use llsd::{Costs, LlsdError};

/// What the tree of a document would cost in memory, which decides the documents refused as too large.
pub const VALUE_COST: usize = 32;
pub const MAP_ENTRY_COST: usize = 112;
pub const COSTS: Costs = Costs {
    value: VALUE_COST,
    map_entry: MAP_ENTRY_COST,
};

/// Why a section or a header is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Truncated(&'static str),
    TooLarge(&'static str),
    Llsd(&'static str),
    Invalid(&'static str),
    UnsupportedVersion(i32),
}

impl DecodeError {
    fn llsd(e: LlsdError, document: &'static str) -> Self {
        match e {
            LlsdError::Eof => Self::Truncated(document),
            LlsdError::TooLarge => Self::TooLarge(document),
            LlsdError::Invalid(what) => Self::Llsd(what),
        }
    }
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated(what) => write!(f, "truncated {what}"),
            Self::TooLarge(what) => write!(f, "{what} too large"),
            Self::Llsd(what) => write!(f, "llsd: {what}"),
            Self::Invalid(what) => f.write_str(what),
            Self::UnsupportedVersion(v) => write!(f, "unsupported mesh version {v}"),
        }
    }
}

impl std::error::Error for DecodeError {}

const SECTION: &str = "mesh section llsd";
