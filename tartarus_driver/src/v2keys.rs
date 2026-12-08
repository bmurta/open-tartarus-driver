// ===========================================================================
// Tartarus V2: remapping the 20 digital main keys (via Interception)
// ===========================================================================
//
// The Tartarus V2 has the same 20-key layout as the Pro, but its keys are
// plain digital switches with no analog depth stream at all (see device.rs).
// With Synapse closed it is just a USB keyboard typing its onboard defaults
// (Razer's Tartarus V2 master guide):
//
//   key01..05 = 1 2 3 4 5          key06..10 = Tab Q W E R
//   key11..15 = CapsLock A S D F   key16..19 = LShift Z X C
//   key20 (thumb spacebar) = Space
//
// So the only device-aware place these keys can be remapped is the same one
// the D-pad already uses: the Interception kernel driver (dpad.rs). dpad.rs
// recognizes a V2 stroke whose scancode is in SCANCODES below, suppresses the
// original stroke, and hands the press/release edge to on_key_event(), which
// decides what (if anything) to send via combo.rs (a plain key, or a combo
// like "CTRL+1" — then crate::send_key) — using config.toml's [keys] layers,
// the exact same keymap the Pro's analog path uses.
//
// SEMANTICS (deliberately mirrors the Pro's analog path — process_key_depths
// and force_keyup_on_layer_change in main.rs — so a config.toml behaves the
// same on either model):
//   - DOWN while not held: press the current layer's binding (key + any
//     combo modifiers) and RECORD it.
//   - DOWN while already held: swallowed, nothing sent. This is either
//     Windows' typematic auto-repeat (kbdhid generates repeat make codes
//     below Interception) or the same physical press arriving a second time
//     through the V2's other keyboard collection (MI_00 boot keyboard and
//     MI_01 Col01 are separate Interception devices, and a key can arrive
//     through either). The Pro sends exactly one DOWN per physical press, so
//     the V2 must too — a remapped key must not auto-repeat on its own.
//   - UP: release the RECORDED binding (the one the key was pressed with), even if
//     the layer changed while it was held. UP while not held is swallowed
//     (the duplicate from the second collection, or a key already released
//     by a config reload).
//   - A key held when Hyper Shift engages keeps its VK for the rest of that
//     hold (no release on the Default -> Layer1 edge; see the comment on
//     force_keyup_on_layer_change for why releasing there was a regression).
//   - On the transition BACK to Default (prev != 0 && new == 0): force-release
//     every held key, then immediately re-press any key that is still
//     physically held with its Default-layer VK. The re-press is what the
//     Pro does implicitly — its next analog report (~1ms later) still shows
//     the key past t_on with nothing logically down, so process_key_depths
//     presses it fresh under Default. The V2 has no "next report" (a digital
//     key only reports edges, and typematic repeat only ever repeats the LAST
//     key pressed), so without the explicit re-press a key held across the
//     Hyper Shift release would silently go dead until pressed again.
//   - release_all() (config reload) / shutdown(): release everything.
//
// THREADING: on_key_event and sync_layer run on the Interception thread;
// release_all/shutdown/sync_layer also run on main.rs's driver loop. All of
// them lock STATE for the whole decide-AND-send step. Sending inside the
// lock is the point: if the lock were dropped between deciding "press X" and
// calling SendInput, a concurrent release_all could send X's KeyUp first and
// the late KeyDown would leave X stuck down on the OS. Logging happens after
// the lock is released (println! is cheap, but there is no reason to hold
// the lock across it). The decision logic itself is the pure V2KeyState
// struct below, which returns Actions instead of sending anything, so it is
// unit-testable without SendInput.

use crate::combo::{self, KeyBinding};
use crate::hypershift::CURRENT_LAYER;
use crate::vkname::binding_to_name;
use crate::{cfg, println, MAX_LAYERS, NUM_KEYS};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

// The V2's onboard-default scancodes, PC/XT set 1, NON-extended (no E0
// prefix), indexed by key number - 1: SCANCODES[i] is what key(i+1) sends.
// The order follows the master guide's key numbering above, so index i is
// the same "key(i+1)" index config.toml's [keys] tables and the Pro's analog
// report use. LShift (0x2A) is key16 — only in its NON-E0 form; the
// E0-prefixed 0x2A is a "fake shift" some stacks emit around extended keys,
// which dpad.rs suppresses separately.
/// The Tartarus V2 has 20 keys; the keymaps have room for more (NUM_KEYS,
/// for the Tartarus V2 Pro), which simply never get a V2 key event.
pub(crate) const V2_KEYS: usize = 20;

pub(crate) const SCANCODES: [u16; V2_KEYS] = [
    0x02, 0x03, 0x04, 0x05, 0x06, // key01..05: 1 2 3 4 5
    0x0F, 0x10, 0x11, 0x12, 0x13, // key06..10: Tab Q W E R
    0x3A, 0x1E, 0x1F, 0x20, 0x21, // key11..15: CapsLock A S D F
    0x2A, 0x2C, 0x2D, 0x2E, // key16..19: LShift Z X C
    0x39, // key20 (thumb): Space
];

/// key index (0..V2_KEYS) for a non-E0 V2 scancode, or None if it is not
/// one of the 20 main keys (callers must then fail open and forward it).
pub(crate) fn key_index_for_scancode(scancode: u16) -> Option<usize> {
    SCANCODES.iter().position(|&s| s == scancode)
}

type Layers = [[KeyBinding; NUM_KEYS]; MAX_LAYERS];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PressReason {
    /// An actual physical press.
    Physical,
    /// Still physically held after the forced release on returning to
    /// Default — re-pressed with its Default-layer VK (see the module doc).
    StillHeldAfterReturnToDefault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReleaseReason {
    /// An actual physical release.
    Physical,
    /// Hyper Shift returned to Default while the key was held.
    ReturnedToDefault,
    /// release_all(): config reload or driver shutdown.
    Reset,
}

/// One binding press/release (combo::press/release) the caller must
/// perform, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Press {
        idx: usize,
        binding: KeyBinding,
        layer: usize,
        reason: PressReason,
    },
    Release {
        idx: usize,
        binding: KeyBinding,
        reason: ReleaseReason,
    },
}

/// The pure V2 key state machine. Never sends anything itself.
pub(crate) struct V2KeyState {
    // Some(binding) = logically down, holding the binding actually pressed
    // (same convention as run_driver's `pressed` for the Pro).
    held: [Option<KeyBinding>; NUM_KEYS],
    // The Hyper Shift layer last seen, to detect the return-to-Default edge.
    last_layer: usize,
    // Set by shutdown(): every later event is swallowed, so a key pressed in
    // the last milliseconds before process exit can't be left stuck down.
    closed: bool,
}

impl V2KeyState {
    pub(crate) const fn new() -> Self {
        V2KeyState {
            held: [None; NUM_KEYS],
            last_layer: 0,
            closed: false,
        }
    }

    /// Feeds the current Hyper Shift layer. Only the transition back to
    /// Default (from any other layer) produces actions: release every held
    /// key, then re-press each with its Default VK (it is still physically
    /// held — every Some in `held` is a press whose UP hasn't arrived).
    pub(crate) fn observe_layer(&mut self, layer: usize, layers: &Layers) -> Vec<Action> {
        self.observe_layer_skipping(layer, layers, None)
    }

    // `no_repress`: a key whose physical UP is the very event being handled
    // (see key_event) — it must be released, but re-pressing it would type a
    // spurious Default-layer tap for a key the user just let go of.
    fn observe_layer_skipping(&mut self, layer: usize, layers: &Layers, no_repress: Option<usize>) -> Vec<Action> {
        let prev = std::mem::replace(&mut self.last_layer, layer);
        let mut actions = Vec::new();
        if self.closed || !(prev != 0 && layer == 0) {
            return actions;
        }
        // All releases first, then all re-presses — the same order the Pro
        // produces (force_keyup_on_layer_change's loop, then the next
        // report's process_key_depths loop).
        let mut still_held = [false; NUM_KEYS];
        for (idx, slot) in self.held.iter_mut().enumerate() {
            if let Some(binding) = slot.take() {
                actions.push(Action::Release { idx, binding, reason: ReleaseReason::ReturnedToDefault });
                still_held[idx] = no_repress != Some(idx);
            }
        }
        for (idx, &held) in still_held.iter().enumerate() {
            if held {
                let binding = layers[0][idx];
                self.held[idx] = Some(binding);
                actions.push(Action::Press { idx, binding, layer: 0, reason: PressReason::StillHeldAfterReturnToDefault });
            }
        }
        actions
    }

    /// One physical edge of key `idx` (0-based), with `layer` the Hyper
    /// Shift layer at this moment. Layer changes are observed first, exactly
    /// like the Pro's loop handles the layer edge before that iteration's
    /// report.
    pub(crate) fn key_event(&mut self, idx: usize, key_up: bool, layer: usize, layers: &Layers) -> Vec<Action> {
        if self.closed || idx >= NUM_KEYS {
            return Vec::new();
        }
        let layer = layer.min(MAX_LAYERS - 1);
        let mut actions = self.observe_layer_skipping(layer, layers, key_up.then_some(idx));
        if key_up {
            if let Some(binding) = self.held[idx].take() {
                actions.push(Action::Release { idx, binding, reason: ReleaseReason::Physical });
            }
            // else: UP while not held -> swallowed (see module doc).
        } else if self.held[idx].is_none() {
            let binding = layers[layer][idx];
            self.held[idx] = Some(binding);
            actions.push(Action::Press { idx, binding, layer, reason: PressReason::Physical });
        }
        // else: DOWN while held (typematic repeat / second collection) ->
        // swallowed.
        actions
    }

    /// Releases every held key. `layer` becomes the new baseline, so a
    /// reload that also resets CURRENT_LAYER to 0 isn't later mistaken for a
    /// return-to-Default edge.
    pub(crate) fn release_all(&mut self, layer: usize) -> Vec<Action> {
        self.last_layer = layer;
        self.held
            .iter_mut()
            .enumerate()
            .filter_map(|(idx, slot)| slot.take().map(|binding| Action::Release { idx, binding, reason: ReleaseReason::Reset }))
            .collect()
    }

    /// release_all(), then ignore everything from now on.
    pub(crate) fn shutdown(&mut self) -> Vec<Action> {
        let actions = self.release_all(self.last_layer);
        self.closed = true;
        actions
    }
}

// ---------------------------------------------------------------------------
// Process-wide instance + the sending side
// ---------------------------------------------------------------------------

static STATE: Mutex<V2KeyState> = Mutex::new(V2KeyState::new());

// Time base for the `[t=...]` log prefix, shared with main.rs's analog log
// lines (run_driver calls set_epoch with its own `start` before spawning the
// Interception thread). Falls back to "first use" if never set (emulate).
static EPOCH: OnceLock<Instant> = OnceLock::new();

pub fn set_epoch(start: Instant) {
    let _ = EPOCH.set(start);
}

// A poisoned lock (a panic elsewhere while it was held) must not stop
// release_all/shutdown from releasing keys — recover the state instead.
fn lock_state() -> MutexGuard<'static, V2KeyState> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// Read UNDER the STATE lock by every caller below, so the layer each call
// observes is never staler than the one a concurrent caller already fed in
// (otherwise main.rs's loop could feed an old "0" after the Interception
// thread had already moved to Layer1, faking a return-to-Default).
fn current_layer() -> usize {
    (CURRENT_LAYER.load(Ordering::SeqCst) as usize).min(MAX_LAYERS - 1)
}

fn perform(actions: &[Action]) {
    for action in actions {
        match *action {
            Action::Press { binding, .. } => combo::press(binding),
            Action::Release { binding, .. } => combo::release(binding),
        }
    }
}

fn log_actions(actions: &[Action]) {
    let t = EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64();
    for action in actions {
        match *action {
            Action::Press { idx, binding, layer, reason } => {
                let note = match reason {
                    PressReason::Physical => "",
                    PressReason::StillHeldAfterReturnToDefault => ", re-pressed: still held after Hyper Shift returned to Default",
                };
                println!(
                    "[t={t:>8.3}s] key{:02} DOWN (V2, layer={}{note}) -> {}",
                    idx + 1,
                    crate::layer_name(layer),
                    binding_to_name(binding)
                );
            }
            Action::Release { idx, binding, reason } => {
                let note = match reason {
                    ReleaseReason::Physical => "",
                    ReleaseReason::ReturnedToDefault => ", forced: Hyper Shift returned to Default",
                    ReleaseReason::Reset => ", forced: config reload/shutdown",
                };
                println!("[t={t:>8.3}s] key{:02} UP   (V2{note}) -> {}", idx + 1, binding_to_name(binding));
            }
        }
    }
}

fn run(step: impl FnOnce(&mut V2KeyState) -> Vec<Action>) {
    let actions = {
        let mut state = lock_state();
        let actions = step(&mut state);
        perform(&actions);
        actions
    };
    log_actions(&actions);
}

/// A V2 main-key stroke from dpad.rs's Interception thread (the original
/// stroke has already been suppressed there).
pub fn on_key_event(idx: usize, key_up: bool) {
    let config = cfg();
    run(|state| state.key_event(idx, key_up, current_layer(), &config.analog.layers));
}

/// Lets the state machine see the current Hyper Shift layer right away —
/// called after every Hyper Shift edge (dpad.rs) and whenever main.rs's loop
/// notices a layer change — so returning to Default releases held keys
/// immediately rather than on the next V2 key event.
pub fn sync_layer() {
    let config = cfg();
    run(|state| state.observe_layer(current_layer(), &config.analog.layers));
}

/// Config reload: release every held V2 key (its meaning may have changed).
pub fn release_all() {
    run(|state| state.release_all(current_layer()));
}

/// Driver shutdown: release every held V2 key and ignore any later event.
pub fn shutdown() {
    run(V2KeyState::shutdown);
}

#[cfg(test)]
mod tests {
    use super::*;
    use interception::ScanCode;

    fn layers() -> Layers {
        crate::config::DriverConfig::defaults().analog.layers
    }

    fn press(idx: usize, layer: usize, reason: PressReason) -> Action {
        Action::Press { idx, binding: layers()[layer][idx], layer, reason }
    }

    fn release(idx: usize, layer_pressed_with: usize, reason: ReleaseReason) -> Action {
        Action::Release { idx, binding: layers()[layer_pressed_with][idx], reason }
    }

    #[test]
    fn scancode_table_matches_the_v2_master_guide() {
        // The guide's onboard defaults, in key01..key20 order.
        let guide = [
            ScanCode::Num1,
            ScanCode::Num2,
            ScanCode::Num3,
            ScanCode::Num4,
            ScanCode::Num5,
            ScanCode::Tab,
            ScanCode::Q,
            ScanCode::W,
            ScanCode::E,
            ScanCode::R,
            ScanCode::CapsLock,
            ScanCode::A,
            ScanCode::S,
            ScanCode::D,
            ScanCode::F,
            ScanCode::LeftShift,
            ScanCode::Z,
            ScanCode::X,
            ScanCode::C,
            ScanCode::Space,
        ];
        assert_eq!(guide.len(), V2_KEYS);
        for (idx, code) in guide.iter().enumerate() {
            assert_eq!(SCANCODES[idx], *code as u16, "key{:02}", idx + 1);
            assert_eq!(key_index_for_scancode(*code as u16), Some(idx));
        }
        // Exactly 20 unique scancodes covering every index 0..19.
        let mut sorted = SCANCODES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), V2_KEYS);
        let mut seen = [false; V2_KEYS];
        for code in SCANCODES {
            seen[key_index_for_scancode(code).unwrap()] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn unknown_scancodes_are_not_main_keys() {
        for code in [
            ScanCode::Esc,       // also what the interception crate maps unknown codes to
            ScanCode::LeftAlt,   // Hyperesponse -> Hyper Shift, never a main key
            ScanCode::Numpad8,   // D-pad up's base code
            ScanCode::RightShift,
            ScanCode::Num6,
            ScanCode::V,
        ] {
            assert_eq!(key_index_for_scancode(code as u16), None, "{code:?}");
        }
    }

    #[test]
    fn press_then_release_sends_one_down_and_one_up() {
        let mut s = V2KeyState::new();
        assert_eq!(s.key_event(6, false, 0, &layers()), vec![press(6, 0, PressReason::Physical)]);
        assert_eq!(s.key_event(6, true, 0, &layers()), vec![release(6, 0, ReleaseReason::Physical)]);
        // UP while not held -> swallowed.
        assert_eq!(s.key_event(6, true, 0, &layers()), vec![]);
    }

    #[test]
    fn typematic_repeat_is_swallowed() {
        let mut s = V2KeyState::new();
        assert_eq!(s.key_event(0, false, 0, &layers()).len(), 1);
        for _ in 0..10 {
            assert_eq!(s.key_event(0, false, 0, &layers()), vec![]);
        }
        assert_eq!(s.key_event(0, true, 0, &layers()), vec![release(0, 0, ReleaseReason::Physical)]);
    }

    #[test]
    fn duplicate_edges_from_the_second_keyboard_collection_are_swallowed() {
        // Same physical press delivered via MI_00 and MI_01: DOWN DOWN UP UP.
        let mut s = V2KeyState::new();
        let all: Vec<Action> = [false, false, true, true]
            .into_iter()
            .flat_map(|up| s.key_event(19, up, 0, &layers()))
            .collect();
        assert_eq!(all, vec![press(19, 0, PressReason::Physical), release(19, 0, ReleaseReason::Physical)]);
    }

    #[test]
    fn held_key_keeps_its_vk_when_hyper_shift_engages() {
        let mut s = V2KeyState::new();
        s.key_event(4, false, 0, &layers());
        // Default -> Layer1: nothing is released or re-pressed.
        assert_eq!(s.observe_layer(1, &layers()), vec![]);
        // A key pressed now uses Layer1...
        assert_eq!(s.key_event(5, false, 1, &layers()), vec![press(5, 1, PressReason::Physical)]);
        // ...while the one held from before still releases its Default VK.
        assert_eq!(s.key_event(4, true, 1, &layers()), vec![release(4, 0, ReleaseReason::Physical)]);
        // Layer1 -> Layer2 (toggle mode) is not a return to Default either.
        assert_eq!(s.observe_layer(2, &layers()), vec![]);
        assert_eq!(s.key_event(5, true, 2, &layers()), vec![release(5, 1, ReleaseReason::Physical)]);
    }

    #[test]
    fn return_to_default_force_releases_then_represses_still_held_keys() {
        let mut s = V2KeyState::new();
        s.observe_layer(1, &layers());
        s.key_event(2, false, 1, &layers());
        s.key_event(9, false, 1, &layers());
        assert_eq!(
            s.observe_layer(0, &layers()),
            vec![
                release(2, 1, ReleaseReason::ReturnedToDefault),
                release(9, 1, ReleaseReason::ReturnedToDefault),
                press(2, 0, PressReason::StillHeldAfterReturnToDefault),
                press(9, 0, PressReason::StillHeldAfterReturnToDefault),
            ]
        );
        // Observing Default again is inert.
        assert_eq!(s.observe_layer(0, &layers()), vec![]);
        // The physical release now releases the re-pressed Default VK.
        assert_eq!(s.key_event(2, true, 0, &layers()), vec![release(2, 0, ReleaseReason::Physical)]);
        // Nothing held -> returning to Default is a no-op.
        let mut idle = V2KeyState::new();
        idle.observe_layer(1, &layers());
        assert_eq!(idle.observe_layer(0, &layers()), vec![]);
    }

    #[test]
    fn return_to_default_seen_on_a_keys_own_release_does_not_retype_it() {
        // If the first thing observed after the layer returned to Default is
        // the held key's own UP, it is released once and NOT re-pressed.
        let mut s = V2KeyState::new();
        s.observe_layer(1, &layers());
        s.key_event(3, false, 1, &layers());
        s.key_event(7, false, 1, &layers());
        assert_eq!(
            s.key_event(3, true, 0, &layers()),
            vec![
                release(3, 1, ReleaseReason::ReturnedToDefault),
                release(7, 1, ReleaseReason::ReturnedToDefault),
                press(7, 0, PressReason::StillHeldAfterReturnToDefault),
            ]
        );
    }

    #[test]
    fn release_all_resets_and_shutdown_closes() {
        let mut s = V2KeyState::new();
        s.key_event(0, false, 0, &layers());
        s.key_event(1, false, 0, &layers());
        assert_eq!(
            s.release_all(0),
            vec![release(0, 0, ReleaseReason::Reset), release(1, 0, ReleaseReason::Reset)]
        );
        // The physical UP that follows a reload is swallowed...
        assert_eq!(s.key_event(0, true, 0, &layers()), vec![]);
        // ...and a fresh press works normally.
        assert_eq!(s.key_event(0, false, 0, &layers()), vec![press(0, 0, PressReason::Physical)]);
        // release_all's layer becomes the baseline: no fake return-to-Default.
        s.observe_layer(1, &layers());
        s.release_all(0);
        assert_eq!(s.observe_layer(0, &layers()), vec![]);

        s.key_event(5, false, 0, &layers());
        assert_eq!(s.shutdown(), vec![release(5, 0, ReleaseReason::Reset)]);
        assert_eq!(s.key_event(6, false, 0, &layers()), vec![]);
        assert_eq!(s.observe_layer(0, &layers()), vec![]);
    }

    #[test]
    fn combos_are_recorded_and_released_whole_across_a_layer_change() {
        let combo = |name| crate::vkname::binding_from_name(name).unwrap();
        let mut custom = layers();
        custom[0][1] = combo("CTRL+1");
        custom[1][1] = combo("SHIFT+ALT+F1");
        let mut s = V2KeyState::new();
        s.observe_layer(1, &custom);
        assert_eq!(
            s.key_event(1, false, 1, &custom),
            vec![Action::Press { idx: 1, binding: combo("SHIFT+ALT+F1"), layer: 1, reason: PressReason::Physical }]
        );
        // Back to Default while held: the Layer1 combo is released as a
        // whole, then the key is re-pressed as its Default combo.
        assert_eq!(
            s.observe_layer(0, &custom),
            vec![
                Action::Release { idx: 1, binding: combo("SHIFT+ALT+F1"), reason: ReleaseReason::ReturnedToDefault },
                Action::Press {
                    idx: 1,
                    binding: combo("CTRL+1"),
                    layer: 0,
                    reason: PressReason::StillHeldAfterReturnToDefault
                },
            ]
        );
        assert_eq!(
            s.key_event(1, true, 0, &custom),
            vec![Action::Release { idx: 1, binding: combo("CTRL+1"), reason: ReleaseReason::Physical }]
        );
    }

    #[test]
    fn out_of_range_inputs_are_ignored_or_clamped() {
        let mut s = V2KeyState::new();
        assert_eq!(s.key_event(NUM_KEYS, false, 0, &layers()), vec![]);
        // A layer beyond MAX_LAYERS can't index out of bounds.
        assert_eq!(s.key_event(0, false, 99, &layers()), vec![press(0, MAX_LAYERS - 1, PressReason::Physical)]);
    }
}
