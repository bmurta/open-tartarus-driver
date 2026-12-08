// Key combos: one of the 20 main keys mapped to a key held together with
// Ctrl/Shift/Alt — config.toml's `key02 = "CTRL+1"`, configui's modifier
// dropdown. A plain name ("1") is just a combo with no modifiers, so every
// pre-combo config means exactly what it always did.
//
// SEMANTICS: a combo mirrors the physical key's hold, like pressing it on a
// real keyboard. Press = each modifier down (canonical order Ctrl, Shift,
// Alt), then the main key down; release = the main key up, then the
// modifiers up in reverse order. Nothing is tapped and no delays are needed:
// while the keypad key is held, the combo is held.
//
// SHARED MODIFIERS: two held keys can need the same modifier (key02 =
// CTRL+1 and key04 = CTRL+2). Releasing key02 must not let go of Ctrl while
// key04 still needs it, so ModLedger counts the holders of each modifier and
// only sends a modifier down for the first holder and up when the last one
// lets go. A plain key mapped to the very same left modifier (LCTRL / LSHIFT
// / LALT) and Hyper Shift's modifier_key mode are holders too (they send
// through here as plain bindings), so e.g. holding the Hyper Response button
// as Alt while tapping an ALT+1 key keeps Alt down until the button is let
// go. Every other key (D-pad, wheel, middle-click) still goes straight to
// crate::send_key, exactly as before.
//
// Like a real keyboard, a modifier held by one combo also applies to any
// other key pressed meanwhile (hold CTRL+1, press a plain "3" -> Ctrl+3), and
// Windows keeps one state per key, so physical modifiers on another keyboard
// mix with these.
//
// THREADING: press/release run on the Interception thread (Tartarus V2 keys,
// Hyper Shift), the Pro's analog loop and the hook fallback thread. LEDGER is
// locked across the whole decide-AND-send step, for the same reason v2keys
// locks its state across sending: otherwise two threads could interleave
// "Ctrl up" and "Ctrl down" in the wrong order and leave Ctrl stuck. Lock
// order is always v2keys::STATE -> LEDGER -> targeting::HELD, never reversed.

use crate::send_key;
use std::sync::{Mutex, MutexGuard};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_LCONTROL, VK_LMENU, VK_LSHIFT};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Ctrl,
    Shift,
    Alt,
}

impl Modifier {
    /// Canonical order: the order modifiers are pressed in and written in a
    /// combo's name ("CTRL+SHIFT+ALT+F5").
    pub const ALL: [Modifier; 3] = [Modifier::Ctrl, Modifier::Shift, Modifier::Alt];

    /// The key actually sent: always the left one, like most people press
    /// (games treat both sides the same unless told otherwise).
    pub fn vk(self) -> VIRTUAL_KEY {
        match self {
            Modifier::Ctrl => VK_LCONTROL,
            Modifier::Shift => VK_LSHIFT,
            Modifier::Alt => VK_LMENU,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Modifier::Ctrl => "CTRL",
            Modifier::Shift => "SHIFT",
            Modifier::Alt => "ALT",
        }
    }

    /// Case-insensitive; "CONTROL" is accepted as a spelling of "CTRL".
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" => Some(Modifier::Ctrl),
            "SHIFT" => Some(Modifier::Shift),
            "ALT" => Some(Modifier::Alt),
            _ => None,
        }
    }

    /// The modifier a plain key IS, if it is exactly one this module sends
    /// (left Ctrl/Shift/Alt) — such a key shares that modifier's count.
    fn for_vk(vk: VIRTUAL_KEY) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.vk() == vk)
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// A set of modifiers (any of Ctrl, Shift, Alt).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods(u8);

impl Mods {
    pub const NONE: Mods = Mods(0);

    pub fn has(self, m: Modifier) -> bool {
        self.0 & (1 << m.index()) != 0
    }

    pub fn with(self, m: Modifier) -> Mods {
        Mods(self.0 | (1 << m.index()))
    }

    #[cfg(test)]
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// In canonical order (Ctrl, Shift, Alt); `.rev()` for releasing.
    pub fn iter(self) -> impl DoubleEndedIterator<Item = Modifier> {
        Modifier::ALL.into_iter().filter(move |m| self.has(*m))
    }
}

/// What one of the 20 main keys sends: `key`, held together with `mods`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyBinding {
    pub mods: Mods,
    pub key: VIRTUAL_KEY,
}

impl KeyBinding {
    pub const fn plain(key: VIRTUAL_KEY) -> Self {
        KeyBinding { mods: Mods::NONE, key }
    }
}

/// One crate::send_key call to make, in order: (key, key_up).
pub(crate) type KeySend = (VIRTUAL_KEY, bool);

/// The pure modifier-count state machine. Never sends anything itself.
pub(crate) struct ModLedger {
    holders: [u32; Modifier::ALL.len()],
}

impl ModLedger {
    pub(crate) const fn new() -> Self {
        ModLedger { holders: [0; Modifier::ALL.len()] }
    }

    fn hold(&mut self, m: Modifier, out: &mut Vec<KeySend>) {
        let count = &mut self.holders[m.index()];
        if *count == 0 {
            out.push((m.vk(), false));
        }
        *count += 1;
    }

    fn let_go(&mut self, m: Modifier, out: &mut Vec<KeySend>) {
        let count = &mut self.holders[m.index()];
        match *count {
            // A release with no recorded holder (shouldn't happen): send the
            // key-up anyway, as every release did before combos existed —
            // an extra key-up is harmless, a missing one leaves a key stuck.
            0 => out.push((m.vk(), true)),
            1 => {
                *count = 0;
                out.push((m.vk(), true));
            }
            _ => *count -= 1,
        }
    }

    pub(crate) fn press(&mut self, b: KeyBinding) -> Vec<KeySend> {
        let mut out = Vec::new();
        for m in b.mods.iter() {
            self.hold(m, &mut out);
        }
        match Modifier::for_vk(b.key) {
            Some(m) => self.hold(m, &mut out),
            None => out.push((b.key, false)),
        }
        out
    }

    pub(crate) fn release(&mut self, b: KeyBinding) -> Vec<KeySend> {
        let mut out = Vec::new();
        match Modifier::for_vk(b.key) {
            Some(m) => self.let_go(m, &mut out),
            None => out.push((b.key, true)),
        }
        for m in b.mods.iter().rev() {
            self.let_go(m, &mut out);
        }
        out
    }

    /// Lets go of every modifier still held, whoever holds it.
    pub(crate) fn release_all(&mut self) -> Vec<KeySend> {
        let mut out = Vec::new();
        for m in Modifier::ALL.into_iter().rev() {
            if std::mem::take(&mut self.holders[m.index()]) > 0 {
                out.push((m.vk(), true));
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Process-wide instance + the sending side
// ---------------------------------------------------------------------------

static LEDGER: Mutex<ModLedger> = Mutex::new(ModLedger::new());

// A poisoned lock (a panic elsewhere while it was held) must not stop a
// release from going out — recover the state instead.
fn lock_ledger() -> MutexGuard<'static, ModLedger> {
    LEDGER.lock().unwrap_or_else(|e| e.into_inner())
}

fn run(step: impl FnOnce(&mut ModLedger) -> Vec<KeySend>) {
    let mut ledger = lock_ledger();
    for (vk, key_up) in step(&mut ledger) {
        send_key(vk, key_up);
    }
}

/// Presses a binding: its modifiers (those not already held), then its key.
pub fn press(b: KeyBinding) {
    run(|l| l.press(b));
}

/// Releases a binding: its key, then its modifiers no other key still holds.
pub fn release(b: KeyBinding) {
    run(|l| l.release(b));
}

pub fn send(b: KeyBinding, key_up: bool) {
    if key_up { release(b) } else { press(b) }
}

/// Shutdown safety net: lets go of any modifier still held.
pub fn release_all() {
    run(ModLedger::release_all);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: VIRTUAL_KEY = VIRTUAL_KEY(0x31);
    const TWO: VIRTUAL_KEY = VIRTUAL_KEY(0x32);
    const DOWN: bool = false;
    const UP: bool = true;

    fn combo(mods: &[Modifier], key: VIRTUAL_KEY) -> KeyBinding {
        KeyBinding { mods: mods.iter().fold(Mods::NONE, |acc, m| acc.with(*m)), key }
    }

    #[test]
    fn a_plain_key_is_sent_as_is() {
        let mut l = ModLedger::new();
        assert_eq!(l.press(KeyBinding::plain(ONE)), vec![(ONE, DOWN)]);
        assert_eq!(l.release(KeyBinding::plain(ONE)), vec![(ONE, UP)]);
    }

    #[test]
    fn a_combo_presses_modifiers_first_and_releases_them_last() {
        let mut l = ModLedger::new();
        let b = combo(&[Modifier::Alt, Modifier::Ctrl], ONE);
        assert_eq!(l.press(b), vec![(VK_LCONTROL, DOWN), (VK_LMENU, DOWN), (ONE, DOWN)]);
        assert_eq!(l.release(b), vec![(ONE, UP), (VK_LMENU, UP), (VK_LCONTROL, UP)]);
        assert_eq!(l.release_all(), vec![]);
    }

    #[test]
    fn a_shared_modifier_stays_down_until_its_last_holder_lets_go() {
        let mut l = ModLedger::new();
        let ctrl1 = combo(&[Modifier::Ctrl], ONE);
        let ctrl_shift2 = combo(&[Modifier::Ctrl, Modifier::Shift], TWO);
        assert_eq!(l.press(ctrl1), vec![(VK_LCONTROL, DOWN), (ONE, DOWN)]);
        assert_eq!(l.press(ctrl_shift2), vec![(VK_LSHIFT, DOWN), (TWO, DOWN)]);
        // Ctrl is still needed by the second key.
        assert_eq!(l.release(ctrl1), vec![(ONE, UP)]);
        assert_eq!(l.release(ctrl_shift2), vec![(TWO, UP), (VK_LSHIFT, UP), (VK_LCONTROL, UP)]);
    }

    #[test]
    fn a_plain_modifier_key_shares_the_count() {
        // e.g. Hyper Shift's modifier_key = LALT held while an ALT+1 key is
        // tapped: Alt must stay down for the button.
        let mut l = ModLedger::new();
        let alt_button = KeyBinding::plain(VK_LMENU);
        let alt1 = combo(&[Modifier::Alt], ONE);
        assert_eq!(l.press(alt_button), vec![(VK_LMENU, DOWN)]);
        assert_eq!(l.press(alt1), vec![(ONE, DOWN)]);
        assert_eq!(l.release(alt1), vec![(ONE, UP)]);
        assert_eq!(l.release(alt_button), vec![(VK_LMENU, UP)]);

        // The right-hand modifiers are separate keys, never counted.
        let rctrl = KeyBinding::plain(VIRTUAL_KEY(0xA3));
        assert_eq!(l.press(rctrl), vec![(VIRTUAL_KEY(0xA3), DOWN)]);
        assert_eq!(l.release(rctrl), vec![(VIRTUAL_KEY(0xA3), UP)]);
    }

    #[test]
    fn a_stray_release_still_sends_the_key_up() {
        let mut l = ModLedger::new();
        assert_eq!(l.release(combo(&[Modifier::Shift], ONE)), vec![(ONE, UP), (VK_LSHIFT, UP)]);
        // ...and leaves no negative count behind.
        assert_eq!(l.press(combo(&[Modifier::Shift], ONE)), vec![(VK_LSHIFT, DOWN), (ONE, DOWN)]);
    }

    #[test]
    fn release_all_lets_go_of_every_held_modifier_once() {
        let mut l = ModLedger::new();
        l.press(combo(&[Modifier::Ctrl, Modifier::Alt], ONE));
        l.press(combo(&[Modifier::Ctrl], TWO));
        assert_eq!(l.release_all(), vec![(VK_LMENU, UP), (VK_LCONTROL, UP)]);
        assert_eq!(l.release_all(), vec![]);
        // Counting starts over cleanly afterwards.
        assert_eq!(l.press(combo(&[Modifier::Ctrl], ONE)), vec![(VK_LCONTROL, DOWN), (ONE, DOWN)]);
    }

    #[test]
    fn modifier_names_and_order() {
        assert_eq!(Modifier::from_name("ctrl"), Some(Modifier::Ctrl));
        assert_eq!(Modifier::from_name(" Control "), Some(Modifier::Ctrl));
        assert_eq!(Modifier::from_name("SHIFT"), Some(Modifier::Shift));
        assert_eq!(Modifier::from_name("alt"), Some(Modifier::Alt));
        assert_eq!(Modifier::from_name("LCTRL"), None);
        assert_eq!(Modifier::from_name("WIN"), None);
        let all = Mods::NONE.with(Modifier::Alt).with(Modifier::Shift).with(Modifier::Ctrl);
        assert_eq!(all.iter().collect::<Vec<_>>(), Modifier::ALL.to_vec());
        assert!(Mods::NONE.is_empty() && !all.is_empty());
    }
}
