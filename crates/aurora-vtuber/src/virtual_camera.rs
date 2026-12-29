//! The avatar's picture as a webcam: OBS Studio's own virtual camera, fed by
//! us in place of OBS. Any program that lists webcams (OBS, Discord, a
//! browser) then finds the avatar in "OBS Virtual Camera", with nothing to
//! install beside OBS.
//!
//! On Windows that camera is a DirectShow filter, installed with OBS, that
//! reads its pictures from a named block of shared memory. The block's name
//! and layout are those of OBS Studio's shared-memory-queue.c
//! (shared/obs-shared-memory-queue; its video_queue_create and
//! video_queue_write; GPL 2.0 or later, NOTICE.md), written again in Rust:
//! a header, then three NV12 pictures used in turn, each after its time.
//! One program writes at a time: while OBS's "Start Virtual Camera" is on,
//! the block is its own, and `open` says so.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

/// A picture to send: RGBA, rows from the top, no padding.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Why the camera cannot be fed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// This system has no such camera (OBS Studio is not installed, or not
    /// Windows).
    NotInstalled,
    /// Another program feeds it: OBS's own "Start Virtual Camera", mostly.
    InUse,
    Failed(String),
}

/// Pictures a second the camera announces.
pub const RATE: u32 = 30;

/// How long the last picture stands before it is sent again: a program
/// reading the camera lets it go after ten readings of the same picture.
const REPEAT: Duration = Duration::from_millis(100);

/// The camera being fed, until dropped.
pub struct VirtualCamera {
    pictures: mpsc::SyncSender<Picture>,
}

impl VirtualCamera {
    /// Takes the camera over, at `width` x `height` (both even).
    pub fn open(width: u32, height: u32) -> Result<Self, Error> {
        if !installed() {
            return Err(Error::NotInstalled);
        }
        Self::feed(platform::Queue::create(platform::NAME, width, height, RATE)?)
    }

    fn feed(mut queue: platform::Queue) -> Result<Self, Error> {
        // one waiting: a picture more is dropped, never queued late
        let (pictures, asked) = mpsc::sync_channel::<Picture>(1);
        std::thread::Builder::new()
            .name("vtuber camera out".into())
            .spawn(move || {
                let started = Instant::now();
                let (width, height) = queue.size();
                let mut nv12 = Vec::new();
                loop {
                    match asked.recv_timeout(REPEAT) {
                        Ok(picture) => {
                            if !to_nv12(&picture, width, height, &mut nv12) {
                                continue;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) if nv12.is_empty() => continue,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    queue.write(&nv12, started.elapsed());
                }
            })
            .map_err(|e| Error::Failed(e.to_string()))?;
        Ok(Self { pictures })
    }

    /// Never waits: a picture is dropped while the one before is written.
    pub fn send(&self, picture: Picture) {
        let _ = self.pictures.try_send(picture);
    }
}

/// OBS Studio's virtual camera is on this system.
pub fn installed() -> bool {
    platform::installed()
}

/// `picture` as NV12 (BT.709, video range, what OBS sends itself) at
/// `width` x `height`: one of another size is stretched, nearest pixel (the
/// video memory may have refused the size asked). False, and `out` left as
/// it was, for a picture shorter than its size says.
fn to_nv12(picture: &Picture, width: u32, height: u32, out: &mut Vec<u8>) -> bool {
    let (sw, sh) = (picture.width as usize, picture.height as usize);
    let (w, h) = (width as usize, height as usize);
    if sw == 0 || sh == 0 || picture.rgba.len() < sw * sh * 4 {
        return false;
    }
    out.resize(w * h * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(w * h);
    let columns: Vec<usize> = (0..w).map(|x| x * sw / w * 4).collect();
    let row = |y: usize| {
        let at = y * sh / h * sw * 4;
        &picture.rgba[at..at + sw * 4]
    };
    for (y, line) in luma.chunks_exact_mut(w).enumerate() {
        let source = row(y);
        for (value, &x) in line.iter_mut().zip(&columns) {
            let (r, g, b) = (i32::from(source[x]), i32::from(source[x + 1]), i32::from(source[x + 2]));
            *value = (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16) as u8;
        }
    }
    for (y, line) in chroma.chunks_exact_mut(w).enumerate() {
        let rows = [row(y * 2), row(y * 2 + 1)];
        for (pair, xs) in line.as_chunks_mut::<2>().0.iter_mut().zip(columns.as_chunks::<2>().0) {
            let sum = |c: usize| -> i32 { rows.iter().flat_map(|r| xs.iter().map(|&x| i32::from(r[x + c]))).sum() };
            let (r, g, b) = (sum(0), sum(1), sum(2));
            // (sums of four pixels: two more bits)
            pair[0] = (((-26 * r - 86 * g + 112 * b + 512) >> 10) + 128) as u8;
            pair[1] = (((112 * r - 102 * g - 10 * b + 512) >> 10) + 128) as u8;
        }
    }
    true
}

#[cfg(windows)]
mod platform {
    use super::Error;
    use std::{
        sync::atomic::{AtomicU32, Ordering},
        time::Duration,
    };
    use windows::{
        Win32::{
            Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, INVALID_HANDLE_VALUE},
            System::{
                Memory::{
                    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
                },
                Registry::{HKEY_CLASSES_ROOT, RRF_RT_REG_SZ, RegGetValueW},
            },
        },
        core::{HSTRING, w},
    };

    pub const NAME: &str = "OBSVirtualCamVideo";

    /// `queue_state`.
    const STARTING: u32 = 1;
    const READY: u32 = 2;
    const STOPPING: u32 = 3;

    /// `struct queue_header`.
    #[repr(C)]
    struct Header {
        write: AtomicU32,
        read: AtomicU32,
        state: AtomicU32,
        offsets: [u32; 3],
        kind: u32,
        width: u32,
        height: u32,
        /// Between two pictures, in 100 ns.
        interval: u64,
        reserved: [u32; 8],
    }

    /// Before each picture: its time, and padding.
    const PICTURE_HEADER: usize = 32;

    pub struct Queue {
        mapping: HANDLE,
        view: MEMORY_MAPPED_VIEW_ADDRESS,
        width: u32,
        height: u32,
        offsets: [u32; 3],
    }

    // SAFETY: a mapping's handle and its view belong to the process, not to
    // the thread that made them, and the queue is their only user.
    unsafe impl Send for Queue {}

    impl Queue {
        pub fn create(name: &str, width: u32, height: u32, rate: u32) -> Result<Self, Error> {
            if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) || width.max(height) > 4096 {
                return Err(Error::Failed(format!("{width}x{height}")));
            }
            let picture = PICTURE_HEADER + (width * height * 3 / 2) as usize;
            let first = size_of::<Header>().next_multiple_of(32);
            let step = picture.next_multiple_of(32);
            let offsets = [0, 1, 2].map(|i| (first + i * step) as u32);
            let failed = |e: windows::core::Error| Error::Failed(e.to_string());
            // SAFETY: a new mapping backed by the page file; the name is a
            // live, NUL-ended string, and the handle is closed below or by
            // `Drop`.
            let mapping = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    None,
                    PAGE_READWRITE,
                    0,
                    (first + step * 3) as u32,
                    &HSTRING::from(name),
                )
            };
            // SAFETY: no call in between: this is the creation's own result.
            let taken = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            let mapping = mapping.map_err(failed)?;
            if taken {
                // SAFETY: the handle just opened, used no more.
                let _ = unsafe { CloseHandle(mapping) };
                return Err(Error::InUse);
            }
            // SAFETY: the mapping is valid, and the whole of it is mapped.
            let view = unsafe { MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, 0) };
            if view.Value.is_null() {
                let e = windows::core::Error::from_thread();
                // SAFETY: as above.
                let _ = unsafe { CloseHandle(mapping) };
                return Err(failed(e));
            }
            // SAFETY: the view is at least `first` bytes long, aligned to a
            // page, zeroed by the system, and no reader looks past the state
            // before `write` sets it to ready.
            unsafe {
                view.Value.cast::<Header>().write(Header {
                    write: AtomicU32::new(0),
                    read: AtomicU32::new(0),
                    state: AtomicU32::new(STARTING),
                    offsets,
                    kind: 0,
                    width,
                    height,
                    interval: 10_000_000 / u64::from(rate.max(1)),
                    reserved: [0; 8],
                });
            }
            Ok(Self {
                mapping,
                view,
                width,
                height,
                offsets,
            })
        }

        pub fn size(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        fn header(&self) -> &Header {
            // SAFETY: written whole by `create`, mapped until `Drop`; what
            // changes in it is atomic.
            unsafe { &*self.view.Value.cast::<Header>() }
        }

        pub fn write(&mut self, nv12: &[u8], at: Duration) {
            if nv12.len() != (self.width * self.height * 3 / 2) as usize {
                return;
            }
            let index = self.header().write.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let offset = self.offsets[(index % 3) as usize] as usize;
            // SAFETY: `create` made the mapping with room for a time and a
            // picture of this size at each offset; the readers take the
            // picture named by `read`, never this one.
            unsafe {
                let place = self.view.Value.cast::<u8>().add(offset);
                place.cast::<u64>().write(at.as_nanos() as u64);
                std::ptr::copy_nonoverlapping(nv12.as_ptr(), place.add(PICTURE_HEADER), nv12.len());
            }
            let header = self.header();
            header.read.store(index, Ordering::Release);
            header.state.store(READY, Ordering::Release);
        }
    }

    impl Drop for Queue {
        fn drop(&mut self) {
            // the readers let the block go, and show their own picture
            self.header().state.store(STOPPING, Ordering::Release);
            // SAFETY: the view and the handle of `create`, used no more.
            unsafe {
                let _ = UnmapViewOfFile(self.view);
                let _ = CloseHandle(self.mapping);
            }
        }
    }

    /// OBS's camera is registered (virtualcam-guid.h).
    pub fn installed() -> bool {
        // SAFETY: constant, NUL-ended names, and no buffer: the value's
        // presence alone is asked for.
        unsafe {
            RegGetValueW(
                HKEY_CLASSES_ROOT,
                w!("CLSID\\{A3FCE0F5-3493-419F-958A-ABA1250EC20B}\\InprocServer32"),
                None,
                RRF_RT_REG_SZ,
                None,
                None,
                None,
            ) == ERROR_SUCCESS
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The block as a reader finds it: the header where OBS's camera
        /// looks for it, and the picture named by `read`.
        #[test]
        fn a_reader_finds_the_newest_picture() {
            assert_eq!(std::mem::offset_of!(Header, interval), 40);
            assert_eq!(size_of::<Header>(), 80);
            let name = format!("AuroraVirtualCameraTest{}", std::process::id());
            let mut queue = Queue::create(&name, 4, 2, 30).expect("a queue");
            assert_eq!(Queue::create(&name, 4, 2, 30).err(), Some(Error::InUse));
            assert_eq!(queue.header().state.load(Ordering::Acquire), STARTING);
            for value in 1..=4u8 {
                queue.write(&[value; 12], Duration::from_nanos(u64::from(value)));
            }
            queue.write(&[9; 5], Duration::ZERO);
            let header = queue.header();
            assert_eq!(header.state.load(Ordering::Acquire), READY);
            let index = header.read.load(Ordering::Acquire);
            assert_eq!(index, 4, "a picture of another size is not written");
            let offset = header.offsets[(index % 3) as usize] as usize;
            // SAFETY: inside the block, written just above.
            let picture = unsafe { std::slice::from_raw_parts(queue.view.Value.cast::<u8>().add(offset), PICTURE_HEADER + 12) };
            assert_eq!(picture[..8], 4u64.to_ne_bytes());
            assert_eq!(picture[PICTURE_HEADER..], [4; 12]);
            drop(queue);
            assert!(Queue::create(&name, 4, 2, 30).is_ok(), "free again");
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::Error;
    use std::time::Duration;

    pub const NAME: &str = "";

    /// OBS's camera of these systems is not fed yet: never made.
    pub enum Queue {}

    impl Queue {
        pub fn create(_: &str, _: u32, _: u32, _: u32) -> Result<Self, Error> {
            Err(Error::NotInstalled)
        }

        pub fn size(&self) -> (u32, u32) {
            match *self {}
        }

        pub fn write(&mut self, _: &[u8], _: Duration) {
            match *self {}
        }
    }

    pub fn installed() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(width: u32, height: u32, rgb: [u8; 3]) -> Picture {
        let pixel = [rgb[0], rgb[1], rgb[2], 255];
        Picture {
            width,
            height,
            rgba: pixel.repeat((width * height) as usize),
        }
    }

    #[test]
    fn colours_become_video_range_bt709() {
        let mut out = Vec::new();
        for (rgb, yuv) in [
            ([0, 0, 0], [16, 128, 128]),
            ([255, 255, 255], [235, 128, 128]),
            ([255, 0, 0], [63, 102, 240]),
            ([0, 255, 0], [173, 42, 26]),
            ([0, 0, 255], [32, 240, 118]),
        ] {
            assert!(to_nv12(&plain(4, 2, rgb), 4, 2, &mut out));
            assert_eq!(out.len(), 12);
            let got = [out[0], out[8], out[9]];
            assert!(
                got.iter().zip(yuv).all(|(a, b)| a.abs_diff(b) <= 1),
                "{rgb:?}: {got:?}, not {yuv:?}"
            );
        }
    }

    #[test]
    fn a_picture_of_another_size_fills_the_camera_s() {
        let mut out = Vec::new();
        let mut half = plain(2, 2, [255, 255, 255]);
        // the right column black
        for y in 0..2 {
            half.rgba[(y * 2 + 1) * 4..(y * 2 + 1) * 4 + 3].fill(0);
        }
        assert!(to_nv12(&half, 4, 4, &mut out));
        assert_eq!(out[..4], [235, 235, 16, 16]);
        assert_eq!(out[12..16], [235, 235, 16, 16]);
        half.rgba.pop();
        assert!(!to_nv12(&half, 4, 4, &mut out), "a picture cut short is left out");
    }
}
