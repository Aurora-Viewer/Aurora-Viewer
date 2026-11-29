// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterland.cpp, newview/llfloaterland.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Save / open dialogs of the access list export and import (FS:PP), run
//! on their own thread so the viewer keeps drawing (LLFilePickerReplyThread).

use std::sync::mpsc;

pub(crate) enum Done {
    Saved(String),
    /// The file's text, for the list kind (AL_ACCESS / AL_BAN).
    Opened(u32, String),
    Failed(String),
    Cancelled,
}

pub(crate) struct Job(mpsc::Receiver<Done>);

impl Job {
    pub(crate) fn try_take(&self) -> Option<Done> {
        self.0.try_recv().ok()
    }
}

/// FFSAVE_CSV with a suggested name, then write `text`.
pub(crate) fn save(file_name: &str, text: String) -> Job {
    let (tx, rx) = mpsc::channel();
    let file_name = file_name.to_owned();
    std::thread::spawn(move || {
        let done = match rfd::FileDialog::new()
            .set_file_name(&file_name)
            .add_filter("CSV", &["csv"])
            .save_file()
        {
            None => Done::Cancelled,
            Some(path) => match std::fs::write(&path, text) {
                Ok(()) => Done::Saved(path.display().to_string()),
                Err(e) => {
                    log::warn!("access list export to {}: {e}", path.display());
                    Done::Failed(aurora_i18n::tr!("ui-land-files-could-not-save-the-file").into())
                }
            },
        };
        let _ = tx.send(done);
    });
    Job(rx)
}

/// FFLOAD_ALL, then read the file as text.
pub(crate) fn open(kind: u32) -> Job {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let done = match rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .add_filter(aurora_i18n::tr!("ui-land-files-all-files"), &["*"])
            .pick_file()
        {
            None => Done::Cancelled,
            Some(path) => match std::fs::read(&path) {
                Ok(bytes) => Done::Opened(kind, String::from_utf8_lossy(&bytes).into_owned()),
                Err(e) => {
                    log::warn!("access list import from {}: {e}", path.display());
                    Done::Failed(aurora_i18n::tr!("ui-land-files-could-not-read-the-file").into())
                }
            },
        };
        let _ = tx.send(done);
    });
    Job(rx)
}
