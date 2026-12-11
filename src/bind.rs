//! League `input.ini` parsing: `evtPushToTalkTeam` from `[GameEvents]` and its bind syntax. Pure.

use crate::keys::{is_printable, support, unsuitable, vk_from_name, Key, Support};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bind {
    Unbound,
    Single(Key),
    /// Two or more groups, e.g. `[Alt][Button 4]`.
    Combo,
    /// A single group we cannot inject (e.g. `[Button 1]`, `[Left Shift]`).
    Unsupported,
}

/// `[Button 4],[F24]` -> two binds. Groups without a comma between them form one combo.
pub fn parse_binds(value: &str) -> Vec<Bind> {
    let mut out = Vec::new();
    let mut groups: Vec<String> = Vec::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '[' => {
                // "[]]" is the "]" key: a "]" right after the opening bracket is content
                let mut g = String::new();
                for d in chars.by_ref() {
                    if d == ']' && !g.is_empty() {
                        break;
                    }
                    g.push(d);
                }
                groups.push(g);
            }
            ',' => {
                if !groups.is_empty() {
                    out.push(classify(&groups));
                    groups.clear();
                }
            }
            _ => {}
        }
    }
    if !groups.is_empty() {
        out.push(classify(&groups));
    }
    out
}

fn classify(groups: &[String]) -> Bind {
    if groups.len() > 1 {
        return Bind::Combo;
    }
    let g = groups[0].trim();
    if g.eq_ignore_ascii_case("<unbound>") {
        return Bind::Unbound;
    }
    if g.eq_ignore_ascii_case("button 4") {
        return Bind::Single(Key::X1);
    }
    if g.eq_ignore_ascii_case("button 5") {
        return Bind::Single(Key::X2);
    }
    match vk_from_name(g) {
        Some(vk) => Bind::Single(Key::Kb(vk)),
        None => Bind::Unsupported,
    }
}

/// Why `auto` chose a key (decides which warning, if any, is shown once).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// A non-typing key Riot is known to honour (End, Home, F1-F12).
    Good,
    /// A known-good key that types into chat (letters, digits).
    Typing,
    /// A mouse button: the injected release goes to the window under the cursor.
    Mouse,
    /// A key nobody has tested yet (last resort).
    Untested,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub key: Key,
    pub tier: Tier,
    /// Known-bad keys passed over (for one log line naming them).
    pub skipped: Vec<Key>,
}

fn tier_of(k: Key) -> Option<Tier> {
    match (support(k), k) {
        (Support::Fails, _) => None,
        (Support::Works, Key::Kb(vk)) => Some(if is_printable(vk) { Tier::Typing } else { Tier::Good }),
        (_, Key::X1 | Key::X2) => Some(Tier::Mouse),
        (_, Key::Kb(_)) => Some(Tier::Untested),
    }
}

/// `transmit_key = auto`: the best single-key bind. Order: known-good non-typing key, known-good typing key,
/// mouse button, untested key; known-bad keys are skipped. First in the list wins inside a tier.
pub fn pick_auto(binds: &[Bind]) -> Result<Pick, (PickFail, Vec<Key>)> {
    let all: Vec<Key> = binds.iter().filter_map(|b| if let Bind::Single(k) = b { Some(*k) } else { None }).collect();
    // modifiers, Win, Caps/Num Lock, Esc, Enter, Tab: never picked by auto
    let singles: Vec<Key> = all.iter().copied().filter(|k| !unsuitable(*k)).collect();
    let skipped: Vec<Key> = singles.iter().copied().filter(|k| support(*k) == Support::Fails).collect();
    for want in [Tier::Good, Tier::Typing, Tier::Mouse, Tier::Untested] {
        if let Some(k) = singles.iter().copied().find(|k| tier_of(*k) == Some(want)) {
            return Ok(Pick { key: k, tier: want, skipped });
        }
    }
    let why = if !skipped.is_empty() {
        PickFail::KnownBad
    } else if binds.iter().all(|b| *b == Bind::Unbound) {
        PickFail::Unbound
    } else {
        PickFail::Unsupported
    };
    Err((why, skipped))
}

#[derive(Debug, PartialEq, Eq)]
pub enum PickFail {
    /// Nothing bound (or no value at all).
    Unbound,
    /// Something is bound but ptt-latch can't use it (combo, mouse 1-3, unknown name).
    Unsupported,
    /// Only keys Riot ignores when a program presses them (Insert, F24, ...).
    KnownBad,
}

/// The raw `evtPushToTalkTeam` value from the `[GameEvents]` section (other sections are ignored).
pub fn ptt_from_input_ini(text: &str) -> Option<String> {
    let mut in_events = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') && l.ends_with(']') && !l.contains('=') {
            in_events = l[1..l.len() - 1].trim().eq_ignore_ascii_case("GameEvents");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            if k.trim().eq_ignore_ascii_case("evtPushToTalkTeam") {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds() {
        assert_eq!(parse_binds("[Button 4],[F24]"), vec![Bind::Single(Key::X1), Bind::Single(Key::Kb(0x87))]);
        assert_eq!(parse_binds("[Alt][Button 4]"), vec![Bind::Combo]);
        assert_eq!(parse_binds("[<Unbound>]"), vec![Bind::Unbound]);
        assert_eq!(parse_binds("[Button 1]"), vec![Bind::Unsupported]);
        assert_eq!(parse_binds("[c]"), vec![Bind::Single(Key::Kb(0x43))]);
        assert_eq!(parse_binds(""), vec![]);
        assert_eq!(parse_binds("[Alt][Button 4],[Button 5]"), vec![Bind::Combo, Bind::Single(Key::X2)]);
    }

    #[test]
    fn league_spellings() {
        assert_eq!(parse_binds("[Up Arrow]"), vec![Bind::Single(Key::Kb(0x26))]);
        assert_eq!(parse_binds("[Ctrl]"), vec![Bind::Single(Key::Kb(0x11))]);
        assert_eq!(parse_binds("[Shift][a],[Space]"), vec![Bind::Combo, Bind::Single(Key::Kb(0x20))]);
        assert_eq!(parse_binds("[;]"), vec![Bind::Single(Key::Kb(0xBA))]);
        assert_eq!(parse_binds("[,]"), vec![Bind::Single(Key::Kb(0xBC))]);
        assert_eq!(parse_binds("[]]"), vec![Bind::Single(Key::Kb(0xDD))]);
        assert_eq!(parse_binds("[[]"), vec![Bind::Single(Key::Kb(0xDB))]);
        assert_eq!(parse_binds("[Button 4],[,]"), vec![Bind::Single(Key::X1), Bind::Single(Key::Kb(0xBC))]);
    }

    fn auto(v: &str) -> Result<Pick, (PickFail, Vec<Key>)> {
        pick_auto(&parse_binds(v))
    }

    fn key_of(v: &str) -> Key {
        auto(v).unwrap().key
    }

    #[test]
    fn auto_order() {
        assert_eq!(key_of("[Button 4],[End]"), Key::Kb(0x23)); // keyboard key beats the mouse
        assert_eq!(key_of("[k],[Home]"), Key::Kb(0x24)); // non-typing beats a letter
        assert_eq!(key_of("[k],[Button 4]"), Key::Kb(0x4B)); // letter beats the mouse
        assert_eq!(key_of("[F12],[End]"), Key::Kb(0x7B)); // first inside a tier
        let p = auto("[F24],[Button 4]").unwrap();
        assert_eq!((p.key, p.tier, p.skipped), (Key::X1, Tier::Mouse, vec![Key::Kb(0x87)]));
        assert_eq!(auto("[End]").unwrap().tier, Tier::Good);
        assert_eq!(auto("[c]").unwrap().tier, Tier::Typing);
        // an untested key is the last resort, after the mouse
        assert_eq!(key_of("[Semicolon],[Button 4]"), Key::X1);
        let p = auto("[F23]").unwrap();
        assert_eq!((p.key, p.tier), (Key::Kb(0x86), Tier::Untested));
        assert_eq!(auto("[Alt][End],[Insert],[Home]").unwrap().key, Key::Kb(0x24));
    }

    #[test]
    fn auto_failures() {
        // R4: a modifier / Enter / Tab / Esc / Caps is Unsupported for auto, never picked
        assert_eq!(auto("[L Shift]"), Err((PickFail::Unsupported, vec![])));
        assert_eq!(auto("[Ctrl],[Return],[Tab],[Esc],[Caps Lock]"), Err((PickFail::Unsupported, vec![])));
        assert_eq!(key_of("[R Ctrl],[Home]"), Key::Kb(0x24));
        assert_eq!(auto("[Alt],[Button 4]").unwrap().key, Key::X1);
        assert_eq!(auto("[Insert]"), Err((PickFail::KnownBad, vec![Key::Kb(0x2D)])));
        assert_eq!(auto("[F13],[Pause]"), Err((PickFail::KnownBad, vec![Key::Kb(0x7C), Key::Kb(0x13)])));
        assert_eq!(auto("[<Unbound>]"), Err((PickFail::Unbound, vec![])));
        assert_eq!(auto(""), Err((PickFail::Unbound, vec![])));
        assert_eq!(auto("[Alt][Button 4]"), Err((PickFail::Unsupported, vec![])));
        assert_eq!(auto("[Button 1]"), Err((PickFail::Unsupported, vec![])));
    }

    #[test]
    fn spellings_of_the_wiki() {
        assert_eq!(parse_binds("[Semicolon]"), vec![Bind::Single(Key::Kb(0xBA))]);
        assert_eq!(parse_binds("[L Shift],[R Ctrl]"), vec![Bind::Single(Key::Kb(0xA0)), Bind::Single(Key::Kb(0xA3))]);
        assert_eq!(parse_binds("[Page Up]"), vec![Bind::Single(Key::Kb(0x21))]);
    }

    #[test]
    fn ini() {
        let t = "[HUDEvents]\r\nevtPushToTalkTeam=[z]\r\n[GameEvents]\r\nevtCastSpell1=[q]\r\nevtPushToTalkTeam=[Button 4],[F24]\r\n[WASD]\r\nevtPushToTalkTeam=[c]\r\n";
        assert_eq!(ptt_from_input_ini(t).as_deref(), Some("[Button 4],[F24]"));
        assert_eq!(ptt_from_input_ini("[WASD]\nevtPushToTalkTeam=[c]\n"), None);
        assert_eq!(ptt_from_input_ini("[GameEvents]\nevtPushToTalkAll=[v]\n"), None);
    }
}
