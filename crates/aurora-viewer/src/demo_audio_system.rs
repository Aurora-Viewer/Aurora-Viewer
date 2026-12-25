//! AURORA_DEMO_AUDIO_SYSTEM=<trouble>[:<seconds>]: the PC's audio system in
//! trouble from the start of the viewer, for 20 s or that long, then itself
//! again (`aurora_audio::simulate_trouble`). `stuck`: it answers nothing, as
//! Windows' service does now and then; `no-mic`: it has no microphone;
//! `no-output`: it has no output. The frames never wait for it, and what was
//! missing is taken when it comes back (an output missing at the start stays
//! missing). With AURORA_DEMO_TALK=1 the microphone is wanted at once.

use aurora_audio::AudioTrouble;
use std::time::Duration;

const LASTING: Duration = Duration::from_secs(20);

/// Plays the trouble asked for, before the viewer first asks for its sound.
pub fn start() {
    let Ok(value) = std::env::var("AURORA_DEMO_AUDIO_SYSTEM") else {
        return;
    };
    match parse(&value) {
        Some((trouble, lasting)) => {
            log::info!("demo: audio system in trouble for {} s ({trouble:?})", lasting.as_secs());
            aurora_audio::simulate_trouble(trouble, lasting);
        }
        None => log::warn!("AURORA_DEMO_AUDIO_SYSTEM: `{value}` ignored (expected stuck, no-mic or no-output, then :<seconds>)"),
    }
}

fn parse(value: &str) -> Option<(AudioTrouble, Duration)> {
    let (name, lasting) = match value.split_once(':') {
        Some((name, seconds)) => (name, Duration::from_secs(u64::from(seconds.trim().parse::<u16>().ok()?))),
        None => (value, LASTING),
    };
    let trouble = match name.trim() {
        "stuck" => AudioTrouble::NoAnswer,
        "no-mic" => AudioTrouble::NoMicrophone,
        "no-output" => AudioTrouble::NoOutput,
        _ => return None,
    };
    Some((trouble, lasting))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_trouble_and_how_long_it_lasts() {
        assert_eq!(parse("stuck"), Some((AudioTrouble::NoAnswer, LASTING)));
        assert_eq!(parse("no-mic:45"), Some((AudioTrouble::NoMicrophone, Duration::from_secs(45))));
        assert_eq!(parse(" no-output : 5 "), Some((AudioTrouble::NoOutput, Duration::from_secs(5))));
        for bad in ["", "1", "stuck:", "stuck:-3", "stuck:long", "mic"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}
