// ===========================================================================
// D-pad / scroll-wheel / wheel-click remap via the Interception kernel driver
// ===========================================================================
//
// The Tartarus Pro's 8-way D-pad sends plain arrow keys through an
// OS-reserved boot keyboard collection, its scroll wheel sends a standard
// mouse wheel, and the wheel-click sends a standard middle mouse button
// (confirmed empirically with Synapse fully closed — onboard bindings).
//
// PREVIOUS APPROACH AND WHY IT WAS REPLACED (2026-07-20): the original
// implementation used a Raw Input sink (WM_INPUT, for device identification)
// plus WH_KEYBOARD_LL / WH_MOUSE_LL low-level hooks (for suppression, since
// Raw Input cannot block an event from reaching other applications). This
// worked perfectly for the wheel/middle-click path, confirmed on real
// hardware with zero double input. It could NOT be made to fully work for
// the D-pad arrow-key path: real-hardware testing proved WH_KEYBOARD_LL
// always fires strictly before the matching WM_INPUT can be processed, even
// on the same thread with zero cross-thread latency — this is Windows' own
// low-level-hook-precedes-queued-message ordering, not a timing bug, and no
// amount of thread/queue restructuring could change it (see git history for
// the full verdict-queue design this replaces). That ordering guarantee is a
// structural property of user-mode Win32 APIs; the only way around it is a
// component that sits BELOW both hooks and Raw Input in the HID stack — a
// kernel-mode filter driver. Razer Synapse itself solves the identical
// problem with its own kernel driver (RzFilter.sys).
//
// NEW APPROACH: the Interception driver (github.com/oblitum/Interception,
// third-party, MUST be installed separately by a human with admin rights —
// see README.md "Known limitation / extra setup step" for the install steps) intercepts every
// keyboard/mouse event in kernel mode before Windows delivers it anywhere.
// Our code (via the `interception` Rust crate, a safe wrapper over the
// `interception-sys` FFI bindings) does exactly what the official samples
// (samples/hardwareid, samples/x2y in the upstream repo) do:
//   1. Open one InterceptionContext and set a broad filter capturing every
//      keyboard down/up/E0/E1 event and the mouse wheel/middle-button
//      events — NOT identified by device yet; filtering by hardware id has
//      to happen per-event because the driver's filter predicate only ever
//      receives a small stable per-session device index, not device info.
//   2. Block in ctx.wait()/ctx.receive() for the next captured stroke.
//   3. Look up (and cache) that device's hardware id string via
//      ctx.get_hardware_id() and classify it with device::model_from_hwid
//      (VID_1532 + the PID of the Tartarus Pro or V2 — the same substring
//      check the old raw_input_device_is_tartarus used on the Raw Input
//      device path, just generalized to both models).
//   4. Tartarus-confirmed events: do NOT forward the original stroke (this
//      is what "receive but don't send" means with this driver — dropping
//      it here is a real, unconditional, kernel-level suppression, unlike
//      the old best-effort hook race) and instead emit the placeholder test
//      key via the existing SendInput-based send_key()/dpad_send_test_key()
//      helpers, exactly as before. On the Tartarus V2 this also covers its
//      20 main keys: they are plain keystrokes on that model (no analog
//      stream — see device.rs), so they are suppressed here and routed to
//      v2keys.rs, which sends the configured key the same way. On the
//      Tartarus V2 Pro every keystroke (and wheel/middle-click) it sends is
//      simply dropped: its keys are read from the analog stream, but on
//      firmware 1.2 it also types its onboard keymap (W/A/S/D...).
//   5. Anything else — a different device, or a hardware id we failed to
//      read — is forwarded via ctx.send() completely unmodified. This is
//      the single fail-open point for this whole subsystem.
//
// Because receive()/send() happens synchronously in this one thread for one
// event at a time, there is no verdict queue, no cross-thread race, and no
// possibility of the old "hook fires before the sink" ordering problem: by
// construction, our code has already made its suppress/forward decision
// before the stroke can go anywhere else.
//
// FAIL-OPEN POLICY (safety-critical, unchanged from the Raw Input version):
// whenever anything is uncertain — the Interception driver isn't installed,
// context creation fails, a hardware id can't be read, the device is not a
// positively-identified Tartarus — the event is passed through unmodified.
// The worst possible failure mode is therefore "the Tartarus D-pad
// occasionally acts as plain arrow keys" (or, on the V2, "a main key types
// its onboard default"), never "the user's real keyboard/mouse stops
// working".
//
// DRIVER-NOT-INSTALLED HANDLING: interception-sys links dynamically against
// interception.dll (the driver's userland library; a different binary from
// the interception.sys kernel driver itself). Two things are needed for this
// EXE to degrade gracefully when Interception is entirely unavailable — e.g.
// on any machine (including this project's own dev/build machine) where a
// human has not yet run the Interception installer:
//   1. build.rs delay-loads interception.dll so a missing DLL cannot prevent
//      the EXE from LAUNCHING at all (Windows would otherwise refuse to
//      start the process the moment ANY statically-linked import can't be
//      resolved, before main() ever runs — taking down Phase 1/2/3 along
//      with the D-pad remap).
//   2. run_interception_thread() pre-flights interception.dll's presence
//      itself with a plain LoadLibraryW call before ever calling into the
//      interception crate. This was added after empirically verifying
//      (2026-07-20, this exact machine, no Interception installed) that
//      simply calling Interception::new() with the DLL entirely missing
//      crashes the process outright — the delay-load failure is a Windows
//      structured exception, not a Rust panic, and is NOT caught by
//      std::panic::catch_unwind. See the doc comment on
//      run_interception_thread for the full explanation.
// "Interception::new() returned None" (DLL present, but the interception.sys
// kernel driver/service itself is not installed or not running — the likely
// case once steps 1/2 above are also satisfied) is a separate, already-safe
// path: it is a normal Option, not a crash of any kind.

use crate::config::DpadKeymap;
use crate::device::{self, Model};
use crate::{cfg, eprintln, println, send_key, v2keys, vkname};
use interception::{
    is_invalid, is_keyboard, is_mouse, Device, Filter, Interception, KeyFilter, KeyState,
    MouseFilter, MouseFlags, MouseState, ScanCode, Stroke,
};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use windows::core::w;
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

// Scan codes for the arrow-key cluster. The interception crate's `ScanCode`
// enum only names the BASE (non-extended) PC/XT set — arrow keys reuse the
// same numeric codes as the numpad's 8/4/6/2 (see
// https://handmade.network/wiki/2823, cited by interception::scancode
// itself) and are distinguished from real numpad presses purely by the E0
// ("extended key") flag in KeyState. A real physical keyboard's numpad keys
// (NumLock off) also produce E0-flagged 8/4/6/2 in some configurations, but
// that keyboard is a DIFFERENT Interception device than the Tartarus, so it
// is never touched regardless — see the `model` check in
// handle_interception_keyboard.
const SCANCODE_UP: u16 = ScanCode::Numpad8 as u16;
const SCANCODE_LEFT: u16 = ScanCode::Numpad4 as u16;
const SCANCODE_RIGHT: u16 = ScanCode::Numpad6 as u16;
const SCANCODE_DOWN: u16 = ScanCode::Numpad2 as u16;

// Alt scan code (docs/DESIGN.md §6②, Hypershift). Unlike the arrow-key/numpad
// overlap above, Left Alt and Right Alt share this SAME raw code (0x38) on
// the base PC/XT set — Right Alt is just the E0-extended version of it, the
// same convention as Right Ctrl vs Left Ctrl — so no E0 check is needed
// here: either variant means "some Alt key", and the Hyper Response button
// only ever sends one specific one anyway (which one was never determined;
// treating both identically since it's harmless — see 2026-07-21 migration
// notes on handle_interception_keyboard below).
const SCANCODE_ALT: u16 = ScanCode::LeftAlt as u16;

// "Fake shift" codes: some keyboard stacks wrap extended keys (e.g. the
// arrows while NumLock is on) in E0-prefixed LShift/RShift make/break pairs
// so legacy software sees the arrow, not a numpad digit. From the Tartarus
// V2 these are pure noise once its arrows/keys are remapped — and the
// E0-flagged 0x2A must never be mistaken for the V2's key16 (plain LShift,
// non-E0 0x2A) — so they are dropped silently (see classify_v2_stroke).
const SCANCODE_FAKE_LSHIFT: u16 = ScanCode::LeftShift as u16;
const SCANCODE_FAKE_RSHIFT: u16 = ScanCode::RightShift as u16;

// NOTE on the interception crate's KeyState (v0.1.2): its E1 constant is
// declared as 3 (= UP|E0), not the driver's real INTERCEPTION_KEY_E1 bit
// (0x04), so `state.contains(KeyState::E1)` actually means "an E0 key-up".
// Never test KeyState::E1 here. (A stroke carrying the real 0x04 bit fails
// the crate's KeyState::from_bits and is dropped inside ctx.receive() before
// this code ever sees it, so "not E0" is the complete non-extended test.)

// TEST/PLACEHOLDER D-pad keymap — same throwaway style as main.rs's
// TEST_KEYMAP. The letters deliberately avoid everything TEST_KEYMAP
// ('1'..'0', 'A'..'J') and LAYER1_TEST_KEYMAP (F1..F20) already use (which
// rules out the obvious W/A/S/D set: A and D are taken), so remapped output
// is unambiguous during testing. These are the config module's built-in
// defaults for the D-pad/wheel/middle-click (see config::DriverConfig::defaults()).
pub const DPAD_ARROW_TEST_KEYMAP_LEFT: VIRTUAL_KEY = VIRTUAL_KEY(0x4B); // 'K'
pub const DPAD_ARROW_TEST_KEYMAP_UP: VIRTUAL_KEY = VIRTUAL_KEY(0x57); // 'W'
pub const DPAD_ARROW_TEST_KEYMAP_RIGHT: VIRTUAL_KEY = VIRTUAL_KEY(0x4C); // 'L'
pub const DPAD_ARROW_TEST_KEYMAP_DOWN: VIRTUAL_KEY = VIRTUAL_KEY(0x53); // 'S'
pub const WHEEL_UP_TEST_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0x4F); // wheel up -> 'O' (tap per notch)
pub const WHEEL_DOWN_TEST_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0x50); // wheel down -> 'P' (tap per notch)
pub const MIDDLE_CLICK_TEST_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0x4D); // middle click -> 'M' (held)

// Maps an arrow scan code to its configured remap key (Phase 4: from
// config.toml, or the built-in placeholder defaults if unset — see
// config/load.rs). Returns None for anything that is not one of the four arrow
// scan codes (including plain numpad presses without the E0 flag, which the
// caller filters separately).
fn dpad_arrow_test_key_for(scancode: u16, dpad: &DpadKeymap) -> Option<VIRTUAL_KEY> {
    match scancode {
        SCANCODE_LEFT => Some(dpad.left),
        SCANCODE_UP => Some(dpad.up),
        SCANCODE_RIGHT => Some(dpad.right),
        SCANCODE_DOWN => Some(dpad.down),
        _ => None,
    }
}

// What a stroke from a Tartarus V2 is, once the model-independent cases
// (Alt -> Hyper Shift, E0 arrows -> D-pad) have already been handled.
#[derive(Debug, PartialEq, Eq)]
enum V2Stroke {
    /// One of the 20 main keys (0-based index) -> v2keys, stroke suppressed.
    MainKey(usize),
    /// E0-prefixed LShift/RShift "fake shift" -> suppressed silently.
    FakeShift,
    /// Anything else -> forwarded unmodified (fail open), logged once.
    Unhandled,
}

// Pure classification, unit-testable without a live Interception context.
// `extended` = the stroke carries the E0 flag. The main keys are only ever
// matched in their non-E0 form (see v2keys::SCANCODES).
fn classify_v2_stroke(raw_code: u16, extended: bool) -> V2Stroke {
    if extended {
        if raw_code == SCANCODE_FAKE_LSHIFT || raw_code == SCANCODE_FAKE_RSHIFT {
            V2Stroke::FakeShift
        } else {
            V2Stroke::Unhandled
        }
    } else {
        match v2keys::key_index_for_scancode(raw_code) {
            Some(idx) => V2Stroke::MainKey(idx),
            None => V2Stroke::Unhandled,
        }
    }
}

// (scancode, E0) pairs from the V2 that were forwarded unhandled and already
// logged once — so an unexpected key (a firmware with different onboard
// defaults, say) is discoverable in run.log without flooding it on every
// keystroke/auto-repeat.
static V2_UNHANDLED_LOGGED: LazyLock<Mutex<HashSet<(u16, bool)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

// (scancode, E0) pairs typed by the Tartarus V2 Pro itself that were
// blocked and already logged once (see handle_interception_keyboard).
static V2PRO_BLOCKED_LOGGED: LazyLock<Mutex<HashSet<(u16, bool)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

// Remapped keys currently held down (D-pad arrows / middle-click), so
// main.rs's run_driver can force-release them at shutdown exactly like the
// analog keys.
static DPAD_HELD_TEST_KEYS: Mutex<Vec<VIRTUAL_KEY>> = Mutex::new(Vec::new());

// Interception device index -> which Tartarus model it belongs to (None =
// some other device, never touched). Classified with
// device::model_from_hwid: VID+PID only (no MI_xx), since every collection
// of the physical device is ours — on the V2 that matters, because its keys
// can arrive through EITHER keyboard collection (MI_00 boot keyboard or
// MI_01 Col01), each a separate Interception device. Unlike the old Raw
// Input hDevice (which Windows could recycle across an unplug, requiring an
// explicit WM_INPUT_DEVICE_CHANGE cache-clear), Interception's device
// indices are fixed virtual "slots" assigned once per driver session and
// stay associated with the same physical port for the lifetime of the OS
// session, so no invalidation logic is needed here.
static DPAD_DEVICE_CACHE: LazyLock<Mutex<HashMap<Device, Option<Model>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn dpad_send_test_key(vk: VIRTUAL_KEY, key_up: bool) {
    send_key(vk, key_up);
    let Ok(mut held) = DPAD_HELD_TEST_KEYS.lock() else {
        return;
    };
    if key_up {
        held.retain(|k| *k != vk);
    } else if !held.contains(&vk) {
        held.push(vk);
    }
}

// Shutdown safety: force-release any remapped D-pad/middle-click key still
// logically held so we never leave a stuck key on the OS (mirrors the analog
// force-release at the end of run_driver in main.rs).
pub fn release_held_dpad_test_keys() {
    let held: Vec<VIRTUAL_KEY> = match DPAD_HELD_TEST_KEYS.lock() {
        Ok(mut h) => h.drain(..).collect(),
        Err(_) => return,
    };
    for vk in held {
        send_key(vk, true);
    }
}

// Resolve (and cache) which Tartarus model, if any, an Interception device
// index belongs to. Any lookup failure -> None (fail open: treated as not a
// Tartarus) and NOT cached, so a transient error can never permanently
// misclassify a device.
fn interception_device_model(ctx: &Interception, device: Device) -> Option<Model> {
    if is_invalid(device) {
        return None;
    }
    if let Ok(cache) = DPAD_DEVICE_CACHE.lock()
        && let Some(known) = cache.get(&device)
    {
        return *known;
    }
    let name = hardware_id(ctx, device)?; // fail open: cannot read hardware id
    let model = device::model_from_hwid(&name);
    // Only log the actual hardware id string for the positively-identified
    // Tartarus: other devices' VID/PID/GUID paths are the user's unrelated
    // keyboards/mice and have no reason to be recorded, even to a local,
    // gitignored log file.
    match model {
        Some(Model::Pro) => println!(
            "[dpad] Interception device {device} hardware id: {name} -> \
             TARTARUS (Tartarus Pro; D-pad/wheel/middle-click events will be remapped)"
        ),
        Some(Model::V2) => println!(
            "[dpad] Interception device {device} hardware id: {name} -> \
             TARTARUS (Tartarus V2; its 20 main keys and D-pad/wheel/middle-click events will be \
             remapped)"
        ),
        Some(Model::V2Pro) => println!(
            "[dpad] Interception device {device} hardware id: {name} -> \
             TARTARUS (Tartarus V2 Pro; the keystrokes it types itself — its onboard keymap — are \
             blocked)"
        ),
        None => println!("[dpad] Interception device {device} -> other device (never touched)"),
    }
    if let Ok(mut cache) = DPAD_DEVICE_CACHE.lock() {
        cache.insert(device, model);
    }
    model
}

// An Interception device's hardware id (a NUL-separated UTF-16LE
// multi-string, decoded as is). None if it can't be read or came back
// truncated.
fn hardware_id(ctx: &Interception, device: Device) -> Option<String> {
    // Windows device instance id strings are well under this length; sized
    // generously (matches the upstream samples/hardwareid.cpp sample's
    // 500-wchar_t / 1000-byte buffer).
    let mut buf = [0u8; 2048];
    let written = ctx.get_hardware_id(device, &mut buf) as usize;
    // written >= buf.len() means the id was truncated (buffer too small):
    // per the upstream sample's own check, that result must not be trusted.
    if written == 0 || written >= buf.len() {
        return None;
    }
    // Hardware id is a null-terminated UTF-16LE string (same convention as
    // the old Raw Input RIDI_DEVICENAME path).
    let words: Vec<u16> = buf[..written]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(String::from_utf16_lossy(&words).trim_end_matches('\0').to_string())
}

// Logs a blocked V2 Pro keystroke the first time each (scancode, E0) pair
// is seen, so run.log shows the keypad typing on its own without flooding.
fn log_v2pro_blocked_once(raw_code: u16, extended: bool) {
    let first_time = V2PRO_BLOCKED_LOGGED
        .lock()
        .map(|mut seen| seen.insert((raw_code, extended)))
        .unwrap_or(false);
    if first_time {
        println!(
            "[dpad] Tartarus V2 Pro typed scancode={raw_code:#04x}{} on its own (its onboard keymap) \
             — blocked; your keymap is sent from the analog keys instead (logged once per scancode)",
            if extended { " (E0)" } else { "" }
        );
    }
}

// Interception only gives a device a keyboard slot (1-10) when Windows adds
// it and a slot is free, and doesn't seem to free slots on unplug: on
// 2026-11-30, after the keypad had been replugged and firmware-updated, it
// held only mouse slots until the next reboot. Without a keyboard slot its
// onboard keystrokes can't be blocked, so say so instead of leaving W/A/S/D
// leaking with no explanation.
fn warn_if_v2pro_keyboard_unseen(ctx: &Interception) {
    let seen = (1..=10).any(|device| {
        hardware_id(ctx, device).and_then(|id| device::model_from_hwid(&id)) == Some(Model::V2Pro)
    });
    if !seen {
        eprintln!(
            "WARNING: Interception can't see the Tartarus V2 Pro's keyboard interfaces (no free \
             keyboard slot — this happens after the keypad is unplugged/replugged or updated). Until \
             you restart Windows, its keys will ALSO type the keypad's onboard keys (W/A/S/D on \
             keys 09/14/15/16, and so on) next to your keymap."
        );
    }
}

// Logs an unhandled V2 stroke the first time each (scancode, E0) pair is
// seen. The stroke itself is forwarded by the caller regardless.
fn log_v2_unhandled_once(raw_code: u16, extended: bool) {
    let first_time = V2_UNHANDLED_LOGGED
        .lock()
        .map(|mut seen| seen.insert((raw_code, extended)))
        .unwrap_or(false);
    if first_time {
        println!(
            "[dpad] Tartarus V2 sent scancode={raw_code:#04x}{} — not one of its 20 main keys, the \
             D-pad, or Hyper Shift; forwarded unmodified (logged once per scancode)",
            if extended { " (E0)" } else { "" }
        );
    }
}

// Handles one received keyboard stroke. Confirmed-Tartarus arrow strokes are
// suppressed (never forwarded) and remapped to the placeholder test key via
// the existing SendInput-based helper; a confirmed-Tartarus Alt press/
// release (the Hyper Response / Hypershift trigger) is suppressed and routed
// through hypershift::on_trigger_edge (which layer/key it produces depends on
// config.toml's [hypershift] — see hypershift.rs); everything else —
// non-arrow/non-Alt keys, plain (non-E0) numpad presses, and ANY event from a
// device that is not a positively-identified Tartarus — is forwarded
// unmodified via ctx.send() (fail open).
//
// 2026-07-21: Hypershift's Alt detection MOVED HERE from a global
// WH_KEYBOARD_LL hook (see hypershift.rs) specifically to fix a real-world
// bug the user hit: that hook couldn't distinguish which keyboard sent an
// Alt keypress (Win32 hooks carry no per-device origin), so it suppressed
// EVERY keyboard's Alt system-wide, breaking Alt+Tab from the user's actual
// keyboard while the driver ran. Interception CAN distinguish devices (that
// is the entire reason it exists for the D-pad), so gating on `model` (Some = Tartarus)
// here means only the Tartarus's own Alt is ever touched — a real keyboard's
// Alt is always forwarded unmodified, restoring normal Alt+Tab.
// hypershift.rs's hook thread is now only a FALLBACK for when Interception
// itself isn't installed/running (see run_interception_thread) — this
// function's Alt handling and that hook's Alt handling are mutually
// exclusive at runtime, never both active, so on_trigger_edge is never
// double-fired by two sources for the same physical press.
//
// Tartarus V2 (`model == Some(Model::V2)`) additionally: its 20 main keys
// are ordinary keystrokes on that model, so a non-E0 scancode from
// v2keys::SCANCODES is suppressed and handed to v2keys (which sends the
// configured key); E0 "fake shift" codes are dropped silently; anything else
// from the V2 is forwarded unmodified (fail open) and logged once. The Pro
// path is exactly the pre-V2 one: Alt, E0 arrows, everything else forwarded.
fn handle_interception_keyboard(
    ctx: &Interception,
    device: Device,
    code: ScanCode,
    state: KeyState,
    information: u32,
    model: Option<Model>,
    dpad: &DpadKeymap,
) {
    let forward = || {
        ctx.send(
            device,
            &[Stroke::Keyboard {
                code,
                state,
                information,
            }],
        );
    };
    let Some(model) = model else {
        forward(); // not a Tartarus: never touched
        return;
    };
    let raw_code = code as u16;
    let key_up = state.contains(KeyState::UP);
    let extended = state.contains(KeyState::E0);

    // Tartarus V2 Pro: every keystroke it types itself is dropped, before
    // the Alt/arrow handling below (those are Pro/V2 controls). Its keys,
    // thumb buttons and Hypershift all reach main.rs over HID, so nothing
    // from its keyboard collections is ever wanted — but on firmware 1.2 it
    // keeps typing its onboard keymap even in device mode 3 (verified
    // 2026-11-30: key08 typed Q next to the driver's "1"; keys 09/14/15/16
    // = W/A/S/D moved the user's character), so without this every key
    // does two things.
    if model == Model::V2Pro {
        log_v2pro_blocked_once(raw_code, extended);
        return;
    }

    if raw_code == SCANCODE_ALT {
        let key_down = !key_up;
        // Windows auto-repeats the held button's Alt DOWN; only real
        // press/release edges are routed on (see hypershift::TRIGGER_HELD).
        // Repeats fall through to the suppression below all the same.
        if crate::hypershift::trigger_edge_is_new(key_down) {
            println!(
                "[dpad] Tartarus Hyper Response (Alt) {} edge detected",
                if key_down { "DOWN" } else { "UP  " }
            );
            crate::hypershift::on_trigger_edge(key_down);
            // Let the V2 key state see the new layer immediately, so
            // returning to Default releases held V2 keys now, not on the
            // next V2 key event. A no-op when no V2 key is held (always, on
            // a Pro-only setup).
            v2keys::sync_layer();
        }
        // Original stroke intentionally NOT forwarded: suppressed at the
        // driver, exactly like the D-pad arrows below — the trigger key's
        // own keycode never reaches the OS (docs/DESIGN.md §6② requirement).
        return;
    }

    if extended && let Some(mapped) = dpad_arrow_test_key_for(raw_code, dpad) {
        dpad_send_test_key(mapped, key_up);
        println!(
            "[dpad] Tartarus D-pad arrow scancode={raw_code:#04x} {} -> test key vk={:#04x}",
            if key_up { "UP  " } else { "DOWN" },
            mapped.0
        );
        // Original stroke intentionally NOT forwarded: suppressed at the driver.
        return;
    }

    if model == Model::V2 {
        match classify_v2_stroke(raw_code, extended) {
            V2Stroke::MainKey(idx) => {
                // Original stroke intentionally NOT forwarded: suppressed at
                // the driver; v2keys decides what (if anything) to send.
                v2keys::on_key_event(idx, key_up);
                return;
            }
            V2Stroke::FakeShift => return, // suppressed silently
            V2Stroke::Unhandled => log_v2_unhandled_once(raw_code, extended),
        }
    }
    forward();
}

// Handles one received mouse stroke (wheel or middle button, per the filter
// installed in run_interception_thread — nothing else is ever captured).
// Same fail-open / suppress-and-remap structure as the keyboard handler.
// The V2 Pro has no wheel; a wheel/middle stroke from it can only come from
// its onboard keymap, so it is dropped like its keystrokes.
#[allow(clippy::too_many_arguments)]
fn handle_interception_mouse(
    ctx: &Interception,
    device: Device,
    state: MouseState,
    flags: MouseFlags,
    rolling: i16,
    x: i32,
    y: i32,
    information: u32,
    model: Option<Model>,
    dpad: &DpadKeymap,
) {
    if model == Some(Model::V2Pro) {
        return;
    }
    if model.is_none() {
        ctx.send(
            device,
            &[Stroke::Mouse {
                state,
                flags,
                rolling,
                x,
                y,
                information,
            }],
        );
        return;
    }
    if state.contains(MouseState::WHEEL) {
        let mapped = if rolling >= 0 { dpad.wheel_up } else { dpad.wheel_down };
        // One key tap (down + up) per wheel notch.
        send_key(mapped, false);
        send_key(mapped, true);
        println!(
            "[dpad] Tartarus wheel rolling={rolling} -> test key vk={:#04x} tap",
            mapped.0
        );
    }
    if state.contains(MouseState::MIDDLE_BUTTON_DOWN) {
        dpad_send_test_key(dpad.middle_click, false);
        println!(
            "[dpad] Tartarus middle DOWN -> test key vk={:#04x}",
            dpad.middle_click.0
        );
    }
    if state.contains(MouseState::MIDDLE_BUTTON_UP) {
        dpad_send_test_key(dpad.middle_click, true);
        println!(
            "[dpad] Tartarus middle UP   -> test key vk={:#04x}",
            dpad.middle_click.0
        );
    }
    // Original stroke intentionally NOT forwarded: suppressed at the driver.
}

// interception-sys links interception.dll (the driver's userland library —
// see build.rs) as a normal, non-delay-loaded-by-Rust-code call target once
// resolved; build.rs's /DELAYLOAD flag only defers resolution from process
// LAUNCH time to FIRST CALL time, so a missing DLL cannot prevent this EXE
// from starting. It does NOT, by itself, make that first call fail
// gracefully: empirically verified (2026-07-20, this exact toolchain, no
// Interception installed) that calling Interception::new() with the DLL
// entirely absent terminates the process immediately with no panic message
// and is NOT caught by std::panic::catch_unwind — delay-load failures raise
// a Windows structured exception, a different mechanism from a Rust panic,
// and MSVC delay-load's default unhandled behavior is to let it crash the
// process. So this function pre-flights the DLL's presence itself, with a
// plain, safe LoadLibraryW call (ordinary Result-based failure, same
// pattern already used for GetModuleHandleW elsewhere in this file, and NOT
// going through the delay-load failure path at all) BEFORE ever touching
// the interception crate. If interception.dll cannot be found anywhere on
// the search path, this prints one clear warning and returns — every other
// subsystem (analog keys, Hypershift) keeps running. If the DLL IS found,
// this call also leaves it loaded (never freed) so the delay-load thunk
// resolves it trivially moments later inside Interception::new(), which can
// then only fail through its own normal, safe Option::None path (DLL
// present, but the interception.sys kernel driver/service itself is not
// installed/running — the far more likely case once a human has actually
// run the installer's DLL-copy step but not yet started the driver
// service). catch_unwind is kept around Interception::new() too as a
// defense-in-depth belt-and-suspenders measure; it does not replace the
// LoadLibraryW pre-flight, which is the actual fix.
// All three ways Interception can be unavailable (DLL missing, driver
// service not installed/running, or an unexpected panic from the FFI call)
// end the same way: warn with the specific cause, then fall back to the
// device-blind WH_KEYBOARD_LL hook so Hypershift still works (just without
// per-device discrimination — see hypershift.rs). USAGE.md's troubleshooting
// section tells users to grep the log for this exact trailing phrase, so it
// must stay byte-for-byte stable across all three causes.
//
// On the Tartarus V2 the trade-off is different, so the hook is NOT
// installed there: its 20 main keys can ONLY be remapped through
// Interception (they are ordinary keystrokes — see device.rs), and neither
// can its D-pad/wheel, so without Interception a Hyper Shift layer change
// would have no keys left to act on. The hook would therefore buy nothing
// while still blocking Alt on EVERY keyboard (breaking the user's real
// Alt+Tab). On the V2 the Hyperesponse button simply types its onboard
// default (Alt) like every other V2 key, and a V2-specific, deliberately
// loud warning is printed instead — the Pro's message above stays
// byte-for-byte unchanged (USAGE.md greps it).
fn fall_back_to_hook_based_hypershift(cause: &str) {
    // The V2 Pro's Hypershift button is read over HID (v2pro.rs), so the
    // hook would only block every keyboard's Alt for nothing. Everything
    // else keeps working; only the blocking of its onboard keystrokes is
    // lost.
    if device::active() == Some(Model::V2Pro) {
        eprintln!(
            "WARNING: {cause} (see README.md \"Known limitation / extra setup step\" for install steps). Tartarus V2 \
             Pro: its keys will ALSO type the keypad's onboard keys (W/A/S/D on keys 09/14/15/16, \
             and so on) next to your keymap — Interception is what blocks those. Keymap, thumb \
             buttons, Hyper Shift and thumbstick keep working."
        );
        return;
    }
    if device::active().is_some_and(Model::keys_require_interception) {
        eprintln!(
            "WARNING: {cause} (see README.md \"Known limitation / extra setup step\" for install steps). Tartarus V2: key/\
             D-pad/wheel/middle-click remap and Hyper Shift disabled (no hook fallback on the V2 — \
             it would block Alt on ALL keyboards for no benefit)."
        );
        warn_v2_keys_not_remappable();
        return;
    }
    eprintln!(
        "WARNING: {cause} (see README.md \"Known limitation / extra setup step\" for install steps). D-pad/wheel/\
         middle-click remap disabled; falling back to the hook-based Hypershift detection \
         (blocks Alt on ALL keyboards while running, see hypershift.rs for why)."
    );
    crate::hypershift::spawn_hypershift_hook_thread();
}

fn warn_v2_keys_not_remappable() {
    const BANNER: &str = "==========================================================================";
    eprintln!("{BANNER}");
    eprintln!("WARNING: Tartarus V2 detected, but the Interception driver is NOT available.");
    eprintln!(
        "  The V2's 20 main keys CANNOT be remapped without Interception: they will keep typing \
         their onboard defaults (1 2 3 4 5 / Tab Q W E R / CapsLock A S D F / Shift Z X C / Space) \
         instead of your config.toml keymap."
    );
    eprintln!(
        "  Install Interception v1.0.1 (README.md \"Known limitation / extra setup step\": run the \
         installer as admin, reboot, and copy interception.dll next to tartarus_driver.exe), then \
         restart tartarus_driver."
    );
    eprintln!("{BANNER}");
}

fn run_interception_thread() {
    unsafe {
        if let Err(e) = LoadLibraryW(w!("interception.dll")) {
            fall_back_to_hook_based_hypershift(&format!(
                "interception.dll could not be loaded ({e}) — the Interception driver does not \
                 appear to be installed"
            ));
            return;
        }
        // leave the DLL loaded; falls through to Interception::new() below
    }

    let new_result = std::panic::catch_unwind(Interception::new);
    let ctx = match new_result {
        Ok(Some(ctx)) => ctx,
        Ok(None) => {
            fall_back_to_hook_based_hypershift(
                "Interception::new() returned None — the Interception kernel driver does not \
                 appear to be installed/running",
            );
            return;
        }
        Err(_) => {
            fall_back_to_hook_based_hypershift(
                "Interception::new() failed unexpectedly — the Interception driver is most \
                 likely not installed or not running",
            );
            return;
        }
    };

    ctx.set_filter(is_keyboard, Filter::KeyFilter(KeyFilter::all()));
    ctx.set_filter(
        is_mouse,
        Filter::MouseFilter(
            MouseFilter::WHEEL | MouseFilter::MIDDLE_BUTTON_DOWN | MouseFilter::MIDDLE_BUTTON_UP,
        ),
    );
    if device::active() == Some(Model::V2Pro) {
        println!(
            "Interception driver initialized: keystrokes the Tartarus V2 Pro types by itself (its \
             onboard keymap) are blocked, so only your config.toml keymap reaches Windows. A real \
             keyboard is never touched."
        );
        warn_if_v2pro_keyboard_unseen(&ctx);
    } else {
        println!(
            "Interception driver initialized: D-pad/wheel/middle-click remap + device-aware \
             Hypershift running (Tartarus D-pad -> {}/{}/{}/{}, wheel -> {}/{}, middle-click -> {}). \
             A real keyboard's Alt is never touched (fixed 2026-07-21 — see dpad.rs's \
             handle_interception_keyboard for why this used to block real Alt+Tab).",
            vkname::vk_to_name(cfg().dpad.left),
            vkname::vk_to_name(cfg().dpad.up),
            vkname::vk_to_name(cfg().dpad.right),
            vkname::vk_to_name(cfg().dpad.down),
            vkname::vk_to_name(cfg().dpad.wheel_up),
            vkname::vk_to_name(cfg().dpad.wheel_down),
            vkname::vk_to_name(cfg().dpad.middle_click),
        );
    }
    if device::active().is_some_and(Model::keys_require_interception) {
        println!(
            "Tartarus V2: its 20 main keys are remapped through Interception too (config.toml \
             [keys] layers; the onboard-default keystrokes are suppressed at the driver)."
        );
    }

    // Placeholder stroke, overwritten in place by ctx.receive() below.
    let mut strokes = [Stroke::Keyboard {
        code: ScanCode::Esc,
        state: KeyState::empty(),
        information: 0,
    }];
    loop {
        let device = ctx.wait();
        if is_invalid(device) {
            continue; // fail open: nothing we can identify or act on
        }
        if ctx.receive(device, &mut strokes) <= 0 {
            continue;
        }
        let model = interception_device_model(&ctx, device);
        let dpad = &cfg().dpad;
        match strokes[0] {
            Stroke::Keyboard {
                code,
                state,
                information,
            } => handle_interception_keyboard(&ctx, device, code, state, information, model, dpad),
            Stroke::Mouse {
                state,
                flags,
                rolling,
                x,
                y,
                information,
            } => handle_interception_mouse(
                &ctx,
                device,
                state,
                flags,
                rolling,
                x,
                y,
                information,
                model,
                dpad,
            ),
        }
    }
}

// Spawns the Interception thread. Fire-and-forget, same lifetime pattern as
// hypershift::spawn_hypershift_hook_thread: runs for the process lifetime,
// never joined.
pub fn spawn_interception_thread() {
    std::thread::spawn(run_interception_thread);
}

// Pure-logic sanity checks for the Interception-based D-pad/wheel/middle-
// click remap, runnable with `cargo test` and requiring neither Tartarus
// hardware nor the Interception driver itself: these only exercise the
// scan-code mapping table, the V2 stroke classifier, and the hardware-id
// strings this file feeds to device::model_from_hwid — plain functions with
// no dependency on a live InterceptionContext. (model_from_hwid's own edge
// cases are tested in device.rs.)
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_scancodes_map_to_the_expected_test_keys() {
        let dpad = crate::config::DriverConfig::defaults().dpad;
        assert_eq!(
            dpad_arrow_test_key_for(SCANCODE_LEFT, &dpad),
            Some(DPAD_ARROW_TEST_KEYMAP_LEFT)
        );
        assert_eq!(
            dpad_arrow_test_key_for(SCANCODE_UP, &dpad),
            Some(DPAD_ARROW_TEST_KEYMAP_UP)
        );
        assert_eq!(
            dpad_arrow_test_key_for(SCANCODE_RIGHT, &dpad),
            Some(DPAD_ARROW_TEST_KEYMAP_RIGHT)
        );
        assert_eq!(
            dpad_arrow_test_key_for(SCANCODE_DOWN, &dpad),
            Some(DPAD_ARROW_TEST_KEYMAP_DOWN)
        );
    }

    #[test]
    fn non_arrow_scancodes_are_not_mapped() {
        // ScanCode::A, an ordinary letter key — never an arrow under any flag
        // combination, so callers must fail open (forward unmodified).
        let dpad = crate::config::DriverConfig::defaults().dpad;
        assert_eq!(dpad_arrow_test_key_for(ScanCode::A as u16, &dpad), None);
    }

    #[test]
    fn hwid_matches_only_when_both_vid_and_pid_markers_are_present() {
        assert_eq!(
            device::model_from_hwid(
                r"\??\HID#VID_1532&PID_0244&MI_00#a&146b6398&0&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}"
            ),
            Some(Model::Pro)
        );
        // Case-insensitivity: the raw string may come back mixed-case.
        assert_eq!(device::model_from_hwid(r"\??\hid#vid_1532&pid_0244&mi_00#..."), Some(Model::Pro));
        // Both V2 keyboard collections (MI_00 boot keyboard, MI_01 Col01) —
        // Interception's hardware id is a NUL-separated multi-string; the
        // NULs left inside it after decoding must not break the match.
        assert_eq!(
            device::model_from_hwid("HID\\VID_1532&PID_022B&REV_0200&MI_00\0HID\\VID_1532&PID_022B&MI_00"),
            Some(Model::V2)
        );
        assert_eq!(
            device::model_from_hwid(r"HID\VID_1532&PID_022B&REV_0200&MI_01&Col01"),
            Some(Model::V2)
        );
    }

    #[test]
    fn hwid_fails_open_when_only_one_marker_matches() {
        // Right VID, wrong PID: a different Razer device must never match.
        assert_eq!(device::model_from_hwid(r"\??\HID#VID_1532&PID_0000#..."), None);
        // Wrong VID entirely (some other vendor's keyboard/mouse).
        assert_eq!(device::model_from_hwid(r"\??\HID#VID_046D&PID_C52B#..."), None);
    }

    #[test]
    fn v2_main_keys_are_matched_only_without_e0() {
        assert_eq!(classify_v2_stroke(ScanCode::Num1 as u16, false), V2Stroke::MainKey(0));
        assert_eq!(classify_v2_stroke(ScanCode::LeftShift as u16, false), V2Stroke::MainKey(15));
        assert_eq!(classify_v2_stroke(ScanCode::Space as u16, false), V2Stroke::MainKey(19));
        // The same codes with E0 are different keys entirely.
        assert_eq!(classify_v2_stroke(ScanCode::Num1 as u16, true), V2Stroke::Unhandled);
        assert_eq!(classify_v2_stroke(ScanCode::Space as u16, true), V2Stroke::Unhandled);
    }

    #[test]
    fn v2_fake_shifts_are_suppressed_and_everything_else_fails_open() {
        assert_eq!(classify_v2_stroke(SCANCODE_FAKE_LSHIFT, true), V2Stroke::FakeShift);
        assert_eq!(classify_v2_stroke(SCANCODE_FAKE_RSHIFT, true), V2Stroke::FakeShift);
        // A real (non-E0) RShift is not a V2 main key -> forwarded.
        assert_eq!(classify_v2_stroke(ScanCode::RightShift as u16, false), V2Stroke::Unhandled);
        // Plain numpad digits (D-pad base codes without E0) -> forwarded,
        // exactly like on the Pro.
        assert_eq!(classify_v2_stroke(SCANCODE_UP, false), V2Stroke::Unhandled);
        assert_eq!(classify_v2_stroke(ScanCode::Esc as u16, false), V2Stroke::Unhandled);
    }
}
