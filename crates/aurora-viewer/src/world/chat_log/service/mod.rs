// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llchatservicehistorycore.cpp, newview/llchatservicehistorycore.h
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Chat Service's direct-IM history on the viewer's side: the
//! per-resident CSV archive and the stitching of that archive with the
//! legacy plaintext transcript and the live session rows. Port of the
//! storage and composition halves of LLChatServiceHistoryCore
//! (indra/newview/llchatservicehistorycore.cpp, LL viewer 26.5, LGPL 2.1);
//! the wire format is `aurora_net::chat_service`.
//!
//! - `csv`: the archive's records, written and scanned from its bytes;
//! - `message`: a message of any source and the capture of a live
//!   message's clock;
//! - `merge`: the seam merge, the duplicate filter against live rows, the
//!   per-view composition and the session model update.

pub mod csv;
pub mod merge;
pub mod message;

#[cfg(test)]
mod tests;
