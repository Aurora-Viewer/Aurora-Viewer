//! One Aurora inflater per worker, with the input and output buffers
//! owned separately by the shared level and skin pools.
use std::cell::RefCell;

use super::{AssetError, MAX_DECOMPRESSED_SIZE};
use aurora_mesh::inflate::{Error, Inflater};

thread_local! {
    static DECODER: RefCell<Inflater> = RefCell::default();
}

impl From<Error> for AssetError {
    fn from(e: Error) -> Self {
        match e {
            Error::Empty => AssetError::Truncated("compressed mesh section"),
            Error::Truncated => AssetError::Truncated("zlib stream"),
            Error::TooLarge => AssetError::TooLarge("decompressed mesh section"),
            Error::Corrupt(what) => AssetError::Decompress(what.into()),
        }
    }
}

pub(super) fn expand(input: &[u8], out: &mut Vec<u8>) -> Result<(), AssetError> {
    DECODER.with_borrow_mut(|d| d.zlib(input, MAX_DECOMPRESSED_SIZE, out))?;
    Ok(())
}

pub(super) const PROBE: usize = 64;

/// Only a short complete stream certifies its data at this stage. Longer
/// streams are fully validated when the actual level is decoded.
pub(super) fn prefix<'a>(input: &[u8], out: &'a mut [u8; PROBE]) -> Result<&'a [u8], AssetError> {
    let start = DECODER.with_borrow_mut(|d| d.zlib_prefix(input, out))?;
    if start.len < PROBE && !start.finished {
        return Err(AssetError::Truncated("zlib stream"));
    }
    Ok(&out[..start.len])
}

#[cfg(test)]
mod tests;
