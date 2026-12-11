//! ptt-latch.ini: defaults and parsing. Pure.

use crate::keys::{parse_key, parse_toggle, Key};

pub const DEFAULT_INI: &str = "\
; ptt-latch settings. Edit, save, then use the tray menu: Reload settings.

; Key that toggles the mic. Names: F1-F24, Pause, ScrollLock, Insert, Home, End, PageUp, PageDown,
; Numpad0-9, A-Z, 0-9, with optional Ctrl+ / Alt+ / Shift+ / Win+ prefixes. none = off.
; While League is in front ptt-latch catches this key itself (the game blocks normal hotkeys) and keeps it
; from reaching the game. It must not be the same key as transmit_key.
toggle_key = Pause

; Optional mouse button for the mic, only while League is in front: X1 (Mouse 4), X2 (Mouse 5), off.
; When on, ptt-latch takes that button over in League: a short tap toggles the mic, holding it is push-to-talk.
; Only turn it on if you don't use that button for anything else in League.
mouse_toggle = off

; A mouse press shorter than this many milliseconds counts as a tap.
tap_ms = 250

; The key ptt-latch presses for you while live. auto = read Team push-to-talk from League's Config\\input.ini
; (best: bind End there; Home and F1-F12 work too). Or set one yourself: any key name above, X1, X2.
; Riot ignores some keys when a program presses them (F13, F24, Insert, ScrollLock, PageUp, Pause, Numpad0).
transmit_key = auto

; Short tones when the mic goes live / muted / on an error: on or off. Default off: the tray icon is the
; indicator (grey muted, red live, amber live but Riot is not sending) next to League's own talking indicator.
; With tones on, the amber state also repeats an error tone every 10 s.
tones = off

; While live, ask the League client whether Riot is really sending your voice, and mute if the game ends: on or off.
verify = on
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transmit {
    Auto,
    Fixed(Key),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// (modifiers, vk)
    pub toggle: Option<(u32, u16)>,
    /// Key::X1 or Key::X2
    pub mouse: Option<Key>,
    pub tap_ms: u32,
    pub transmit: Transmit,
    pub tones: bool,
    pub verify: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            toggle: Some((0, 0x13)),
            mouse: None,
            tap_ms: 250,
            transmit: Transmit::Auto,
            tones: false,
            verify: true,
        }
    }
}

/// File bytes -> text: UTF-8 (BOM stripped) or UTF-16 with a BOM; invalid bytes are replaced, never an error.
pub fn decode_text(b: &[u8]) -> String {
    if b.len() >= 2 && (b[0], b[1]) == (0xFF, 0xFE) {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    if b.len() >= 2 && (b[0], b[1]) == (0xFE, 0xFF) {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

fn on_off(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

/// Unknown or invalid values keep the default and add a warning line.
pub fn parse_config(text: &str) -> (Config, Vec<String>) {
    let mut c = Config::default();
    let mut warn = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with(';') || l.starts_with('#') {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else {
            warn.push(format!("ini: ignored line without '=': {}", l));
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        let bad = |w: &mut Vec<String>| w.push(format!("ini: bad value for {}: '{}' (kept default)", k, v));
        match k.as_str() {
            "toggle_key" => match parse_toggle(v) {
                Ok(t) => c.toggle = t,
                Err(()) => bad(&mut warn),
            },
            "mouse_toggle" => match v.to_ascii_lowercase().as_str() {
                "x1" => c.mouse = Some(Key::X1),
                "x2" => c.mouse = Some(Key::X2),
                "off" | "none" => c.mouse = None,
                _ => bad(&mut warn),
            },
            "tap_ms" => match v.parse::<u32>() {
                Ok(n) => c.tap_ms = n.clamp(50, 2000),
                Err(_) => bad(&mut warn),
            },
            "transmit_key" => {
                if v.eq_ignore_ascii_case("auto") {
                    c.transmit = Transmit::Auto;
                } else if let Some(key) = parse_key(v) {
                    c.transmit = Transmit::Fixed(key);
                } else {
                    bad(&mut warn);
                }
            }
            "tones" => match on_off(v) {
                Some(b) => c.tones = b,
                None => bad(&mut warn),
            },
            "verify" => match on_off(v) {
                Some(b) => c.verify = b,
                None => bad(&mut warn),
            },
            // removed in 0.3.1 (a window over the game cost frames): old files keep working
            "pill" => warn.push("ini: 'pill' is gone (there is no pill any more): ignored".to_string()),
            _ => warn.push(format!("ini: unknown key '{}'", k)),
        }
    }
    (c, warn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_roundtrip() {
        let (c, w) = parse_config(DEFAULT_INI);
        assert_eq!(c, Config::default());
        assert!(w.is_empty(), "{:?}", w);
    }

    #[test]
    fn decoding() {
        assert_eq!(decode_text(b"\xEF\xBB\xBFtones = off"), "tones = off");
        assert_eq!(decode_text(b"a\xFFb"), "a\u{FFFD}b");
        let u16le: Vec<u8> = [0xFF, 0xFE].into_iter().chain("tap_ms=300".encode_utf16().flat_map(|c| c.to_le_bytes())).collect();
        assert_eq!(decode_text(&u16le), "tap_ms=300");
        let (c, w) = parse_config(&decode_text(&u16le));
        assert_eq!(c.tap_ms, 300);
        assert!(w.is_empty());
        // a BOM must not break the first key
        let (c, w) = parse_config(&decode_text(b"\xEF\xBB\xBFtones = off\n"));
        assert!(!c.tones && w.is_empty());
    }

    #[test]
    fn overrides() {
        let (c, w) = parse_config("toggle_key = Ctrl+F9\nmouse_toggle=off\ntap_ms=9000\ntransmit_key=F24\ntones=on\nverify = no\n");
        assert_eq!(c.toggle, Some((2, 0x78)));
        assert_eq!(c.mouse, None);
        assert_eq!(c.tap_ms, 2000);
        assert_eq!(c.transmit, Transmit::Fixed(Key::Kb(0x87)));
        assert!(c.tones && !c.verify);
        assert!(w.is_empty());
        let (c, _) = parse_config("transmit_key = X1\nmouse_toggle = X2\ntoggle_key = none");
        assert_eq!(c.transmit, Transmit::Fixed(Key::X1));
        assert_eq!(c.mouse, Some(Key::X2));
        assert_eq!(c.toggle, None);
    }

    #[test]
    fn tones_off_by_default_and_old_pill_key_ignored() {
        assert!(!Config::default().tones);
        let (c, w) = parse_config("verify = on\n");
        assert!(!c.tones && w.is_empty());
        let (c, w) = parse_config("pill = on\ntones = on\n");
        assert!(c.tones);
        assert_eq!(w.len(), 1); // ignored with one line, not an error
        assert!(w[0].contains("pill"));
    }

    #[test]
    fn bad_values_warn() {
        let (c, w) = parse_config("toggle_key = Hyper\ntap_ms = fast\nfoo = 1\nnonsense");
        assert_eq!(c, Config::default());
        assert_eq!(w.len(), 4);
    }
}
