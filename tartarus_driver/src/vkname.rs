// Human-readable key-name <-> VIRTUAL_KEY conversion, used by config.toml
// parsing and the `configui` web page. Deliberately a CLOSED vocabulary (not
// "any VK code the user types") so every name that round-trips through here
// either produces a real, intentional key or a caught error — never a
// silently wrong/unmapped virtual-key value. `all_key_names()` is the single
// source of truth for what configui.html's <select> options are allowed to
// contain (fetched from the running driver via GET /api/key-options rather
// than duplicated in the HTML, so the two can never drift apart).
//
// The 20 main keys can also hold modifiers ("CTRL+1" — see combo.rs):
// binding_from_name/binding_to_name below add that on top of the same
// closed key vocabulary.

use crate::combo::{KeyBinding, Modifier, Mods};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT,
    VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE,
    VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP, VK_NEXT, VK_OEM_3, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT,
    VK_RMENU, VK_RSHIFT, VK_SPACE, VK_TAB, VK_UP, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
};

// Named keys beyond plain digits/letters/F-keys. (name, VIRTUAL_KEY) pairs so
// vk_from_name and vk_to_name share one definition and cannot disagree.
const KEY_TABLE: &[(&str, VIRTUAL_KEY)] = &[
    ("LEFT", VK_LEFT),
    ("UP", VK_UP),
    ("RIGHT", VK_RIGHT),
    ("DOWN", VK_DOWN),
    ("SPACE", VK_SPACE),
    ("ENTER", VK_RETURN),
    ("TAB", VK_TAB),
    ("ESCAPE", VK_ESCAPE),
    // The ` key left of 1 (VK_OEM_3; on US layouts, ~ with Shift).
    ("GRAVE", VK_OEM_3),
    ("BACKSPACE", VK_BACK),
    ("LSHIFT", VK_LSHIFT),
    ("RSHIFT", VK_RSHIFT),
    ("LCTRL", VK_LCONTROL),
    ("RCTRL", VK_RCONTROL),
    ("LALT", VK_LMENU),
    ("RALT", VK_RMENU),
    ("HOME", VK_HOME),
    ("END", VK_END),
    ("PAGEUP", VK_PRIOR),
    ("PAGEDOWN", VK_NEXT),
    ("INSERT", VK_INSERT),
    ("DELETE", VK_DELETE),
];

// v1.0.5: media/volume keys, kept in a separate table (not merged into
// KEY_TABLE) so configui's key picker can offer them as their own "Media
// Control" category (see key_names_grouped below) instead of mixed into the
// much longer basic list.
const MEDIA_KEY_TABLE: &[(&str, VIRTUAL_KEY)] = &[
    ("MEDIA_PLAY_PAUSE", VK_MEDIA_PLAY_PAUSE),
    ("MEDIA_STOP", VK_MEDIA_STOP),
    ("MEDIA_NEXT", VK_MEDIA_NEXT_TRACK),
    ("MEDIA_PREV", VK_MEDIA_PREV_TRACK),
    ("VOLUME_MUTE", VK_VOLUME_MUTE),
    ("VOLUME_DOWN", VK_VOLUME_DOWN),
    ("VOLUME_UP", VK_VOLUME_UP),
];

// Other spellings vk_from_name accepts for a KEY_TABLE key. Parsing only:
// vk_to_name and the configui lists always use the KEY_TABLE name, so a
// config written as "`" is saved back as "GRAVE".
const KEY_ALIASES: &[(&str, VIRTUAL_KEY)] = &[("`", VK_OEM_3), ("BACKTICK", VK_OEM_3)];

const NUM_F_KEYS: u16 = 24;

/// Parses a human-readable key name (case-insensitive) into a VIRTUAL_KEY.
/// Accepts: single digits "0".."9", single letters "A".."Z", "F1".."F24",
/// and the names in KEY_TABLE, MEDIA_KEY_TABLE and KEY_ALIASES. Returns
/// None for anything else.
pub fn vk_from_name(name: &str) -> Option<VIRTUAL_KEY> {
    let upper = name.trim().to_ascii_uppercase();

    if let Some(rest) = upper.strip_prefix('F')
        && let Ok(n) = rest.parse::<u16>()
        && (1..=NUM_F_KEYS).contains(&n)
    {
        return Some(VIRTUAL_KEY(VK_F1.0 + n - 1));
    }

    if upper.len() == 1 {
        let c = upper.as_bytes()[0];
        if c.is_ascii_digit() || c.is_ascii_uppercase() {
            return Some(VIRTUAL_KEY(c as u16));
        }
    }

    KEY_TABLE
        .iter()
        .chain(MEDIA_KEY_TABLE)
        .chain(KEY_ALIASES)
        .find(|(n, _)| *n == upper)
        .map(|(_, vk)| *vk)
}

/// Inverse of vk_from_name. Every VIRTUAL_KEY this crate ever assigns via
/// config (built-in defaults or a loaded config.toml, both always sourced
/// from vk_from_name) round-trips back to its original name; anything else
/// falls back to a "0xNN" string so the configui page can still display it
/// (as an unselectable option) instead of silently showing the wrong key.
pub fn vk_to_name(vk: VIRTUAL_KEY) -> String {
    let code = vk.0;

    if (VK_F1.0..VK_F1.0 + NUM_F_KEYS).contains(&code) {
        return format!("F{}", code - VK_F1.0 + 1);
    }
    if (b'0' as u16..=b'9' as u16).contains(&code) || (b'A' as u16..=b'Z' as u16).contains(&code) {
        return (code as u8 as char).to_string();
    }
    KEY_TABLE
        .iter()
        .chain(MEDIA_KEY_TABLE)
        .find(|(_, k)| k.0 == code)
        .map(|(n, _)| n.to_string())
        .unwrap_or_else(|| format!("0x{code:02X}"))
}

/// Parses what one of the 20 main keys sends: a key name, optionally with
/// modifiers in front, joined by "+" — "1", "CTRL+1", "ctrl + shift + F5".
/// Modifiers (CTRL, SHIFT, ALT; see combo::Modifier::from_name) may come in
/// any order but each at most once; the last part must be a key name
/// vk_from_name accepts. Returns None for anything else ("CTRL+", "+1",
/// "CTRL+CTRL+1", "WIN+1", ...).
pub fn binding_from_name(name: &str) -> Option<KeyBinding> {
    let mut parts: Vec<&str> = name.split('+').collect();
    let key = vk_from_name(parts.pop()?)?;
    let mut mods = Mods::NONE;
    for part in parts {
        let m = Modifier::from_name(part)?;
        if mods.has(m) {
            return None;
        }
        mods = mods.with(m);
    }
    Some(KeyBinding { mods, key })
}

/// Inverse of binding_from_name, in canonical form: modifiers in Ctrl,
/// Shift, Alt order, then the key — "CTRL+SHIFT+F5", or just "F5".
pub fn binding_to_name(b: KeyBinding) -> String {
    let mut name = String::new();
    for m in b.mods.iter() {
        name.push_str(m.name());
        name.push('+');
    }
    name.push_str(&vk_to_name(b.key));
    name
}

/// The modifier names a main key can hold (combo::Modifier), in canonical
/// order. Used by configui.rs's GET /api/key-options.
pub fn modifier_names() -> Vec<String> {
    Modifier::ALL.iter().map(|m| m.name().to_string()).collect()
}

/// Every name vk_from_name accepts, in display order. Used to populate
/// configui.html's dropdowns via GET /api/key-options so the web page's
/// vocabulary can never drift from what the driver actually accepts.
pub fn all_key_names() -> Vec<String> {
    let mut names: Vec<String> = ('0'..='9').map(String::from).collect();
    names.extend(('A'..='Z').map(String::from));
    names.extend((1..=NUM_F_KEYS).map(|n| format!("F{n}")));
    names.extend(KEY_TABLE.iter().map(|(n, _)| n.to_string()));
    names
}

/// (basic names, media names) — the same vocabulary as all_key_names(), just
/// split into the two categories configui.html's key picker offers. Used by
/// configui.rs's GET /api/key-options.
pub fn key_names_grouped() -> (Vec<String>, Vec<String>) {
    (all_key_names(), MEDIA_KEY_TABLE.iter().map(|(n, _)| n.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_and_letters_round_trip() {
        for c in '0'..='9' {
            let vk = vk_from_name(&c.to_string()).unwrap();
            assert_eq!(vk_to_name(vk), c.to_string());
        }
        for c in 'A'..='Z' {
            let vk = vk_from_name(&c.to_string()).unwrap();
            assert_eq!(vk_to_name(vk), c.to_string());
        }
    }

    #[test]
    fn function_keys_round_trip_and_are_bounded() {
        for n in 1..=24 {
            let name = format!("F{n}");
            let vk = vk_from_name(&name).unwrap();
            assert_eq!(vk_to_name(vk), name);
        }
        assert_eq!(vk_from_name("F0"), None);
        assert_eq!(vk_from_name("F25"), None);
    }

    #[test]
    fn named_specials_round_trip() {
        for (name, _) in KEY_TABLE {
            let vk = vk_from_name(name).unwrap();
            assert_eq!(vk_to_name(vk), *name);
        }
    }

    #[test]
    fn media_keys_round_trip() {
        for (name, _) in MEDIA_KEY_TABLE {
            let vk = vk_from_name(name).unwrap();
            assert_eq!(vk_to_name(vk), *name);
        }
    }

    #[test]
    fn key_names_grouped_matches_all_key_names_plus_media() {
        let (basic, media) = key_names_grouped();
        assert_eq!(basic, all_key_names());
        assert_eq!(media.len(), MEDIA_KEY_TABLE.len());
        for (name, _) in MEDIA_KEY_TABLE {
            assert!(media.contains(&name.to_string()));
            assert!(!basic.contains(&name.to_string()));
        }
    }

    #[test]
    fn grave_key_and_its_aliases() {
        assert_eq!(vk_from_name("GRAVE"), Some(VK_OEM_3));
        assert_eq!(vk_from_name("grave"), Some(VK_OEM_3));
        assert_eq!(vk_from_name("`"), Some(VK_OEM_3));
        assert_eq!(vk_from_name("backtick"), Some(VK_OEM_3));
        assert_eq!(vk_to_name(VK_OEM_3), "GRAVE");
        assert!(all_key_names().contains(&"GRAVE".to_string()));
        assert!(!all_key_names().contains(&"`".to_string()));
        let b = binding_from_name("ctrl+`").unwrap();
        assert_eq!(binding_to_name(b), "CTRL+GRAVE");
    }

    #[test]
    fn case_insensitive_and_unknown_names_rejected() {
        assert_eq!(vk_from_name("left"), Some(VK_LEFT));
        assert_eq!(vk_from_name("f1"), vk_from_name("F1"));
        assert_eq!(vk_from_name("NOT_A_KEY"), None);
        assert_eq!(vk_from_name(""), None);
    }

    #[test]
    fn bindings_parse_with_modifiers_in_any_order_and_print_canonically() {
        let ctrl1 = binding_from_name("CTRL+1").unwrap();
        assert_eq!(ctrl1.key, VIRTUAL_KEY(b'1' as u16));
        assert!(ctrl1.mods.has(Modifier::Ctrl) && !ctrl1.mods.has(Modifier::Alt));
        assert_eq!(binding_to_name(ctrl1), "CTRL+1");

        for (input, canonical) in [
            ("1", "1"),
            ("alt+1", "ALT+1"),
            (" Ctrl + Shift + f5 ", "CTRL+SHIFT+F5"),
            ("ALT+SHIFT+CTRL+SPACE", "CTRL+SHIFT+ALT+SPACE"),
            ("control+a", "CTRL+A"),
            ("shift+LEFT", "SHIFT+LEFT"),
            ("CTRL+LSHIFT", "CTRL+LSHIFT"),
            ("ALT+VOLUME_UP", "ALT+VOLUME_UP"),
        ] {
            let b = binding_from_name(input).unwrap_or_else(|| panic!("{input} should parse"));
            assert_eq!(binding_to_name(b), canonical, "{input}");
            assert_eq!(binding_from_name(canonical), Some(b), "{canonical} round trip");
        }
    }

    #[test]
    fn malformed_bindings_are_rejected() {
        for bad in [
            "", "+", "CTRL+", "+1", "CTRL", "CTRL+CTRL+1", "ctrl+Control+1", "WIN+1", "LCTRL+1",
            "CTRL+NOT_A_KEY", "CTRL++1", "1+CTRL", "CTRL 1",
        ] {
            assert_eq!(binding_from_name(bad), None, "{bad:?} should be rejected");
        }
    }

    #[test]
    fn every_plain_key_name_is_a_plain_binding() {
        let (basic, media) = key_names_grouped();
        for name in basic.iter().chain(&media) {
            let b = binding_from_name(name).unwrap();
            assert!(b.mods.is_empty());
            assert_eq!(b.key, vk_from_name(name).unwrap());
            assert_eq!(&binding_to_name(b), name);
        }
        assert_eq!(modifier_names(), vec!["CTRL", "SHIFT", "ALT"]);
    }

    #[test]
    fn all_key_names_are_all_individually_valid() {
        let names = all_key_names();
        assert!(names.len() > 50);
        for name in &names {
            assert!(vk_from_name(name).is_some(), "{name} did not round-trip");
        }
    }
}
