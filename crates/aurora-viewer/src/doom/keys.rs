//! The keys of DOOM: the movement keys where W, A, S and D are on a QWERTY
//! keyboard, whatever the layout types there, and the game's own for the
//! rest. Each press also carries the character it types, which the cheat
//! codes and the names of saved games read.

use aurora_doom::key as game;
use winit::keyboard::{Key, KeyCode};

/// The function keys (doomkeys.h: 0x80 and the scan code).
const F1: u8 = 0x80 + 0x3b;
const F11: u8 = 0x80 + 0x57;
const F12: u8 = 0x80 + 0x58;
const TAB: u8 = 9;
const ALT: u8 = 0x80 + 0x38;

/// What a press sends: the game's key and the character (0: none).
pub fn key(code: KeyCode, logical: &Key) -> Option<(u8, u8)> {
    let typed = match logical {
        Key::Character(text) => text
            .chars()
            .next()
            .filter(char::is_ascii_graphic)
            .map_or(0, |c| c.to_ascii_lowercase() as u8),
        _ => 0,
    };
    let sent = match code {
        KeyCode::KeyW | KeyCode::ArrowUp => game::UP,
        KeyCode::KeyS | KeyCode::ArrowDown => game::DOWN,
        KeyCode::KeyA => game::STRAFE_LEFT,
        KeyCode::KeyD => game::STRAFE_RIGHT,
        KeyCode::ArrowLeft => game::LEFT,
        KeyCode::ArrowRight => game::RIGHT,
        KeyCode::Space => return Some((game::USE, b' ')),
        KeyCode::KeyE => game::USE,
        KeyCode::ControlLeft | KeyCode::ControlRight => game::FIRE,
        KeyCode::ShiftLeft | KeyCode::ShiftRight => game::RUN,
        KeyCode::AltLeft | KeyCode::AltRight => ALT,
        KeyCode::Enter | KeyCode::NumpadEnter => game::ENTER,
        KeyCode::Backspace => game::BACKSPACE,
        // the map (Tab changes the view: app/doom.rs)
        KeyCode::KeyM => TAB,
        // the weapons: the digits' row, also where it types letters (AZERTY),
        // and those digits in the cheat codes too
        KeyCode::Digit1 => return Some((b'1', b'1')),
        KeyCode::Digit2 => return Some((b'2', b'2')),
        KeyCode::Digit3 => return Some((b'3', b'3')),
        KeyCode::Digit4 => return Some((b'4', b'4')),
        KeyCode::Digit5 => return Some((b'5', b'5')),
        KeyCode::Digit6 => return Some((b'6', b'6')),
        KeyCode::Digit7 => return Some((b'7', b'7')),
        KeyCode::Digit8 => return Some((b'8', b'8')),
        KeyCode::Digit9 => return Some((b'9', b'9')),
        KeyCode::Digit0 => return Some((b'0', b'0')),
        KeyCode::F1 => F1,
        KeyCode::F2 => F1 + 1,
        KeyCode::F3 => F1 + 2,
        KeyCode::F4 => F1 + 3,
        KeyCode::F5 => F1 + 4,
        KeyCode::F6 => F1 + 5,
        KeyCode::F7 => F1 + 6,
        KeyCode::F8 => F1 + 7,
        KeyCode::F9 => F1 + 8,
        KeyCode::F10 => F1 + 9,
        KeyCode::F11 => F11,
        KeyCode::F12 => F12,
        _ if typed != 0 => typed,
        _ => return None,
    };
    Some((sent, typed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::NamedKey;

    fn typed(text: &str) -> Key {
        Key::Character(text.into())
    }

    #[test]
    fn the_player_walks_with_the_same_fingers_on_every_layout() {
        assert_eq!(key(KeyCode::KeyW, &typed("w")), Some((game::UP, b'w')));
        // AZERTY: the same key types "z", and the cheat codes read that
        assert_eq!(key(KeyCode::KeyW, &typed("z")), Some((game::UP, b'z')));
        assert_eq!(key(KeyCode::KeyA, &typed("Q")), Some((game::STRAFE_LEFT, b'q')));
        assert_eq!(key(KeyCode::ArrowLeft, &Key::Named(NamedKey::ArrowLeft)), Some((game::LEFT, 0)));
        assert_eq!(key(KeyCode::Digit2, &typed("é")), Some((b'2', b'2')));
    }

    #[test]
    fn the_games_own_keys_keep_their_place() {
        assert_eq!(key(KeyCode::KeyY, &typed("y")), Some((b'y', b'y')), "its yes or no questions");
        assert_eq!(key(KeyCode::Space, &Key::Named(NamedKey::Space)), Some((game::USE, b' ')));
        assert_eq!(key(KeyCode::F10, &Key::Named(NamedKey::F10)), Some((0x80 + 0x44, 0)));
        assert_eq!(
            key(KeyCode::KeyM, &typed("m")),
            Some((TAB, b'm')),
            "the map, and the M of a cheat code"
        );
        assert_eq!(key(KeyCode::CapsLock, &Key::Named(NamedKey::CapsLock)), None);
        assert_eq!(key(KeyCode::KeyK, &typed("к")), None, "no letter the game knows");
    }
}
