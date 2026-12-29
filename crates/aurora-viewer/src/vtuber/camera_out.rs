//! The avatar's picture sent as a webcam (`aurora_vtuber::virtual_camera`):
//! the studio's own shot drawn by the second camera's renderer
//! (`aurora_render::second_view`), without the interface, at the size
//! chosen, whatever the window's.

use aurora_vtuber::virtual_camera::{self, Error, Picture, RATE, VirtualCamera};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// The picture's size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    Hd,
    #[default]
    FullHd,
}

impl Size {
    pub const ALL: [Self; 2] = [Self::Hd, Self::FullHd];

    pub fn pixels(self) -> [u32; 2] {
        match self {
            Self::Hd => [1280, 720],
            Self::FullHd => [1920, 1080],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hd => "720p",
            Self::FullHd => "1080p",
        }
    }
}

/// What the window says of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    Starting,
    On,
    /// Another program feeds the camera: tried again until it lets go.
    InUse,
    Failed(String),
}

/// Between two tries at a camera another program feeds.
const RETRY: Duration = Duration::from_millis(500);
/// The programs that read the camera let go of it a moment after we do: a
/// refusal shorter than this is not another program's.
const LETTING_GO: Duration = Duration::from_secs(2);
/// How long whether the camera exists is taken as known.
const LOOK: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct CameraOut {
    /// Asked for by the user: never on by itself, never saved.
    wanted: bool,
    camera: Option<(VirtualCamera, Size)>,
    tried: Option<Instant>,
    refused_since: Option<Instant>,
    failed: Option<String>,
    /// When the last picture was asked for.
    asked: Option<Instant>,
    installed: Option<(Instant, bool)>,
}

impl CameraOut {
    pub fn start(&mut self) {
        self.stop();
        self.wanted = true;
    }

    pub fn stop(&mut self) {
        if self.camera.take().is_some() {
            log::info!("vtuber: camera for OBS stopped");
        }
        self.wanted = false;
        self.tried = None;
        self.refused_since = None;
        self.failed = None;
        self.asked = None;
    }

    pub fn wanted(&self) -> bool {
        self.wanted
    }

    /// The camera is there to be fed (OBS is installed).
    pub fn installed(&mut self, now: Instant) -> bool {
        match self.installed {
            Some((at, there)) if now.duration_since(at) < LOOK => there,
            _ => {
                let there = virtual_camera::installed();
                self.installed = Some((now, there));
                there
            }
        }
    }

    pub fn state(&self, now: Instant) -> State {
        if let Some(e) = &self.failed {
            State::Failed(e.clone())
        } else if !self.wanted {
            State::Off
        } else if self.camera.is_some() {
            State::On
        } else if self.refused_since.is_some_and(|at| now.duration_since(at) >= LETTING_GO) {
            State::InUse
        } else {
            State::Starting
        }
    }

    /// Once a frame: takes the camera over when it can, at `size`. The
    /// picture to draw, and whether this one is to be read back.
    pub fn frame(&mut self, size: Size, now: Instant) -> Option<([u32; 2], bool)> {
        if !self.wanted {
            return None;
        }
        if self.camera.as_ref().is_some_and(|(_, open)| *open != size) {
            // the programs reading it follow the new size
            self.camera = None;
            self.tried = None;
        }
        if self.camera.is_none() && self.tried.is_none_or(|at| now.duration_since(at) >= RETRY) {
            self.tried = Some(now);
            let [width, height] = size.pixels();
            self.opened(VirtualCamera::open(width, height).map(|c| (c, size)), now);
        }
        self.camera.as_ref()?;
        Some((size.pixels(), self.due(now)))
    }

    fn opened(&mut self, result: Result<(VirtualCamera, Size), Error>, now: Instant) {
        match result {
            Ok(camera) => {
                log::info!("vtuber: camera for OBS started ({})", camera.1.label());
                self.camera = Some(camera);
                self.refused_since = None;
            }
            Err(Error::InUse) => {
                self.refused_since.get_or_insert(now);
            }
            Err(e) => {
                log::warn!("vtuber: camera for OBS: {e:?}");
                self.wanted = false;
                self.installed = None;
                if let Error::Failed(e) = e {
                    self.failed = Some(e);
                }
            }
        }
    }

    /// A picture is due: `RATE` a second, on the beat however the frames
    /// fall.
    fn due(&mut self, now: Instant) -> bool {
        let beat = Duration::from_secs(1) / RATE;
        match self.asked {
            Some(at) if now < at + beat => false,
            // (a frame a little late does not push back the ones after it)
            Some(at) if now < at + beat * 2 => {
                self.asked = Some(at + beat);
                true
            }
            _ => {
                self.asked = Some(now);
                true
            }
        }
    }

    pub fn send(&self, (width, height, rgba): (u32, u32, Vec<u8>)) {
        if let Some((camera, _)) = &self.camera {
            camera.send(Picture { width, height, rgba });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_keep_the_beat_of_the_camera() {
        for fps in [30u32, 48, 60, 144] {
            let mut out = CameraOut::default();
            let start = Instant::now();
            let asked = (0..fps * 2).filter(|i| out.due(start + Duration::from_secs(1) * *i / fps)).count();
            assert!((58..=61).contains(&asked), "{fps} fps: {asked} pictures in 2 s");
        }
    }

    #[test]
    fn a_camera_in_use_is_told_only_once_it_lasts() {
        let mut out = CameraOut::default();
        let now = Instant::now();
        assert_eq!(out.state(now), State::Off);
        out.start();
        out.opened(Err(Error::InUse), now);
        assert_eq!(out.state(now), State::Starting);
        out.opened(Err(Error::InUse), now + RETRY);
        assert_eq!(out.state(now + LETTING_GO), State::InUse);
        out.opened(Err(Error::Failed("no".into())), now);
        assert!(!out.wanted());
        assert_eq!(out.state(now), State::Failed("no".into()));
        out.stop();
        assert_eq!(out.state(now), State::Off);
    }
}
