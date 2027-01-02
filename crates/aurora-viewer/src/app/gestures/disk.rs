// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llmessage/llassetstorage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The gesture assets of the disk cache. LLAssetStorage::getAssetData (Second
//! Life viewer, indra/llmessage/llassetstorage.cpp) looks there before it
//! downloads (`findInCacheAndInvokeCallback`): an asset id never changes
//! content on its grid, and each grid has its own files here
//! (`cache::grid_store`). The files are read and written on one thread of
//! their own, so that a gesture does not wait behind the scene's decodes.
use aurora_assets::gesture::Gesture;
use crossbeam_channel::{Receiver, Sender, unbounded};
use std::path::{Path, PathBuf};
use uuid::Uuid;

enum Job {
    Read { path: PathBuf, item: Uuid, asset: Uuid },
    Write { path: PathBuf, asset: Uuid, raw: Vec<u8> },
}

/// A finished read: the item, its asset, and the gesture unless it is a miss.
type Read = (Uuid, Uuid, Option<Gesture>);

pub(super) struct Disk {
    /// The thread's queue, started at the first job; it ends with this.
    jobs: Option<Sender<Job>>,
    done: (Sender<Read>, Receiver<Read>),
}

impl Default for Disk {
    fn default() -> Self {
        Self {
            jobs: None,
            done: unbounded(),
        }
    }
}

fn path(dir: &Path, asset: &Uuid) -> PathBuf {
    crate::cache::path(dir, "gesture", asset, "gesture")
}

/// A file that is missing, damaged or not a gesture is a miss: downloaded.
fn read(path: &Path) -> Option<Gesture> {
    let raw = crate::cache::read_touch(path).ok()?;
    Gesture::decode(&raw).ok()
}

impl Disk {
    fn send(&mut self, job: Job) -> Result<(), Job> {
        if self.jobs.is_none() {
            let (tx, rx) = unbounded();
            let done = self.done.0.clone();
            let spawned = std::thread::Builder::new().name("aurora-gestures".into()).spawn(move || {
                for job in rx {
                    match job {
                        Job::Read { path, item, asset } => {
                            let gesture = crate::scene::jobs::caught(|| read(&path)).flatten();
                            let _ = done.send((item, asset, gesture));
                        }
                        Job::Write { path, asset, raw } => {
                            // the first gesture kept on a grid with a store of its own
                            if let Some(folder) = path.parent() {
                                let _ = std::fs::create_dir_all(folder);
                            }
                            if let Err(e) = crate::cache::write(&path, &raw) {
                                log::debug!("gesture asset {asset} not kept: {e}");
                            }
                        }
                    }
                }
            });
            match spawned {
                Ok(_) => self.jobs = Some(tx),
                Err(e) => {
                    log::warn!("gesture cache thread: {e}");
                    return Err(job);
                }
            }
        }
        match &self.jobs {
            Some(jobs) => jobs.send(job).map_err(|e| e.0),
            None => Err(job),
        }
    }

    /// Its answer comes through [`Self::finished`], a miss without a thread.
    pub fn read(&mut self, dir: &Path, item: Uuid, asset: Uuid) {
        if self
            .send(Job::Read {
                path: path(dir, &asset),
                item,
                asset,
            })
            .is_err()
        {
            let _ = self.done.0.send((item, asset, None));
        }
    }

    pub fn write(&mut self, dir: &Path, asset: Uuid, raw: Vec<u8>) {
        if !asset.is_nil() && !raw.is_empty() {
            let _ = self.send(Job::Write {
                path: path(dir, &asset),
                asset,
                raw,
            });
        }
    }

    pub fn finished(&self) -> Vec<Read> {
        self.done.1.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #3683: a gesture downloaded once is read from the disk afterwards, by
    /// a new session too; a missing or damaged file is a miss. The store of
    /// another grid starts without the gestures' folder.
    #[test]
    fn a_kept_gesture_is_read_back_and_a_damaged_one_is_a_miss() {
        let dir = std::env::temp_dir().join(format!("aurora-gesture-test-{}", Uuid::new_v4()));
        let (item, kept, damaged, missing) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4));
        let gesture = Gesture {
            trigger: "/wave".into(),
            ..Default::default()
        };
        let mut disk = Disk::default();
        disk.write(&dir, kept, gesture.encode().expect("gesture"));
        disk.write(&dir, damaged, b"not a gesture".to_vec());
        for asset in [kept, damaged, missing] {
            disk.read(&dir, item, asset);
        }
        let next = || {
            disk.done
                .1
                .recv_timeout(std::time::Duration::from_secs(20))
                .expect("an answer for every read")
        };
        assert_eq!(next(), (item, kept, Some(gesture.clone())));
        assert_eq!(next(), (item, damaged, None));
        assert_eq!(next(), (item, missing, None));
        assert_eq!(read(&path(&dir, &kept)), Some(gesture));
        drop(disk);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
