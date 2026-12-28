use sdl2::keyboard::Keycode;

/// Map SDL2 keycodes to standard Linux evdev keycodes (`<linux/input-event-codes.h>`).
pub fn to_linux_key(key: Keycode) -> Option<u32> {
    Some(match key {
        Keycode::Escape => 1,
        Keycode::Num1 => 2,
        Keycode::Num2 => 3,
        Keycode::Num3 => 4,
        Keycode::Num4 => 5,
        Keycode::Num5 => 6,
        Keycode::Num6 => 7,
        Keycode::Num7 => 8,
        Keycode::Num8 => 9,
        Keycode::Num9 => 10,
        Keycode::Num0 => 11,
        Keycode::Minus => 12,
        Keycode::Equals => 13,
        Keycode::Backspace => 14,
        Keycode::Tab => 15,
        Keycode::Q => 16,
        Keycode::W => 17,
        Keycode::E => 18,
        Keycode::R => 19,
        Keycode::T => 20,
        Keycode::Y => 21,
        Keycode::U => 22,
        Keycode::I => 23,
        Keycode::O => 24,
        Keycode::P => 25,
        Keycode::LeftBracket => 26,
        Keycode::RightBracket => 27,
        Keycode::Return => 28,
        Keycode::A => 30,
        Keycode::S => 31,
        Keycode::D => 32,
        Keycode::F => 33,
        Keycode::G => 34,
        Keycode::H => 35,
        Keycode::J => 36,
        Keycode::K => 37,
        Keycode::L => 38,
        Keycode::Semicolon => 39,
        Keycode::Quote => 40,
        Keycode::Backquote => 41,
        Keycode::LShift => 42,
        Keycode::Backslash => 43,
        Keycode::Z => 44,
        Keycode::X => 45,
        Keycode::C => 46,
        Keycode::V => 47,
        Keycode::B => 48,
        Keycode::N => 49,
        Keycode::M => 50,
        Keycode::Comma => 51,
        Keycode::Period => 52,
        Keycode::Slash => 53,
        Keycode::RShift => 54,
        Keycode::Space => 57,
        Keycode::Up => 103,
        Keycode::PageUp => 104,
        Keycode::Left => 105,
        Keycode::Right => 106,
        Keycode::Down => 108,
        Keycode::PageDown => 109,
        Keycode::Delete => 111,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_keys_to_linux_evdev_codes() {
        assert_eq!(to_linux_key(Keycode::A), Some(30));
        assert_eq!(to_linux_key(Keycode::Return), Some(28));
        assert_eq!(to_linux_key(Keycode::Backspace), Some(14));
        assert_eq!(to_linux_key(Keycode::Space), Some(57));
        assert_eq!(to_linux_key(Keycode::Up), Some(103));
        assert_eq!(to_linux_key(Keycode::Left), Some(105));
        assert_eq!(to_linux_key(Keycode::Right), Some(106));
        assert_eq!(to_linux_key(Keycode::Down), Some(108));
        assert_eq!(to_linux_key(Keycode::F12), None);
    }
}
