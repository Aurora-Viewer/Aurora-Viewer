//! Private snapshots for one Object Export. Workers keep small selections in
//! memory and spill the rest to a single temporary file. The writer and late
//! sculpt decodes never need to look up an asset or a cache path again.

use crate::cache::Reservation;
use aurora_assets::sealed::{Key, sealed_len};
use parking_lot::Mutex;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

type Spill = Arc<Mutex<SpillFile>>;
const DISK_LIMIT: u64 = 2 << 30;

#[derive(Default)]
struct SpillFile {
    handle: Option<File>,
    read_only: bool,
}

pub(crate) struct Storage {
    used: Arc<AtomicU64>,
    memory_limit: u64,
    file: Spill,
    disk_limit: u64,
}

impl Default for Storage {
    fn default() -> Self {
        Self::with_limits(128 << 20, DISK_LIMIT)
    }
}

pub(crate) struct Stored(Backing);

enum Backing {
    Memory { bytes: Arc<Vec<u8>>, _charge: Reservation },
    Disk { file: Spill, key: Key, offset: u64, length: usize },
}

impl Storage {
    #[cfg(test)]
    pub(crate) fn disk_only() -> Self {
        Self::with_limits(0, DISK_LIMIT)
    }

    #[cfg(test)]
    pub(super) fn truncate_spill(&self) {
        self.file.lock().handle.as_ref().unwrap().set_len(0).unwrap();
    }

    fn with_limits(memory_limit: u64, disk_limit: u64) -> Self {
        Self {
            used: Arc::default(),
            memory_limit,
            file: Arc::default(),
            disk_limit,
        }
    }

    /// Worker only. Count the allocation held through the last copy of
    /// the permit, including spare capacity in a resident texture's buffer.
    pub(crate) fn store(&self, bytes: Arc<Vec<u8>>) -> io::Result<Arc<Stored>> {
        if let Some(charge) = Reservation::claim(&self.used, bytes.capacity(), self.memory_limit) {
            return Ok(Arc::new(Stored(Backing::Memory { bytes, _charge: charge })));
        }

        // A separate key per record also rejects a swap between two intact
        // records in the same file. Only the snapshot carries its key.
        let key = Key::random().ok_or_else(|| io::Error::other("no random source for object export"))?;
        let length = sealed_len(bytes.len() as u64);
        let offset = self.append(length, |file| key.seal_to(&bytes, file), File::set_len)?;
        Ok(Arc::new(Stored(Backing::Disk {
            file: self.file.clone(),
            key,
            offset,
            length: length as usize,
        })))
    }

    fn append(
        &self,
        length: u64,
        write: impl FnOnce(&mut File) -> io::Result<()>,
        truncate: impl FnOnce(&File, u64) -> io::Result<()>,
    ) -> io::Result<u64> {
        let mut spill = self.file.lock();
        if spill.read_only {
            return Err(io::Error::other("object export temporary storage is read-only"));
        }
        let file = match spill.handle.as_mut() {
            Some(file) => file,
            None => spill.handle.insert(temporary()?),
        };
        let offset = file.seek(SeekFrom::End(0))?;
        if offset.checked_add(length).is_none_or(|end| end > self.disk_limit) {
            return Err(io::Error::other("object export temporary storage limit reached"));
        }
        if let Err(error) = write(file) {
            // A partial record must not consume the next writer's budget.
            // If rollback fails, earlier ranges are still safe to read.
            if let Err(rollback) = truncate(file, offset) {
                spill.read_only = true;
                log::warn!("object export: could not discard a partial temporary record: {rollback}");
            }
            return Err(error);
        }
        Ok(offset)
    }
}

impl Stored {
    pub(crate) fn on_disk(&self) -> bool {
        matches!(self.0, Backing::Disk { .. })
    }

    /// Only the bounded export workers may retain a read.
    pub(crate) fn read(&self) -> io::Result<Arc<Vec<u8>>> {
        match &self.0 {
            Backing::Memory { bytes, .. } => Ok(bytes.clone()),
            Backing::Disk { file, key, offset, length } => {
                let mut slot = file.lock();
                let file = slot.handle.as_mut().expect("a stored range keeps the file open");
                let mut record = vec![0; *length];
                file.seek(SeekFrom::Start(*offset))?;
                file.read_exact(&mut record)?;
                drop(slot);
                key.open(record).map(Arc::new)
            }
        }
    }
}

fn temporary() -> io::Result<File> {
    let path = std::env::temp_dir().join(format!("aurora-object-export-{}.tmp", uuid::Uuid::new_v4()));
    let mut options = File::options();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
        // No other handle can open this name. The OS removes it on close,
        // even if the viewer stops unexpectedly.
        options.share_mode(0).custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
    }
    let file = options.open(&path)?;
    #[cfg(not(windows))]
    std::fs::remove_file(path)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::Ordering;

    #[test]
    fn memory_follows_the_last_permit_and_counts_spare_capacity() {
        let mut data = Vec::with_capacity(32);
        data.push(7);
        let bytes = Arc::new(data);
        let limit = bytes.capacity() as u64;
        let storage = Storage::with_limits(limit, 0);
        let first = storage.store(bytes.clone()).unwrap();
        assert!(Arc::ptr_eq(&bytes, &first.read().unwrap()));
        assert!(storage.file.lock().handle.is_none());
        let writer = first.clone();
        drop(first);
        assert_eq!(storage.used.load(Ordering::Relaxed), limit);
        drop(writer);
        assert_eq!(storage.used.load(Ordering::Relaxed), 0);
        assert!(storage.store(bytes).is_ok());
    }

    #[test]
    fn spill_includes_tags_in_the_limit_and_outlives_verification() {
        let n = 70_000;
        let storage = Storage::with_limits(0, 2 * sealed_len(n as u64));
        let file = Arc::downgrade(&storage.file);
        let first = storage.store(Arc::new(vec![1; n])).unwrap();
        let second = storage.store(Arc::new(vec![2; n])).unwrap();
        assert!(storage.store(Arc::new(vec![3])).is_err());
        drop(storage);
        assert_eq!(*second.read().unwrap(), vec![2; n]);
        assert_eq!(*first.read().unwrap(), vec![1; n]);
        drop((first, second));
        assert!(file.upgrade().is_none());
    }

    // Let seal_to exhaust a short writer partway through its first chunk.
    // Leave that exact prefix in the real file before returning the error.
    fn short_write(file: &mut File) -> io::Result<()> {
        let mut prefix = [0; aurora_assets::sealed::HEADER + 1];
        let result = Key::random().unwrap().seal_to(&[2; 3], &mut prefix.as_mut_slice());
        file.write_all(&prefix)?;
        result
    }

    #[test]
    fn a_partial_record_returns_its_entire_disk_budget() {
        let length = sealed_len(3);
        let storage = Storage::with_limits(0, 2 * length);
        let first = storage.store(Arc::new(vec![1; 3])).unwrap();
        let error = storage.append(length, short_write, File::set_len).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        let next = storage.store(Arc::new(vec![3; 3])).unwrap();
        assert_eq!(*first.read().unwrap(), [1; 3]);
        assert_eq!(*next.read().unwrap(), [3; 3]);
    }

    #[test]
    fn failed_rollback_stops_only_future_disk_writes() {
        let length = sealed_len(3);
        let storage = Storage::with_limits(1, 3 * length);
        let first = storage.store(Arc::new(vec![1; 3])).unwrap();
        let error = storage
            .append(length, short_write, |file, offset| {
                assert!(storage.file.try_lock().is_none());
                assert_eq!(offset, length);
                assert!(file.metadata()?.len() > offset);
                Err(io::ErrorKind::PermissionDenied.into())
            })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        assert!(storage.store(Arc::new(vec![3; 3])).is_err());
        let resident = storage.store(Arc::new(vec![4])).unwrap();
        assert_eq!(*resident.read().unwrap(), [4]);
        assert_eq!(*first.read().unwrap(), [1; 3]);
    }

    #[test]
    fn a_sculpt_and_an_original_share_the_same_memory_limit() {
        let storage = Storage::with_limits(3, sealed_len(3));
        let resident = storage.store(Arc::new(vec![1; 3])).unwrap();
        let spilled = storage.store(Arc::new(vec![2; 3])).unwrap();
        assert!(!resident.on_disk());
        assert!(spilled.on_disk());
        assert_eq!(*resident.read().unwrap(), [1; 3]);
        assert_eq!(*spilled.read().unwrap(), [2; 3]);
    }

    #[test]
    fn replaced_or_damaged_records_fail_closed() {
        let length = sealed_len(3);
        let storage = Storage::disk_only();
        let first = storage.store(Arc::new(vec![1; 3])).unwrap();
        let second = storage.store(Arc::new(vec![2; 3])).unwrap();
        {
            let mut slot = storage.file.lock();
            let file = slot.handle.as_mut().unwrap();
            let mut record = vec![0; length as usize];
            file.rewind().unwrap();
            file.read_exact(&mut record).unwrap();
            file.write_all(&record).unwrap();
            *record.last_mut().unwrap() ^= 1;
            file.rewind().unwrap();
            file.write_all(&record).unwrap();
        }
        assert!(second.read().is_err());
        assert!(first.read().is_err());
    }
}
