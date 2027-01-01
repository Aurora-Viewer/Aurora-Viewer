//! Reading the webcam (or a video file, for the demo and the tests) through
//! Windows' Media Foundation: the source reader converts whatever the
//! camera sends to RGB32 itself. Other systems have no capture yet.

use crate::frame::Frame;
use std::{
    path::PathBuf,
    sync::{Condvar, Mutex},
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    /// The device's symbolic link: stable while it stays plugged in.
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A webcam, by `Device::id`; empty for the first one.
    Camera(String),
    /// A video file, played in a loop at its own pace.
    File(PathBuf),
}

/// BGRX rows (Media Foundation's RGB32) to an RGB frame, top row first. A
/// negative stride is a picture stored bottom row first.
pub fn bgrx_to_frame(width: u32, height: u32, stride: i32, data: &[u8]) -> Option<Frame> {
    let (w, h) = (width as usize, height as usize);
    let mut row = stride.unsigned_abs() as usize;
    // a decoder that pads the picture to its blocks (a 700×420 video comes
    // as 704×432) says so only by the buffer's size: the row it implies. A
    // stride that counts its own padding is right as it is, rows added below
    // the picture or not
    if data.len() < row * h || (row <= w * 4 && data.len() != row * h) {
        for align in [64, 32, 16, 2] {
            let tall = h.div_ceil(align) * align;
            if data.len().is_multiple_of(tall) && (w * 4..=w * 4 + 256).contains(&(data.len() / tall)) {
                row = data.len() / tall;
                break;
            }
        }
    }
    if row < w * 4 || data.len() < row * h {
        return None;
    }
    let mut rgb = vec![0; w * h * 3];
    for (y, to) in rgb.chunks_exact_mut((w * 3).max(1)).enumerate() {
        let line = if stride < 0 { h - 1 - y } else { y };
        let from = data[line * row..line * row + w * 4].as_chunks::<4>().0;
        for (to, px) in to.as_chunks_mut::<3>().0.iter_mut().zip(from) {
            *to = [px[2], px[1], px[0]];
        }
    }
    Frame::new(width, height, rgb)
}

/// How far a camera's format is from the best one: 60 pictures a second,
/// then 30, at 480 to 1080 lines; at the same rate the nearest to 1280×720,
/// enough for the trackers and light to convert. H.264 last, as its decoder
/// holds pictures back.
#[cfg_attr(not(windows), allow(dead_code))]
fn format_cost(width: u32, height: u32, fps: u32, h264: bool) -> u32 {
    let slow = match fps {
        50.. => 0,
        29..50 => 1,
        24..29 => 2,
        15..24 => 3,
        _ => 4,
    };
    let out_of_range = u32::from(!(480..=1080).contains(&height)) * 5;
    let away = height.abs_diff(720).min(4000) * 4 + width.abs_diff(1280).min(4000);
    (out_of_range + slow) * 1_000_000 + away * 2 + u32::from(h264)
}

/// The one webcam open at a time: the last one closes, its own settings put
/// back, before the next one reads them. How many are open: a driver slow to
/// let go can still hold one when the next opens.
static OPEN: (Mutex<u32>, Condvar) = (Mutex::new(0), Condvar::new());

/// Waits for the webcam to be closed, `longest` at most.
pub fn wait_closed(longest: Duration) -> bool {
    let open = OPEN.0.lock().unwrap_or_else(|e| e.into_inner());
    *OPEN
        .1
        .wait_timeout_while(open, longest, |open| *open > 0)
        .unwrap_or_else(|e| e.into_inner())
        .0
        == 0
}

/// Holds `OPEN` while a webcam is read.
#[cfg_attr(not(windows), allow(dead_code))]
struct Turn;

#[cfg_attr(not(windows), allow(dead_code))]
impl Turn {
    fn take() -> Self {
        // a driver that never lets go does not hold the next webcam back
        wait_closed(Duration::from_secs(2));
        *OPEN.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Self
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *OPEN.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        OPEN.1.notify_all();
    }
}

#[cfg(windows)]
pub use self::windows_capture::{Reader, devices};

#[cfg(not(windows))]
pub fn devices() -> Result<Vec<Device>, String> {
    Ok(Vec::new())
}

#[cfg(not(windows))]
pub struct Reader;

#[cfg(not(windows))]
impl Reader {
    pub fn open(_source: &Source) -> Result<Self, String> {
        Err("webcam capture is only built on Windows for now".into())
    }
    pub fn read(&mut self) -> Result<Option<(Frame, Duration)>, String> {
        Ok(None)
    }
    pub fn size(&self) -> (u32, u32) {
        (0, 0)
    }
    pub fn set_full_speed(&mut self, _on: bool) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(windows)]
mod windows_capture {
    use super::{Device, Source, Turn, bgrx_to_frame, format_cost};
    use crate::frame::Frame;
    use std::time::Duration;
    use windows::{
        Win32::{
            Media::{KernelStreaming::*, MediaFoundation::*},
            System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree},
        },
        core::{GUID, HSTRING, Interface, PWSTR},
    };

    const FIRST_VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    fn start() -> Result<(), String> {
        // SAFETY: COM and Media Foundation are started once per thread that
        // uses them; a second start on the same thread only counts up.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| format!("Media Foundation: {e}"))
        }
    }

    fn video_attributes() -> windows::core::Result<IMFAttributes> {
        let mut attributes = None;
        // SAFETY: the out pointer is a local Option the call fills.
        unsafe {
            MFCreateAttributes(&mut attributes, 2)?;
            let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
            attributes.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
            Ok(attributes)
        }
    }

    fn string(activate: &IMFActivate, key: &GUID) -> Option<String> {
        let mut text = PWSTR::null();
        let mut length = 0;
        // SAFETY: Media Foundation allocates the string; it is freed below
        // with CoTaskMemFree, as GetAllocatedString requires.
        unsafe {
            activate.GetAllocatedString(key, &mut text, &mut length).ok()?;
            let value = text.to_string().ok();
            CoTaskMemFree(Some(text.0 as *const _));
            value
        }
    }

    /// The webcams plugged in, by name.
    pub fn devices() -> Result<Vec<Device>, String> {
        start()?;
        let attributes = video_attributes().map_err(|e| e.to_string())?;
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        // SAFETY: MFEnumDeviceSources hands over an array of `count`
        // activation objects; each is taken out (and released when dropped),
        // then the array itself is freed with CoTaskMemFree.
        unsafe {
            MFEnumDeviceSources(&attributes, &mut list, &mut count).map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for i in 0..count as usize {
                if let Some(activate) = (*list.add(i)).take() {
                    let name = string(&activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_default();
                    let id = string(&activate, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK).unwrap_or_default();
                    out.push(Device { name, id });
                }
            }
            if !list.is_null() {
                CoTaskMemFree(Some(list as *const _));
            }
            Ok(out)
        }
    }

    pub struct Reader {
        reader: IMFSourceReader,
        width: u32,
        height: u32,
        stride: i32,
        source: Source,
        /// The webcam's own controls; None for a file.
        controls: Option<IKsControl>,
        /// Its exposure priority as it was before `set_full_speed`.
        priority: Option<i32>,
        /// (last: the next webcam opens once the rest is let go)
        _turn: Option<Turn>,
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            if let Err(e) = self.set_full_speed(false) {
                log::warn!("vtuber: the webcam's exposure was not put back: {e}");
            }
        }
    }

    impl Reader {
        pub fn open(source: &Source) -> Result<Self, String> {
            start()?;
            // SAFETY: plain Media Foundation calls on interfaces this
            // function owns; every out pointer is a local.
            unsafe {
                let mut attributes = None;
                MFCreateAttributes(&mut attributes, 1).map_err(|e| e.to_string())?;
                let attributes = attributes.ok_or("no attributes")?;
                // the reader's own converter turns any camera format to RGB32
                attributes
                    .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                    .map_err(|e| e.to_string())?;
                let mut formats = Vec::new();
                let mut controls = None;
                let turn = matches!(source, Source::Camera(_)).then(Turn::take);
                let reader = match source {
                    Source::Camera(id) => {
                        let link = if id.is_empty() {
                            devices()?.into_iter().next().ok_or("no webcam found")?.id
                        } else {
                            id.clone()
                        };
                        let device = video_attributes().map_err(|e| e.to_string())?;
                        device
                            .SetString(
                                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                                &HSTRING::from(link.as_str()),
                            )
                            .map_err(|e| e.to_string())?;
                        let media = MFCreateDeviceSource(&device).map_err(|e| format!("the webcam would not open: {e}"))?;
                        let reader = MFCreateSourceReaderFromMediaSource(&media, &attributes).map_err(|e| e.to_string())?;
                        formats = camera_formats(&reader);
                        controls = media.cast::<IKsControl>().ok();
                        reader
                    }
                    Source::File(path) => MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attributes)
                        .map_err(|e| format!("{}: {e}", path.display()))?,
                };
                ask_for_rgb(&reader, &formats).map_err(|e| format!("no RGB from this source: {e}"))?;
                let current = reader.GetCurrentMediaType(FIRST_VIDEO).map_err(|e| e.to_string())?;
                let size = current.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|e| e.to_string())?;
                let (width, height) = ((size >> 32) as u32, size as u32);
                // RGB32 without a stride is stored top row first
                let stride = current.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(width as i32 * 4, |s| s as i32);
                // what the source itself sends
                let native = reader
                    .GetNativeMediaType(FIRST_VIDEO, MF_SOURCE_READER_CURRENT_TYPE_INDEX.0 as u32)
                    .ok();
                let fps = native.as_ref().and_then(size_and_rate).map_or(0, |(_, _, fps)| fps);
                let kind = native.as_ref().map(subtype).unwrap_or_default();
                log::info!("vtuber: capture {width}×{height} at {fps} fps ({kind}), stride {stride}");
                Ok(Self {
                    reader,
                    width,
                    height,
                    stride,
                    source: source.clone(),
                    controls,
                    priority: None,
                    _turn: turn,
                })
            }
        }

        pub fn size(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        /// On: the webcam keeps its rate in dim light, for a darker picture,
        /// where it would expose each picture for longer (its exposure
        /// priority, which many webcams have on). Off: what it had before.
        pub fn set_full_speed(&mut self, on: bool) -> Result<(), String> {
            let Some(controls) = &self.controls else {
                // a file has no such setting to miss
                return match self.source {
                    Source::Camera(_) if on => Err("this webcam has no exposure control".into()),
                    _ => Ok(()),
                };
            };
            if on == self.priority.is_some() {
                return Ok(());
            }
            if on {
                let before = exposure_priority(controls, None).map_err(|e| e.to_string())?;
                if before != 0 {
                    exposure_priority(controls, Some(0)).map_err(|e| e.to_string())?;
                }
                log::info!("vtuber: the webcam keeps its rate in dim light (exposure priority {before} to 0)");
                self.priority = Some(before);
            } else if let Some(before) = self.priority {
                if before != 0 {
                    exposure_priority(controls, Some(before)).map_err(|e| e.to_string())?;
                    log::info!("vtuber: the webcam's exposure priority is back to {before}");
                }
                // (kept until it is back: closing the webcam tries again)
                self.priority = None;
            }
            Ok(())
        }

        /// The next picture and its time in the stream; None at the end of
        /// a file (open it again to loop).
        pub fn read(&mut self) -> Result<Option<(Frame, Duration)>, String> {
            loop {
                let mut flags = 0u32;
                let mut time = 0i64;
                let mut sample = None;
                // SAFETY: a synchronous ReadSample into locals; the buffer is
                // locked only while it is copied, then unlocked.
                unsafe {
                    self.reader
                        .ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))
                        .map_err(|e| e.to_string())?;
                    if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                        return Ok(None);
                    }
                    let Some(sample) = sample else {
                        // a stream tick without a picture
                        continue;
                    };
                    let buffer = sample.ConvertToContiguousBuffer().map_err(|e| e.to_string())?;
                    let at = Duration::from_nanos(time.max(0) as u64 * 100);
                    // a picture buffer says its own row pitch: a decoder pads
                    // rows to its alignment (a 700 pixel wide video, a camera
                    // at an unusual size), which the media type's stride may
                    // not tell
                    // (the sample's own buffer: a contiguous copy has lost
                    // its picture interface)
                    let picture = sample.GetBufferByIndex(0).ok().and_then(|b| b.cast::<IMF2DBuffer>().ok());
                    if let Some(picture) = picture {
                        let mut row0 = std::ptr::null_mut();
                        let mut pitch = 0i32;
                        picture.Lock2D(&mut row0, &mut pitch).map_err(|e| e.to_string())?;
                        let (w, h) = (self.width as usize, self.height as usize);
                        let mut rgb = Vec::with_capacity(w * h * 3);
                        if pitch.unsigned_abs() as usize >= w * 4 {
                            for y in 0..h {
                                // row y of the picture, top first, whichever
                                // way memory holds them
                                let line = std::slice::from_raw_parts(row0.offset(y as isize * pitch as isize), w * 4);
                                for px in line.as_chunks::<4>().0 {
                                    rgb.extend_from_slice(&[px[2], px[1], px[0]]);
                                }
                            }
                        }
                        let _ = picture.Unlock2D();
                        if let Some(frame) = Frame::new(self.width, self.height, rgb) {
                            return Ok(Some((frame, at)));
                        }
                    }
                    let mut data = std::ptr::null_mut();
                    let mut length = 0u32;
                    buffer.Lock(&mut data, None, Some(&mut length)).map_err(|e| e.to_string())?;
                    let bytes = std::slice::from_raw_parts(data, length as usize);
                    let frame = bgrx_to_frame(self.width, self.height, self.stride, bytes);
                    let _ = buffer.Unlock();
                    return frame
                        .map(|f| Some((f, at)))
                        .ok_or_else(|| format!("a {} byte picture for {}×{}", length, self.width, self.height));
                }
            }
        }

        pub fn source(&self) -> &Source {
            &self.source
        }
    }

    /// Reads the webcam's exposure priority (1: it may slow down to expose
    /// for longer, 0: never), or sets it.
    fn exposure_priority(controls: &IKsControl, set: Option<i32>) -> windows::core::Result<i32> {
        let mut data = KSPROPERTY_CAMERACONTROL_S {
            Property: KSIDENTIFIER {
                Anonymous: KSIDENTIFIER_0 {
                    Anonymous: KSIDENTIFIER_0_0 {
                        Set: PROPSETID_VIDCAP_CAMERACONTROL,
                        Id: KSPROPERTY_CAMERACONTROL_AUTO_EXPOSURE_PRIORITY.0 as u32,
                        Flags: if set.is_some() { KSPROPERTY_TYPE_SET } else { KSPROPERTY_TYPE_GET },
                    },
                },
            },
            Value: set.unwrap_or_default(),
            Flags: KSPROPERTY_CAMERACONTROL_FLAGS_MANUAL as u32,
            Capabilities: 0,
        };
        let size = std::mem::size_of_val(&data) as u32;
        let request = data;
        let mut returned = 0;
        // SAFETY: the request and its answer are two locals of the size
        // given, in the layout this property set asks for.
        unsafe {
            controls.KsProperty(&request.Property, size, (&raw mut data).cast(), size, &mut returned)?;
        }
        Ok(data.Value)
    }

    /// A format's size and rate, 30 pictures a second when it names none.
    fn size_and_rate(kind: &IMFMediaType) -> Option<(u32, u32, u32)> {
        // SAFETY: attribute reads on a format the caller holds.
        let (size, rate) = unsafe { (kind.GetUINT64(&MF_MT_FRAME_SIZE), kind.GetUINT64(&MF_MT_FRAME_RATE)) };
        let size = size.ok()?;
        let fps = rate.map_or(30.0, |r| (r >> 32) as f64 / (r & 0xffff_ffff).max(1) as f64);
        Some(((size >> 32) as u32, size as u32, fps.round() as u32))
    }

    /// "MJPG", "YUY2"...: the four letters a video subtype starts with.
    fn subtype(kind: &IMFMediaType) -> String {
        // SAFETY: an attribute read on a format the caller holds.
        let guid = unsafe { kind.GetGUID(&MF_MT_SUBTYPE) }.unwrap_or_default();
        guid.data1
            .to_le_bytes()
            .iter()
            .map(|&b| char::from(b))
            .filter(char::is_ascii_graphic)
            .collect()
    }

    /// The camera's native formats, the best first (`format_cost`).
    fn camera_formats(reader: &IMFSourceReader) -> Vec<IMFMediaType> {
        let mut formats = Vec::new();
        for i in 0.. {
            // SAFETY: reading the camera's own list of formats.
            let Ok(kind) = (unsafe { reader.GetNativeMediaType(FIRST_VIDEO, i) }) else {
                break;
            };
            if let Some((w, h, fps)) = size_and_rate(&kind) {
                formats.push((format_cost(w, h, fps, subtype(&kind) == "H264"), kind));
            }
        }
        formats.sort_by_key(|(cost, _)| *cost);
        formats.into_iter().map(|(_, kind)| kind).collect()
    }

    /// RGB32 from the reader. For a camera, from the best format that
    /// converts, its size and rate named: left out, the reader may go back
    /// to a slower format of the camera.
    fn ask_for_rgb(reader: &IMFSourceReader, formats: &[IMFMediaType]) -> windows::core::Result<()> {
        // SAFETY: Media Foundation calls on interfaces the caller holds.
        unsafe {
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            for kind in formats {
                let exact = MFCreateMediaType()?;
                wanted.CopyAllItems(&exact)?;
                for key in [&MF_MT_FRAME_SIZE, &MF_MT_FRAME_RATE] {
                    if let Ok(value) = kind.GetUINT64(key) {
                        exact.SetUINT64(key, value)?;
                    }
                }
                if reader.SetCurrentMediaType(FIRST_VIDEO, None, kind).is_ok()
                    && reader.SetCurrentMediaType(FIRST_VIDEO, None, &exact).is_ok()
                {
                    return Ok(());
                }
            }
            reader.SetCurrentMediaType(FIRST_VIDEO, None, &wanted)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgrx_rows_become_rgb_and_bottom_up_pictures_are_turned_upright() {
        let data = [1, 2, 3, 0, 4, 5, 6, 0];
        let top = bgrx_to_frame(1, 2, 4, &data).expect("frame");
        assert_eq!(top.rgb, vec![3, 2, 1, 6, 5, 4]);
        let bottom = bgrx_to_frame(1, 2, -4, &data).expect("frame");
        assert_eq!(bottom.rgb, vec![6, 5, 4, 3, 2, 1]);
        assert!(bgrx_to_frame(2, 2, 4, &data).is_none());
        // 3 pixels wide padded to 4, 2 rows padded to 16: rows read at 16 bytes
        let mut padded = vec![0u8; 16 * 16];
        padded[16..20].copy_from_slice(&[9, 8, 7, 0]);
        let frame = bgrx_to_frame(3, 2, 12, &padded).expect("padded frame");
        assert_eq!(&frame.rgb[9..12], &[7, 8, 9]);
        // the padding in the stride, and rows added below: the stride is kept
        let (stride, w, h) = (3072, 720, 360);
        let mut padded = vec![0u8; stride * 368];
        padded[stride..stride + 4].copy_from_slice(&[9, 8, 7, 0]);
        let frame = bgrx_to_frame(w, h, stride as i32, &padded).expect("padded frame");
        assert_eq!(&frame.rgb[w as usize * 3..w as usize * 3 + 3], &[7, 8, 9]);
    }

    #[test]
    fn the_smoothest_camera_format_near_720_lines_is_chosen() {
        let best = |formats: &[(u32, u32, u32, bool)]| {
            *formats
                .iter()
                .min_by_key(|&&(w, h, fps, h264)| format_cost(w, h, fps, h264))
                .expect("formats")
        };
        // a Logitech C920: raw pictures are slow above 640×480
        let c920 = [
            (640, 480, 30, false),
            (960, 720, 15, false),
            (1280, 720, 10, false),
            (1920, 1080, 5, false),
            (1280, 720, 30, true),
            (960, 720, 30, false),
            (1280, 720, 30, false),
            (1920, 1080, 30, false),
        ];
        assert_eq!(best(&c920), (1280, 720, 30, false));
        // 60 where the camera has it, at a size the trackers can use
        let sixty = (1920, 1080, 60, false);
        assert_eq!(best(&[(1280, 720, 30, false), sixty]), sixty);
        let hd = (1280, 720, 30, false);
        assert_eq!(best(&[(320, 240, 60, false), hd]), hd);
        assert_eq!(best(&[(3840, 2160, 60, false), hd]), hd);
    }

    #[test]
    fn the_next_webcam_waits_for_the_last_one_to_close() {
        let turn = Turn::take();
        assert!(!wait_closed(Duration::from_millis(5)));
        let closing = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            drop(turn);
        });
        let next = Turn::take();
        closing.join().expect("closed");
        // one slow to close, past the wait, does not hide the one after it
        *OPEN.0.lock().expect("lock") += 1;
        let after = Turn;
        drop(next);
        assert!(!wait_closed(Duration::ZERO));
        drop(after);
        assert!(wait_closed(Duration::ZERO));
    }
}
