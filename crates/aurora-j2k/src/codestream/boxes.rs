//! Where the codestream is: a JP2 file has it in one of its boxes.

use super::markers::{SIZ, SOC};
use crate::picture::Error::{self, Damaged};
use std::ops::Range;

/// The first box of a JP2 file, whole.
const SIGNATURE: &[u8] = b"\0\0\0\x0CjP  \r\n\x87\n";

/// How every codestream starts.
const START: [u8; 4] = [(SOC >> 8) as u8, SOC as u8, (SIZ >> 8) as u8, SIZ as u8];

/// The codestream of `file`: all of it, or what its JP2 boxes have; and whether it starts as it should, and is as long as its box says. The
/// other boxes are passed over: what they say of colours is for programs that manage them. When they lead nowhere one of them is damaged,
/// and the codestream is where such a thing starts.
pub fn codestream(file: &[u8]) -> Result<(Range<usize>, bool), Error> {
    if let Some(is_right) = starts_right(file) {
        return Ok((0..file.len(), is_right));
    }
    let anywhere = || Some((file.windows(START.len()).position(|bytes| bytes == START)?..file.len(), false));
    in_boxes(file).or_else(anywhere).ok_or(Damaged("no codestream"))
}

/// Whether a codestream starts there as it should. `None` when none does: one byte of its start may be damaged, for nothing else has the
/// three others.
fn starts_right(bytes: &[u8]) -> Option<bool> {
    let wrong = START.iter().enumerate().filter(|&(at, byte)| bytes.get(at) != Some(byte)).count();
    (wrong < 2).then_some(wrong == 0)
}

/// The codestream of a file that is made of boxes.
fn in_boxes(file: &[u8]) -> Option<(Range<usize>, bool)> {
    if !file.starts_with(SIGNATURE) {
        return None;
    }
    let mut at = 0;
    while at < file.len() {
        let number = |from: usize, count: usize| {
            let bytes = file.get(at + from..at + from + count)?;
            Some(bytes.iter().fold(0u64, |value, &byte| value << 8 | u64::from(byte)))
        };
        let (mut length, kind, mut header) = (number(0, 4)?, number(4, 4)?, 8);
        // 1: the length is in the eight bytes that follow
        if length == 1 {
            (length, header) = (number(8, 8)?, 16);
        }
        // 0: to the end of the file
        let end = if length == 0 {
            file.len()
        } else {
            at.saturating_add(usize::try_from(length).unwrap_or(usize::MAX))
        };
        // (one that is shorter than its own header leads nowhere)
        let body = file.get(at + header..end.min(file.len()))?;
        if kind == u64::from(u32::from_be_bytes(*b"jp2c")) {
            let is_right = starts_right(body)?;
            return Some((at + header..at + header + body.len(), is_right && end <= file.len()));
        }
        at = end;
    }
    None
}
