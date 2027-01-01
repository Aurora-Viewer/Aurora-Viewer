//! The mouth from the voice: the microphone (`aurora_audio`'s capture,
//! read here only: nothing is recorded, kept or sent) through the
//! analysis of `aurora_vtuber::lipsync`.

use aurora_audio::{CAPTURE_SAMPLE_RATE, MicCapture};
pub use aurora_vtuber::lipsync::{Analysis, Mouth, VOWELS, VoiceProfile};
use std::time::{Duration, Instant};

// the analysis reads the capture's rate
const _: () = assert!(CAPTURE_SAMPLE_RATE == aurora_vtuber::lipsync::SAMPLE_RATE);
pub struct Voice {
    mic: MicCapture,
    opened: Instant,
    pub analysis: Analysis,
    buffer: Vec<f32>,
}

impl Voice {
    /// The voice settings' microphone (empty: the system's). Returns at once:
    /// the capture opens the device on its own thread, and looks for it again
    /// while there is none.
    pub fn open(device: &str) -> Self {
        log::info!("vtuber: listening to the microphone for the mouth");
        Self::listen_to(MicCapture::open((!device.is_empty()).then(|| device.to_owned())))
    }

    pub(super) fn listen_to(mic: MicCapture) -> Self {
        Self {
            mic,
            opened: Instant::now(),
            analysis: Analysis::default(),
            buffer: vec![0.0; CAPTURE_SAMPLE_RATE as usize / 5],
        }
    }

    /// The device is open and has sent sound.
    pub fn listening(&self) -> bool {
        self.mic.device_name().is_some() && self.mic.samples_captured() > 0
    }

    /// No sound yet, past the moment a device takes to open.
    pub fn missing(&self) -> bool {
        !self.listening() && self.opened.elapsed() > Duration::from_secs(3)
    }

    /// What arrived since the last frame, analysed.
    pub fn update(&mut self) -> Mouth {
        self.mic.report_unanswered();
        loop {
            let n = self.mic.read(&mut self.buffer);
            if n == 0 {
                break;
            }
            self.analysis.push(&self.buffer[..n]);
        }
        self.analysis.mouth
    }
}

/// The voice's mouth into the face's expressions: the larger of each
/// shape, so the camera still shows a smile or a pout.
pub fn apply(shapes: &mut [f32; 52], mouth: Mouth) {
    let mut set = |name: &str, v: f32| {
        if let Some(i) = aurora_vtuber::blendshape(name) {
            shapes[i] = shapes[i].max(v.clamp(0.0, 1.0));
        }
    };
    set("jawOpen", mouth.jaw);
    set("mouthStretchLeft", mouth.wide * 0.8);
    set("mouthStretchRight", mouth.wide * 0.8);
    set("mouthFunnel", mouth.round * 0.7);
    set("mouthPucker", mouth.round * 0.6);
    // the lips meet softly: no press, which squeezed them shut
    set("mouthClose", mouth.close * 0.7);
}
