// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llprimitive/llmodel.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llprimitive/llmodel.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.

//! The skin section: the joints a rigged mesh follows and their bind matrices.
//!
//! Follows `LLMeshSkinInfo::fromLLSD` (Second Life viewer, indra/llprimitive/llmodel.cpp, originally LGPL 2.1).

use crate::llsd::{LlsdError, Node, Reader, View, are_reals};
use crate::unpack::matrix;
use crate::{COSTS, DecodeError, SECTION, VALUE_COST};
use glam::Mat4;

const MAX_JOINTS: usize = 1024;
/// 2^60: a bind shape past it overflows once it is multiplied.
const MAX_BIND_SHAPE: f32 = 1_152_921_504_606_846_976.0;

/// Skin binding (port of `LLMeshSkinInfo`). The matrices are glam's, for column vectors: LL's `mMatrix[row][col]` of a row-vector matrix,
/// read as columns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkinInfo {
    pub joint_names: Vec<String>,
    pub inverse_bind: Vec<Mat4>,
    pub bind_shape: Mat4,
    pub alt_inverse_bind: Vec<Mat4>,
    pub pelvis_offset: f32,
    pub lock_scale_if_joint_position: bool,
}

impl SkinInfo {
    /// LL's `mBindPoseMatrix[i]` (bind shape followed by inverse bind), in column-vector form: `inverse_bind[i] * bind_shape`.
    pub fn bind_pose(&self, i: usize) -> Option<Mat4> {
        self.inverse_bind.get(i).map(|ib| *ib * self.bind_shape)
    }
}

/// `raw` is the inflated skin section. The names and matrices are emptied when their counts differ, which `mismatch` reports
/// (names, matrices).
pub fn decode_skin_with(raw: &[u8], mismatch: &mut dyn FnMut(usize, usize)) -> Result<SkinInfo, DecodeError> {
    let fail = |e| DecodeError::llsd(e, SECTION);
    let mut reader = Reader::new(raw, COSTS).map_err(fail)?;
    let root = reader.enter(0).map_err(fail)?;
    let Node::Map(count) = root else {
        reader.finish(root, 0).map_err(fail)?;
        return Err(DecodeError::Invalid("mesh skin is not a map"));
    };
    let [mut shape, mut pelvis, mut lock] = [None, None, None];
    let (mut names, mut inverse, mut alt) = (List::default(), None, List::default());
    for _ in 0..count {
        let key = reader.key().map_err(fail)?;
        // The last of repeated keys wins.
        match key {
            b"joint_names" => names = joint_names(&mut reader).map_err(fail)?,
            b"inverse_bind_matrix" => inverse = Some(matrices(&mut reader).map_err(fail)?),
            b"bind_shape_matrix" => shape = Some(reader.value(1).map_err(fail)?),
            b"alt_inverse_bind_matrix" => alt = matrices(&mut reader).map_err(fail)?,
            b"pelvis_offset" => pelvis = Some(reader.value(1).map_err(fail)?),
            b"lock_scale_if_joint_position" => lock = Some(reader.value(1).map_err(fail)?),
            _ => drop(reader.value(1).map_err(fail)?),
        }
    }
    reader.leave_map().map_err(fail)?;
    if names.too_long || alt.too_long || inverse.as_ref().is_some_and(|i| i.too_long) {
        return Err(DecodeError::TooLarge("mesh skin joint count"));
    }
    let mut joint_names = names.items;
    let mut inverse_bind = Vec::new();
    if let Some(inverse) = inverse {
        inverse_bind = inverse.items;
        if inverse_bind.len() != joint_names.len() {
            mismatch(joint_names.len(), inverse_bind.len());
            joint_names = Vec::new();
            inverse_bind = Vec::new();
        }
    }
    // A NaN fails the comparison.
    let bind_shape = shape
        .map(View::as_f32s)
        .filter(|m| m.iter().all(|v| v.abs() <= MAX_BIND_SHAPE))
        .map_or(Mat4::IDENTITY, |m| Mat4::from_cols_array(&m));
    Ok(SkinInfo {
        joint_names,
        inverse_bind,
        bind_shape,
        alt_inverse_bind: alt.items,
        pelvis_offset: pelvis.map_or(0.0, View::as_f32),
        lock_scale_if_joint_position: lock.is_some_and(View::as_bool),
    })
}

/// [`decode_skin_with`], a mismatch of names and matrices unreported.
pub fn decode_skin(raw: &[u8]) -> Result<SkinInfo, DecodeError> {
    decode_skin_with(raw, &mut |_, _| {})
}

/// The elements of an array, read while it is validated. A list too long is refused only once the whole document is known to
/// be sound, so it is noted, and its elements are not kept.
struct List<T> {
    items: Vec<T>,
    too_long: bool,
}

impl<T> Default for List<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            too_long: false,
        }
    }
}

/// Reads the list at the current position, `each` one of its elements. A value that is not an array has none, but the number
/// of entries of a map is held to the same limit.
#[inline(always)]
fn list<'a, T>(reader: &mut Reader<'a>, mut each: impl FnMut(&mut Reader<'a>) -> Result<T, LlsdError>) -> Result<List<T>, LlsdError> {
    let start = reader.view();
    let node = reader.enter(1)?;
    match node {
        Node::Array(count) if count as usize <= MAX_JOINTS => {
            let mut items = Vec::with_capacity(count as usize);
            for _ in 0..count {
                items.push(each(reader)?);
            }
            reader.leave_array()?;
            Ok(List { items, too_long: false })
        }
        _ => {
            reader.finish(node, 1)?;
            Ok(List {
                items: Vec::new(),
                too_long: start.len_up_to(MAX_JOINTS) > MAX_JOINTS,
            })
        }
    }
}

fn joint_names(reader: &mut Reader<'_>) -> Result<List<String>, LlsdError> {
    list(reader, |r| r.value(2).map(View::to_text))
}

fn matrices(reader: &mut Reader<'_>) -> Result<List<Mat4>, LlsdError> {
    // An array of 16 reals: its marks, and 9 bytes for each.
    const PLAIN: usize = 5 + 16 * 9 + 1;
    let plain = |b: &[u8; PLAIN]| b[..5] == *b"[\0\0\0\x10" && b[PLAIN - 1] == b']' && are_reals(&b[5..PLAIN - 1]);
    list(reader, |r| {
        let m = match r.known(16 * VALUE_COST, plain) {
            Some(b) => b[5..].first_chunk().map(matrix).unwrap_or_default(),
            None => r.value(2)?.as_f32s(),
        };
        Ok(Mat4::from_cols_array(&m))
    })
}
