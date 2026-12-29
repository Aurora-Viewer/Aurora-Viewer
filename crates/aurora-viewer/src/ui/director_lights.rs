//! The lights' row of the Director's timeline strip and the "Light change"
//! section of its window (`director::lights`): the moments the studio lights of
//! the track change, each with its fade, under the camera's keyframes and on
//! the same seconds. What a change does to a light is set in the Studio lights
//! window (`ui::viewfinder::placed_lights`). Aurora's own.

use super::director::clock;
use aurora_i18n::tr;

/// The name of change `index`: the Start, or its number.
pub fn name(index: usize) -> String {
    match index {
        0 => tr!("director-light-start").to_owned(),
        _ => tr!("director-light-number", number = index).to_string(),
    }
}

/// The change that a window edits: its name and its time (seconds).
pub fn title(index: usize, time: f64) -> String {
    if index == 0 {
        return tr!("director-light-start-line").to_owned();
    }
    tr!("director-light-at", name = name(index), time = clock(time as f32, true)).to_string()
}
