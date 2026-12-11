//! Key names -> virtual-key codes. Pure (no Win32), unit-tested on Linux.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    /// Keyboard key, Windows virtual-key code.
    Kb(u16),
    /// Mouse 4 (XBUTTON1, "Button 4" in League).
    X1,
    /// Mouse 5 (XBUTTON2).
    X2,
}

pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

/// Key name (case-insensitive) -> virtual-key code.
pub fn vk_from_name(name: &str) -> Option<u16> {
    let n = name.trim().to_ascii_lowercase();
    let b = n.as_bytes();
    if b.len() == 1 {
        let c = b[0];
        if c.is_ascii_lowercase() {
            return Some(c.to_ascii_uppercase() as u16);
        }
        if c.is_ascii_digit() {
            return Some(c as u16);
        }
    }
    if let Some(rest) = n.strip_prefix('f') {
        if let Ok(k) = rest.parse::<u16>() {
            if (1..=24).contains(&k) {
                return Some(0x70 + k - 1);
            }
        }
    }
    for p in ["numpad", "num ", "num"] {
        if let Some(rest) = n.strip_prefix(p) {
            let rest = rest.trim();
            if rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit() {
                return Some(0x60 + (rest.as_bytes()[0] - b'0') as u16);
            }
        }
    }
    // punctuation as League writes it: the character itself
    if b.len() == 1 {
        let v = match b[0] {
            b';' => 0xBA,
            b'=' => 0xBB,
            b',' => 0xBC,
            b'-' => 0xBD,
            b'.' => 0xBE,
            b'/' => 0xBF,
            b'`' => 0xC0,
            b'[' => 0xDB,
            b'\\' => 0xDC,
            b']' => 0xDD,
            b'\'' => 0xDE,
            _ => 0,
        };
        if v != 0 {
            return Some(v);
        }
    }
    Some(match n.as_str() {
        "up arrow" | "uparrow" | "up" => 0x26,
        "down arrow" | "downarrow" | "down" => 0x28,
        "left arrow" | "leftarrow" | "left" => 0x25,
        "right arrow" | "rightarrow" | "right" => 0x27,
        "ctrl" | "control" => 0x11,
        "shift" => 0x10,
        "alt" => 0x12,
        "left ctrl" | "l ctrl" => 0xA2,
        "right ctrl" | "r ctrl" => 0xA3,
        "left shift" | "l shift" => 0xA0,
        "right shift" | "r shift" => 0xA1,
        "left alt" | "l alt" => 0xA4,
        "right alt" | "r alt" => 0xA5,
        "semicolon" => 0xBA,
        "backslash" => 0xDC,
        "pause" | "break" => 0x13,
        "scrolllock" | "scroll lock" | "scroll" => 0x91,
        "insert" | "ins" => 0x2D,
        "delete" | "del" => 0x2E,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "page up" | "pgup" => 0x21,
        "pagedown" | "page down" | "pgdn" => 0x22,
        "space" | "spacebar" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "esc" | "escape" => 0x1B,
        "backspace" => 0x08,
        "capslock" | "caps lock" => 0x14,
        _ => return None,
    })
}

/// Keys that need KEYEVENTF_EXTENDEDKEY when injected.
pub fn is_extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E)
}

/// Letters, digits, punctuation and space: keys that type into chat when pressed.
pub fn is_printable(vk: u16) -> bool {
    matches!(vk, 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0xBA..=0xC0 | 0xDB..=0xDE)
}

/// What Riot's team-voice listener does with a key that a program injects (SendInput). Measured 2026-12-10 in
/// the Practice Tool against the League client's own `isTransmitEnabled` (README: "Which keys work").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Support {
    /// Injected press made Riot transmit.
    Works,
    /// Injected press did NOT make Riot transmit.
    Fails,
    /// Not tested.
    Unknown,
}

pub fn support(k: Key) -> Support {
    match k {
        Key::X1 => Support::Works,
        Key::X2 => Support::Unknown,
        Key::Kb(vk) => match vk {
            // measured: End, Home, F12, letters (k). Assumed from those: F1-F11 and digits behave the same.
            0x23 | 0x24 | 0x70..=0x7B | 0x41..=0x5A | 0x30..=0x39 => Support::Works,
            // measured: F13, F24, Insert, Scroll Lock, Page Up, Pause, Numpad 0 (F13 and Scroll Lock also fail
            // when pressed physically)
            0x7C | 0x87 | 0x2D | 0x91 | 0x21 | 0x13 | 0x60 => Support::Fails,
            _ => Support::Unknown,
        },
    }
}

/// Keys that must never be the transmit key on their own: modifiers, Win, Caps/Num Lock, Esc, Enter, Tab.
/// Holding them down changes what every other key does (or closes menus), so ptt-latch never picks them
/// with `auto` and warns when `transmit_key` is set to one.
pub fn unsuitable(k: Key) -> bool {
    matches!(k, Key::Kb(0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C | 0x14 | 0x90 | 0x1B | 0x0D | 0x09))
}

/// Human name for logs and balloons.
pub fn key_name(k: Key) -> String {
    match k {
        Key::X1 => "Mouse 4".into(),
        Key::X2 => "Mouse 5".into(),
        Key::Kb(vk) => match vk {
            0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
            0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
            0x60..=0x69 => format!("Numpad {}", vk - 0x60),
            0x13 => "Pause".into(),
            0x91 => "Scroll Lock".into(),
            0x2D => "Insert".into(),
            0x2E => "Delete".into(),
            0x24 => "Home".into(),
            0x23 => "End".into(),
            0x21 => "Page Up".into(),
            0x22 => "Page Down".into(),
            0x20 => "Space".into(),
            0x10 | 0xA0 | 0xA1 => "Shift".into(),
            0x11 | 0xA2 | 0xA3 => "Ctrl".into(),
            0x12 | 0xA4 | 0xA5 => "Alt".into(),
            0x5B | 0x5C => "Win".into(),
            0x14 => "Caps Lock".into(),
            0x90 => "Num Lock".into(),
            0x1B => "Esc".into(),
            0x0D => "Enter".into(),
            0x09 => "Tab".into(),
            _ => format!("key 0x{:02X}", vk),
        },
    }
}

/// Transmit-key value: `X1`, `X2` or a key name.
pub fn parse_key(s: &str) -> Option<Key> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("x1") {
        return Some(Key::X1);
    }
    if t.eq_ignore_ascii_case("x2") {
        return Some(Key::X2);
    }
    vk_from_name(t).map(Key::Kb)
}

/// `toggle_key` value: `none` -> Ok(None); `Ctrl+Alt+F9` -> Ok(Some((mods, vk))); bad -> Err.
pub fn parse_toggle(s: &str) -> Result<Option<(u32, u16)>, ()> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("none") || t.is_empty() {
        return Ok(None);
    }
    let mut mods = 0;
    let mut key = None;
    for part in t.split('+') {
        let p = part.trim();
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "windows" => mods |= MOD_WIN,
            _ => {
                if key.is_some() {
                    return Err(());
                }
                key = Some(vk_from_name(p).ok_or(())?);
            }
        }
    }
    key.map(|k| Some((mods, k))).ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(vk_from_name("F24"), Some(0x87));
        assert_eq!(vk_from_name("f1"), Some(0x70));
        assert_eq!(vk_from_name("F25"), None);
        assert_eq!(vk_from_name("Pause"), Some(0x13));
        assert_eq!(vk_from_name("c"), Some(0x43));
        assert_eq!(vk_from_name("7"), Some(0x37));
        assert_eq!(vk_from_name("Numpad3"), Some(0x63));
        assert_eq!(vk_from_name("ScrollLock"), Some(0x91));
        assert_eq!(vk_from_name("PageDown"), Some(0x22));
        assert_eq!(vk_from_name("<Unbound>"), None);
        assert_eq!(vk_from_name("Button 4"), None);
    }

    #[test]
    fn keys() {
        assert_eq!(parse_key("x1"), Some(Key::X1));
        assert_eq!(parse_key("X2"), Some(Key::X2));
        assert_eq!(parse_key("F24"), Some(Key::Kb(0x87)));
        assert_eq!(parse_key("bogus"), None);
    }

    #[test]
    fn toggles() {
        assert_eq!(parse_toggle("Pause"), Ok(Some((0, 0x13))));
        assert_eq!(parse_toggle("none"), Ok(None));
        assert_eq!(parse_toggle("Ctrl+Alt+F9"), Ok(Some((MOD_CONTROL | MOD_ALT, 0x78))));
        assert_eq!(parse_toggle("win + shift + A"), Ok(Some((MOD_WIN | MOD_SHIFT, 0x41))));
        assert_eq!(parse_toggle("Ctrl+"), Err(()));
        assert_eq!(parse_toggle("A+B"), Err(()));
        assert_eq!(parse_toggle("Hyper"), Err(()));
    }

    #[test]
    fn league_names() {
        assert_eq!(vk_from_name("Up Arrow"), Some(0x26));
        assert_eq!(vk_from_name("Left Arrow"), Some(0x25));
        assert_eq!(vk_from_name("Ctrl"), Some(0x11));
        assert_eq!(vk_from_name("Shift"), Some(0x10));
        assert_eq!(vk_from_name("Alt"), Some(0x12));
        assert_eq!(vk_from_name("Return"), Some(0x0D));
        assert_eq!(vk_from_name("Esc"), Some(0x1B));
        assert_eq!(vk_from_name(";"), Some(0xBA));
        assert_eq!(vk_from_name("["), Some(0xDB));
        assert_eq!(vk_from_name("'"), Some(0xDE));
        assert_eq!(vk_from_name("\\"), Some(0xDC));
        assert_eq!(vk_from_name("Numpad 4"), Some(0x64));
        assert_eq!(vk_from_name("Num 4"), Some(0x64));
        assert!(is_extended(0x26));
    }

    #[test]
    fn printable() {
        assert!(is_printable(0x43));
        assert!(is_printable(0x35));
        assert!(is_printable(0xBA));
        assert!(!is_printable(0x87));
        assert!(!is_printable(0x26));
        assert!(!is_printable(0x13));
    }

    #[test]
    fn support_table() {
        assert_eq!(support(Key::Kb(0x23)), Support::Works); // End
        assert_eq!(support(Key::Kb(0x24)), Support::Works); // Home
        assert_eq!(support(Key::Kb(0x7B)), Support::Works); // F12
        assert_eq!(support(Key::Kb(0x4B)), Support::Works); // k
        assert_eq!(support(Key::X1), Support::Works);
        for vk in [0x7C, 0x87, 0x2D, 0x91, 0x21, 0x13, 0x60] {
            assert_eq!(support(Key::Kb(vk)), Support::Fails, "{vk:#x}");
        }
        assert_eq!(support(Key::Kb(0x86)), Support::Unknown); // F23
        assert_eq!(support(Key::Kb(0xBA)), Support::Unknown); // Semicolon: not ruled out
        assert_eq!(support(Key::X2), Support::Unknown);
    }

    #[test]
    fn unsuitable_keys() {
        for vk in [0x10, 0x11, 0x12, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C, 0x14, 0x90, 0x1B, 0x0D, 0x09] {
            assert!(unsuitable(Key::Kb(vk)), "{vk:#x}");
        }
        assert!(!unsuitable(Key::Kb(0x23)));
        assert!(!unsuitable(Key::Kb(0x20))); // Space types, but is not a modifier
        assert!(!unsuitable(Key::X1));
    }

    #[test]
    fn names_and_spellings() {
        assert_eq!(key_name(Key::Kb(0x87)), "F24");
        assert_eq!(key_name(Key::Kb(0x2D)), "Insert");
        assert_eq!(key_name(Key::X1), "Mouse 4");
        assert_eq!(vk_from_name("Semicolon"), Some(0xBA));
        assert_eq!(vk_from_name("Backslash"), Some(0xDC));
        assert_eq!(vk_from_name("L Shift"), Some(0xA0));
        assert_eq!(vk_from_name("R Ctrl"), Some(0xA3));
        assert_eq!(vk_from_name("Page Up"), Some(0x21));
        assert_eq!(vk_from_name("Scroll"), Some(0x91));
    }

    #[test]
    fn extended() {
        assert!(is_extended(0x2D));
        assert!(!is_extended(0x87));
    }
}
