use hidapi::HidApi;
use std::env;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

mod autostart;
mod combo;
mod config;
mod configui;
mod device;
mod dpad;
mod emulate;
mod hypershift;
mod lighting;
mod probe;
mod targeting;
mod thumbstick;
mod tray;
mod v2keys;
mod v2pro;
mod vkname;
use combo::KeyBinding;
use device::Model;
use windows::Win32::Foundation::BOOL;
use windows::Win32::System::Console::{FreeConsole, SetConsoleCtrlHandler};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, VIRTUAL_KEY, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT,
};

// ===========================================================================
// Locating config.toml / logs/run.log relative to where the binary is
// actually running from
// ===========================================================================
//
// A prior version resolved these paths at COMPILE time via
// `env!("CARGO_MANIFEST_DIR")`. That bakes in the absolute path of whichever
// machine built the binary — harmless for a local `cargo build`, but it means
// a binary built on a CI runner (e.g. `D:\a\open-tartarus-driver\...`) ships
// with that CI path hardcoded, so config.toml/run.log can never be found on
// a user's machine no matter where the exe is placed (confirmed in the wild
// via the GitHub Actions release build). Resolved at runtime instead:
//   - Distributed build: the exe sits next to config.toml/logs/ (the
//     packaged release layout), so its own directory is the right base.
//   - Dev build (`cargo run`/`cargo build`, debug or release): the exe lives
//     under `tartarus_driver/target/<profile>/`, so walk back up past
//     `target/<profile>` and the crate dir to the repo root, matching where
//     config.toml has always lived for development.
pub fn app_root() -> std::path::PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let looks_like_build_profile_dir = exe_dir
        .file_name()
        .is_some_and(|n| n == "debug" || n == "release");
    if looks_like_build_profile_dir
        && let Some(target_dir) = exe_dir.parent()
        && target_dir.file_name().is_some_and(|n| n == "target")
        && let Some(repo_root) = target_dir.parent().and_then(|p| p.parent())
    {
        return repo_root.to_path_buf();
    }
    exe_dir
}

pub fn config_path() -> std::path::PathBuf {
    app_root().join("config.toml")
}

fn log_path() -> std::path::PathBuf {
    app_root().join("logs").join("run.log")
}

// v1.0.6 hot-reload: config.toml's current mtime, or None if it can't be
// stat'd (missing, or some other I/O error) — a plain sentinel rather than
// panicking/crashing, since "no file" is an ordinary, already-handled state
// (config::load()/try_reload() both fall back gracefully). Comparing two
// `Option<SystemTime>` values with `!=` also means a config.toml that's
// created for the first time WHILE the driver is already running (None ->
// Some(...)) is correctly detected as a change, not just edits to an
// existing file.
fn config_mtime_now() -> Option<std::time::SystemTime> {
    std::fs::metadata(config_path()).and_then(|m| m.modified()).ok()
}

// ===========================================================================
// Always-on file logging
// ===========================================================================
//
// Piping stdout through `Tee-Object` from PowerShell has repeatedly failed in
// practice (wrong shell cwd, mangled multi-line pastes, etc.), losing test
// output. So the program writes its own log directly, independent of however
// it's invoked.
//
// The actual disk write happens on its own background thread, off of
// whichever thread called println!/eprintln!. This matters because the
// D-pad/wheel/Hypershift path (dpad.rs) and the analog key-read loop below
// both log on every single keystroke/wheel-notch transition, on the same
// thread that's also responsible for actually forwarding/remapping that
// event as fast as possible — a synchronous file write (a syscall, however
// fast) sitting in that path directly adds to input latency, which runs
// against this project's whole point. println!/eprintln! now only do a
// cheap in-memory channel send; the writer thread does the real I/O
// whenever it gets to it, however far behind that ends up being.
static LOG_SENDER: OnceLock<std::sync::mpsc::Sender<String>> = OnceLock::new();

fn init_log_file() {
    let path = log_path();
    // `logs/` is gitignored and not part of a fresh clone/release download
    // (see .gitignore), so it may not exist yet; File::create alone would
    // fail since it never creates missing parent directories.
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::File::create(&path) {
        Ok(mut file) => {
            let (tx, rx) = std::sync::mpsc::channel::<String>();
            let _ = LOG_SENDER.set(tx);
            // A panic on any thread also lands in run.log — in tray mode
            // there is no console to show it, and a dead background thread
            // (configui, Interception) would otherwise fail silently.
            let default_hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                if let Some(tx) = LOG_SENDER.get() {
                    let thread = std::thread::current();
                    let _ = tx.send(format!("PANIC in thread {:?}: {info}", thread.name().unwrap_or("<unnamed>")));
                }
                default_hook(info);
            }));
            std::thread::spawn(move || {
                use std::io::{Seek, Write};
                // `tray` mode is meant to run for days at a time, and every
                // keystroke/wheel-notch transition logs a line — cap the
                // file at ~5 MiB instead of growing it unbounded for the
                // life of the process. Restarting the file (rather than
                // deleting/renaming) keeps this thread's single open handle
                // valid throughout.
                const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
                let mut written: u64 = 0;
                for line in rx {
                    if written >= MAX_LOG_BYTES {
                        let _ = file.set_len(0);
                        let _ = file.rewind();
                        let _ = file.write_all(b"[log truncated at ~5 MiB; continuing]\n");
                        written = 0;
                    }
                    written += line.len() as u64 + 1;
                    let _ = file.write_all(line.as_bytes());
                    let _ = file.write_all(b"\n");
                }
            });
            std::println!("Logging to {}", path.display());
        }
        Err(e) => std::eprintln!(
            "WARNING: could not open log file {}: {e} (console-only)",
            path.display()
        ),
    }
}

// Shadow println!/eprintln! everywhere below this point so every existing
// call site gets file logging for free, with zero other changes needed.
// #[macro_export] (rather than relying on textual scoping) so config/'s
// submodules / configui.rs can use them too via `crate::{println, eprintln}`
// regardless of where `mod config;` etc. appear relative to these definitions.
//
// The console write deliberately IGNORES errors (writeln! + `let _`), unlike
// std::println!/eprintln!, which panic when the write fails. The log file is
// the real output; the console is a convenience that may not exist at all
// (tray mode), and a logging call must never be able to kill the thread that
// made it. That exact crash happened in tray mode (2026-11-27): configui's
// first eprintln! failed, panicked, and took its whole server thread down —
// see detach_console_for_tray_mode.
#[macro_export]
macro_rules! println {
    () => {{ $crate::println!(""); }};
    ($($arg:tt)*) => {{
        let s = format!($($arg)*);
        {
            use std::io::Write as _;
            let _ = writeln!(std::io::stdout(), "{s}");
        }
        if let Some(tx) = $crate::LOG_SENDER.get() {
            let _ = tx.send(s);
        }
    }};
}
#[macro_export]
macro_rules! eprintln {
    () => {{ $crate::eprintln!(""); }};
    ($($arg:tt)*) => {{
        let s = format!($($arg)*);
        {
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr(), "{s}");
        }
        if let Some(tx) = $crate::LOG_SENDER.get() {
            let _ = tx.send(s);
        }
    }};
}

// Phase 4: loaded at startup (config.toml if present, else built-in
// placeholder defaults — see config/load.rs). v1.0.6: an `RwLock<Option<Arc<_>>>`
// rather than the earlier `OnceLock` specifically so `run_driver`'s loop can
// hot-swap it when config.toml changes on disk (see its ~1s mtime-poll
// block) without needing a reference threaded through every function —
// the Interception thread and the main analog-read loop both just call
// `cfg()` fresh whenever they need it. Reads (`cfg()`) are a cheap
// refcount-bump `Arc` clone; writes (reloads) happen at most ~once/sec, so
// there's no meaningful lock contention either way.
static CONFIG: RwLock<Option<Arc<config::DriverConfig>>> = RwLock::new(None);
fn cfg() -> Arc<config::DriverConfig> {
    CONFIG
        .read()
        .unwrap()
        .clone()
        .expect("CONFIG must be set at the start of main() before anything reads it")
}
fn set_cfg(new_cfg: config::DriverConfig) {
    *CONFIG.write().unwrap() = Some(Arc::new(new_cfg));
}

// VID/PIDs of the supported models live in device.rs (Model::Pro = 0x0244,
// Model::V2 = 0x022B); everything below that is analog-specific (report ID,
// hysteresis, analog_device_infos) applies to the Tartarus Pro only.

// Interface 1 / endpoint 0x82 emits this report ID for the 20 analog keys.
// Reverse-engineered via USBPcap capture on 2026-07-18 (docs/reference/logs/capture.pcap):
// byte[0] = report ID, byte[1..=20] = one 0-255 depth value per physical key.
// Confirmed 2026-07-18 (docs/reference/logs/keymap_log.txt): byte offset N == the number
// printed on keycap N (identity mapping, no permutation).
const ANALOG_REPORT_ID: u8 = 0x06;
const PRO_KEYS: usize = 20;

// Size of every keymap/per-key table: the most keys any supported model has
// (Tartarus V2 Pro: 27 analog keys + its Keymap Cycle and Profile Cycle
// thumb buttons as key28/key29). The Pro and V2 use the first 20
// (device::Model::key_count); the rest are simply never pressed there.
const NUM_KEYS: usize = 29;

// Phase v1.0.5 (Hyper Shift redesign): the analog keymap now holds up to 3
// layers (index 0 = Default, 1 = Layer1, 2 = Layer2) instead of two fixed
// fields. Toggle-style Hypershift can cycle through 2 or 3 of them
// (config.toml's [hypershift] layer_count); momentary style always uses
// exactly layers 0/1 regardless of layer_count (see hypershift.rs).
pub const MAX_LAYERS: usize = 3;

// Hysteresis thresholds per docs/DESIGN.md §6.1 (recommended values). Phase 4:
// these are now specifically the BUILT-IN DEFAULT used by the config module
// whenever config.toml has no [actuation] section (or an invalid t_on/t_off
// pair) — see config::DriverConfig::defaults(). The actual analog loop below
// always reads the live values via cfg().actuation, never these consts
// directly.
const T_ON: u8 = 100;
const T_OFF: u8 = 80;

// TEST/PLACEHOLDER keymap — not a real layout, just enough to prove the
// hysteresis + SendInput pipeline end to end. key01..key20 -> '1'..'9','0','A'..'J'.
// Phase 4: this is now specifically the BUILT-IN DEFAULT used by the config module
// whenever config.toml doesn't override a given key (or doesn't exist at
// all) — see config::DriverConfig::defaults(). Editing this array changes
// what a machine with no config.toml (or an incomplete one) falls back to.
const TEST_KEYMAP: [VIRTUAL_KEY; NUM_KEYS] = [
    VIRTUAL_KEY(0x31), // key01 -> '1'
    VIRTUAL_KEY(0x32), // key02 -> '2'
    VIRTUAL_KEY(0x33), // key03 -> '3'
    VIRTUAL_KEY(0x34), // key04 -> '4'
    VIRTUAL_KEY(0x35), // key05 -> '5'
    VIRTUAL_KEY(0x36), // key06 -> '6'
    VIRTUAL_KEY(0x37), // key07 -> '7'
    VIRTUAL_KEY(0x38), // key08 -> '8'
    VIRTUAL_KEY(0x39), // key09 -> '9'
    VIRTUAL_KEY(0x30), // key10 -> '0'
    VIRTUAL_KEY(0x41), // key11 -> 'A'
    VIRTUAL_KEY(0x42), // key12 -> 'B'
    VIRTUAL_KEY(0x43), // key13 -> 'C'
    VIRTUAL_KEY(0x44), // key14 -> 'D'
    VIRTUAL_KEY(0x45), // key15 -> 'E'
    VIRTUAL_KEY(0x46), // key16 -> 'F'
    VIRTUAL_KEY(0x47), // key17 -> 'G'
    VIRTUAL_KEY(0x48), // key18 -> 'H'
    VIRTUAL_KEY(0x49), // key19 -> 'I'
    VIRTUAL_KEY(0x4A), // key20 -> 'J'
    VIRTUAL_KEY(0x4B), // key21 -> 'K' (key21-key29: Tartarus V2 Pro only)
    VIRTUAL_KEY(0x4C), // key22 -> 'L'
    VIRTUAL_KEY(0x4D), // key23 -> 'M'
    VIRTUAL_KEY(0x4E), // key24 -> 'N'
    VIRTUAL_KEY(0x4F), // key25 -> 'O'
    VIRTUAL_KEY(0x50), // key26 -> 'P'
    VIRTUAL_KEY(0x51), // key27 -> 'Q'
    VIRTUAL_KEY(0x52), // key28 -> 'R' (V2 Pro Keymap Cycle button)
    VIRTUAL_KEY(0x53), // key29 -> 'S' (V2 Pro Profile Cycle button)
];

// TEST/PLACEHOLDER Layer1 (Hypershift) keymap — not a real layout, just enough
// to prove the layer switch end to end. key01..key20 -> F1..F20 so Layer1 hits
// are trivially distinguishable from the Default layer during testing.
const LAYER1_TEST_KEYMAP: [VIRTUAL_KEY; NUM_KEYS] = [
    VIRTUAL_KEY(0x70), // key01 -> F1
    VIRTUAL_KEY(0x71), // key02 -> F2
    VIRTUAL_KEY(0x72), // key03 -> F3
    VIRTUAL_KEY(0x73), // key04 -> F4
    VIRTUAL_KEY(0x74), // key05 -> F5
    VIRTUAL_KEY(0x75), // key06 -> F6
    VIRTUAL_KEY(0x76), // key07 -> F7
    VIRTUAL_KEY(0x77), // key08 -> F8
    VIRTUAL_KEY(0x78), // key09 -> F9
    VIRTUAL_KEY(0x79), // key10 -> F10
    VIRTUAL_KEY(0x7A), // key11 -> F11
    VIRTUAL_KEY(0x7B), // key12 -> F12
    VIRTUAL_KEY(0x7C), // key13 -> F13
    VIRTUAL_KEY(0x7D), // key14 -> F14
    VIRTUAL_KEY(0x7E), // key15 -> F15
    VIRTUAL_KEY(0x7F), // key16 -> F16
    VIRTUAL_KEY(0x80), // key17 -> F17
    VIRTUAL_KEY(0x81), // key18 -> F18
    VIRTUAL_KEY(0x82), // key19 -> F19
    VIRTUAL_KEY(0x83), // key20 -> F20
    VIRTUAL_KEY(0x84), // key21 -> F21
    VIRTUAL_KEY(0x85), // key22 -> F22
    VIRTUAL_KEY(0x86), // key23 -> F23
    VIRTUAL_KEY(0x87), // key24 -> F24
    VIRTUAL_KEY(0x54), // key25 -> 'T' (no F25+)
    VIRTUAL_KEY(0x55), // key26 -> 'U'
    VIRTUAL_KEY(0x56), // key27 -> 'V'
    VIRTUAL_KEY(0x57), // key28 -> 'W'
    VIRTUAL_KEY(0x58), // key29 -> 'X'
];

// TEST/PLACEHOLDER Layer2 (Hypershift toggle, 3rd layer) keymap — same
// throwaway style as TEST_KEYMAP/LAYER1_TEST_KEYMAP, only reachable when
// config.toml sets [hypershift] switch_style="toggle", layer_count=3. Reuses
// vkname.rs's 20 named specials (LEFT..INSERT) so it's trivially
// distinguishable from both other layers during testing without needing any
// new vkname vocabulary.
const LAYER2_TEST_KEYMAP: [VIRTUAL_KEY; NUM_KEYS] = [
    VIRTUAL_KEY(0x25), // key01 -> LEFT
    VIRTUAL_KEY(0x26), // key02 -> UP
    VIRTUAL_KEY(0x27), // key03 -> RIGHT
    VIRTUAL_KEY(0x28), // key04 -> DOWN
    VIRTUAL_KEY(0x20), // key05 -> SPACE
    VIRTUAL_KEY(0x0D), // key06 -> ENTER
    VIRTUAL_KEY(0x09), // key07 -> TAB
    VIRTUAL_KEY(0x1B), // key08 -> ESCAPE
    VIRTUAL_KEY(0x08), // key09 -> BACKSPACE
    VIRTUAL_KEY(0xA0), // key10 -> LSHIFT
    VIRTUAL_KEY(0xA1), // key11 -> RSHIFT
    VIRTUAL_KEY(0xA2), // key12 -> LCTRL
    VIRTUAL_KEY(0xA3), // key13 -> RCTRL
    VIRTUAL_KEY(0xA4), // key14 -> LALT
    VIRTUAL_KEY(0xA5), // key15 -> RALT
    VIRTUAL_KEY(0x24), // key16 -> HOME
    VIRTUAL_KEY(0x23), // key17 -> END
    VIRTUAL_KEY(0x21), // key18 -> PAGEUP
    VIRTUAL_KEY(0x22), // key19 -> PAGEDOWN
    VIRTUAL_KEY(0x2D), // key20 -> INSERT
    VIRTUAL_KEY(0x2E), // key21 -> DELETE
    VIRTUAL_KEY(0x59), // key22 -> 'Y' (the named specials are used up)
    VIRTUAL_KEY(0x5A), // key23 -> 'Z'
    VIRTUAL_KEY(0x36), // key24 -> '6'
    VIRTUAL_KEY(0x37), // key25 -> '7'
    VIRTUAL_KEY(0x38), // key26 -> '8'
    VIRTUAL_KEY(0x39), // key27 -> '9'
    VIRTUAL_KEY(0x30), // key28 -> '0'
    VIRTUAL_KEY(0x31), // key29 -> '1'
];

// Set by console_ctrl_handler (Ctrl+C, Ctrl+Break, console window closed,
// logoff, or shutdown) so the main driver loop can notice and exit its
// own way — running the existing "force-release any key still logically
// held" cleanup at the bottom of main() — instead of Windows just killing
// the process outright, which would skip that cleanup and could leave a key
// stuck down on the OS. The loop's sleep granularity (500us on the Pro, 2ms
// on the V2) means this is noticed almost immediately, well within the few
// seconds Windows grants a console handler to actually exit.
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> BOOL {
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
    BOOL(1) // handled: don't run Windows' default action (immediate termination)
}

// Left/Right pairs whose scan codes SendInput's own wVk-only path (wScan=0,
// no KEYEVENTF_SCANCODE — what every other key here relies on) does not
// reliably preserve. Confirmed on real hardware/Valorant (2026-07-27):
// LSHIFT arrived as RSHIFT, and RSHIFT arrived as nothing at all. Unlike
// Ctrl/Alt, Shift's two sides don't share a base scan code distinguished by
// the extended-key flag — they are genuinely different PC/AT Set 1 codes
// (0x2A vs 0x36) with no such flag to fall back on, so this pair is where
// Windows' own wVk->scancode derivation is known to fail. Ctrl/Alt use the
// same base code (Ctrl=0x1D, Alt=0x38) as their Left variant, extended for
// Right — included here too since they share the same theoretical risk
// (SendInput deriving the wrong one from wVk alone), even though only Shift
// has been confirmed broken in practice so far.
//
// Every other key (letters, digits, F-keys, media keys, etc.) keeps using
// the plain wVk-only path below unchanged, since that's already
// hardware-verified working — this table only overrides the handful of
// keys where it isn't.
fn explicit_scan_code(vk: VIRTUAL_KEY) -> Option<(u16, bool)> {
    // (scan code, is_extended)
    match vk {
        VK_LSHIFT => Some((0x2A, false)),
        VK_RSHIFT => Some((0x36, false)),
        VK_LCONTROL => Some((0x1D, false)),
        VK_RCONTROL => Some((0x1D, true)),
        VK_LMENU => Some((0x38, false)),
        VK_RMENU => Some((0x38, true)),
        _ => None,
    }
}

// Every key this driver outputs goes through here. With config.toml's
// [targeting] off (the default) this is exactly send_input_raw; with it on,
// targeting.rs may post the key to chosen background windows instead (e.g.
// World of Warcraft while you're in a browser).
fn send_key(vk: VIRTUAL_KEY, key_up: bool) {
    targeting::send_key(vk, key_up);
}

// Tags every key this driver injects (KEYBDINPUT.dwExtraInfo), so the
// Hyper Shift hook fallback (hypershift.rs) can tell the driver's own Alt —
// an ALT+1 combo, or modifier_key mode — from a physical Alt press and let
// it through instead of treating it as the Hyper Response button. Invisible
// to applications ("TART" in ASCII).
pub(crate) const INJECTED_MARKER: usize = 0x5441_5254;

// The plain SendInput path (to whatever window is focused).
pub(crate) fn send_input_raw(vk: VIRTUAL_KEY, key_up: bool) {
    let key_up_flag = if key_up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    let ki = match explicit_scan_code(vk) {
        // Scan-code-based send: wVk is ignored by SendInput once
        // KEYEVENTF_SCANCODE is set, so it's left at 0 per the documented
        // contract for that flag.
        Some((scan, extended)) => {
            let mut flags = key_up_flag | KEYEVENTF_SCANCODE;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED_MARKER,
            }
        }
        // Unchanged, hardware-verified path for every other key.
        None => KEYBDINPUT {
            wVk: vk,
            wScan: 0,
            dwFlags: key_up_flag,
            time: 0,
            dwExtraInfo: INJECTED_MARKER,
        },
    };
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

// docs/DESIGN.md §6② step 3: on the transition BACK TO Default (from any other
// layer — not on every transition, and specifically not on the Default ->
// Layer1/Layer2 press edge), force-send KeyUp for every key still logically
// down so nothing stays stuck sending a non-Default layer's key after
// returning to Default. (If the physical key is still past T_ON afterwards,
// the next report re-presses it fresh under Default.) A key already held
// when Hyper Shift engages (leaving Default) deliberately keeps sending
// whatever it was pressed with for the rest of that hold — this is the
// original, hardware-verified momentary design, and generalizing it to fire
// on every transition (tried briefly during v1.0.5 development) turned out
// to be a real regression: it force-released+re-pressed an already-held key
// the instant Hyper Shift engaged, sending both the Default and the new
// layer's key back-to-back instead of a clean switch. Shared by the real
// driver loop and `emulate` mode (see emulate.rs) so both exercise this edge
// exactly the same way.
pub(crate) fn force_keyup_on_layer_change(
    pressed: &mut [Option<KeyBinding>; NUM_KEYS],
    start: Instant,
) {
    for (i, slot) in pressed.iter_mut().enumerate() {
        if let Some(binding) = slot.take() {
            combo::release(binding);
            println!(
                "[t={:>8.3}s] key{:02} UP   (forced: Hyper Shift layer changed) -> {}",
                start.elapsed().as_secs_f64(),
                i + 1,
                vkname::binding_to_name(binding)
            );
        }
    }
}

fn layer_name(layer: usize) -> String {
    if layer == 0 {
        "Default".to_string()
    } else {
        format!("Layer{layer}")
    }
}

// Runs the hysteresis + keymap + SendInput decision for one already-parsed
// analog report: `depths[i]` is the 0-255 depth for key(i+1) (report ID 6,
// bytes[1..=NUM_KEYS]). `layer` is the active Hyper Shift layer index (0 =
// Default, per hypershift::CURRENT_LAYER — always < MAX_LAYERS). Shared by
// the real driver loop (fed from an actual HID read) and `emulate` mode (fed
// from a synthetic depth array typed at a terminal — see emulate.rs), so
// both exercise identical logic bit-for-bit.
// `pressed[i]` holds the binding (key + any combo modifiers) key(i+1) was
// pressed with, so its release always undoes exactly that.
pub(crate) fn process_key_depths(
    depths: &[u8; NUM_KEYS],
    layer: usize,
    pressed: &mut [Option<KeyBinding>; NUM_KEYS],
    start: Instant,
) {
    for i in 0..NUM_KEYS {
        let depth = depths[i];
        let (t_on, t_off) = cfg().actuation.for_key(i);
        if pressed[i].is_none() && depth > t_on {
            let binding = cfg().analog.layers[layer][i];
            pressed[i] = Some(binding);
            combo::press(binding);
            println!(
                "[t={:>8.3}s] key{:02} DOWN (depth={:#04x}, layer={}) -> {}",
                start.elapsed().as_secs_f64(),
                i + 1,
                depth,
                layer_name(layer),
                vkname::binding_to_name(binding)
            );
        } else if depth < t_off
            && let Some(binding) = pressed[i].take()
        {
            combo::release(binding);
            println!(
                "[t={:>8.3}s] key{:02} UP   (depth={:#04x}) -> {}",
                start.elapsed().as_secs_f64(),
                i + 1,
                depth,
                vkname::binding_to_name(binding)
            );
        }
    }
}

// Filters hidapi's device list down to the Tartarus Pro's collections that
// are actually readable: matching VID/PID, minus the two boot collections
// (Usage Page 0x01, Usage 0x02 "Mouse" / 0x06 "Keyboard") that Windows' HID
// class driver claims exclusively (ReadFile on them always fails with
// ACCESS_DENIED). Shared by open_analog_devices below (which exits the
// process if this comes back empty — fine for the driver's fail-fast CLI
// startup) and configui's try_open_analog_devices (which must fail soft
// instead, since it runs inside the long-lived config web server).
// Deliberately PID_PRO only, whatever model is active: the analog stream
// exists only on the Pro, and the V2's readable collections (consumer/
// system/vendor) must never be mistaken for one.
pub(crate) fn analog_device_infos(api: &HidApi) -> Vec<hidapi::DeviceInfo> {
    api.device_list()
        .filter(|d| d.vendor_id() == device::VID && d.product_id() == device::PID_PRO)
        .filter(|d| !(d.usage_page() == 0x0001 && (d.usage() == 0x0002 || d.usage() == 0x0006)))
        .cloned()
        .collect()
}

fn open_analog_devices(api: &HidApi) -> Vec<(i32, hidapi::HidDevice)> {
    let infos = analog_device_infos(api);

    if infos.is_empty() {
        eprintln!(
            "Tartarus Pro (VID {:#06x} / PID {:#06x}) not found. Is it plugged in?",
            device::VID,
            device::PID_PRO
        );
        std::process::exit(1);
    }

    let mut devices = Vec::new();
    for info in &infos {
        match info.open_device(api) {
            Ok(device) => {
                if let Err(e) = device.set_blocking_mode(false) {
                    eprintln!(
                        "[if{}] failed to set non-blocking mode: {e}",
                        info.interface_number()
                    );
                    continue;
                }
                devices.push((info.interface_number(), device));
            }
            Err(e) => {
                eprintln!(
                    "[if{}] failed to open (skipping): {e}",
                    info.interface_number()
                );
            }
        }
    }

    if devices.is_empty() {
        eprintln!("No interfaces could be opened.");
        std::process::exit(1);
    }

    devices
}

// The Razer control channel (razer_report feature reports: unlock, lighting,
// layer indicator). Same interface (MI_02) and usage (page 0x0001 / usage
// 0x0002) on the Pro and the V2; MI_03 0x000C/0x0001 on the V2 Pro (see
// Model::is_control_collection). Callers pass the model explicitly so a
// command meant for one model can never reach another.
fn open_razer_control_device(api: &HidApi, model: Model) -> Option<hidapi::HidDevice> {
    let info = api
        .device_list()
        .find(|d| d.vendor_id() == device::VID && d.product_id() == model.pid() && model.is_control_collection(d))?
        .clone();
    match info.open_device(api) {
        Ok(d) => Some(d),
        Err(e) => {
            eprintln!("[razer] {} control interface (Razer Control Device) open failed: {e}", model.name());
            None
        }
    }
}

/// Sends one razer_report and returns the device's final response: status
/// 0x02 (success) - 0x05 (not supported) echoing this command's class/cmd,
/// polled the way lighting.rs's wait_for_response does. Err on a send/read
/// failure or no final answer within 150 ms.
pub(crate) fn razer_command(dev: &hidapi::HidDevice, txn: u8, class: u8, cmd: u8, args: &[u8]) -> Result<[u8; 91], String> {
    let req = build_razer_cmd(txn, class, cmd, args);
    dev.send_feature_report(&req).map_err(|e| format!("send failed: {e}"))?;
    let deadline = Instant::now() + Duration::from_millis(150);
    loop {
        std::thread::sleep(Duration::from_millis(2));
        let mut resp = [0u8; 91];
        match dev.get_feature_report(&mut resp) {
            Ok(n) if n >= 9 && (2..=5).contains(&resp[1]) && resp[7] == class && resp[8] == cmd => return Ok(resp),
            Ok(_) => {}
            Err(e) => return Err(format!("read-back failed: {e}")),
        }
        if Instant::now() >= deadline {
            return Err("no final answer from the device within 150 ms".to_string());
        }
    }
}

/// Switches the device mode (class 0x00, cmd 0x04): 3 = stream raw analog
/// key depths, 0 = normal. True if the device confirmed it.
pub(crate) fn set_device_mode(ctrl: &hidapi::HidDevice, model: Model, mode: u8) -> bool {
    matches!(razer_command(ctrl, model.mode_txn(), 0x00, 0x04, &[mode, 0x00]), Ok(resp) if resp[1] == 0x02)
}

/// The current device mode (class 0x00, cmd 0x84), if the device answers.
pub(crate) fn get_device_mode(ctrl: &hidapi::HidDevice, model: Model) -> Option<u8> {
    razer_command(ctrl, model.mode_txn(), 0x00, 0x84, &[0, 0]).ok().filter(|r| r[1] == 0x02).map(|r| r[9])
}

// Build an arbitrary razer_report (91 bytes incl. leading report-ID 0 byte).
// CRC = XOR of struct bytes 2..88 (i.e. buf[3..89] here, after the report-ID byte).
fn build_razer_cmd(txn: u8, class: u8, cmd: u8, args: &[u8]) -> [u8; 91] {
    let mut buf = [0u8; 91];
    buf[2] = txn;
    buf[6] = args.len() as u8; // data_size
    buf[7] = class;
    buf[8] = cmd;
    buf[9..9 + args.len()].copy_from_slice(args);
    let mut crc = 0u8;
    for b in &buf[3..89] {
        crc ^= *b;
    }
    buf[89] = crc;
    buf
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    init_log_file();
    println!("tartarus_driver v{VERSION}");

    let subcommand = env::args().nth(1);
    match subcommand.as_deref() {
        Some("configui") => {
            configui::run_configui_server();
            return;
        }
        Some("tray") => {
            run_tray_mode();
            return;
        }
        Some("emulate") => {
            emulate::run_emulator();
            return;
        }
        Some("sendto") => {
            let rest: Vec<String> = env::args().skip(2).collect();
            targeting::run_sendto(&rest);
            return;
        }
        Some("probe") => {
            // Ctrl+C must reach the probe's own cleanup (it may have put the
            // device in analog mode), not kill the process outright.
            unsafe {
                let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
            }
            let rest: Vec<String> = env::args().skip(2).collect();
            probe::run_probe(&rest);
            return;
        }
        _ => {}
    }

    // Historical one-shot investigation subcommands (`razerheartbeat`,
    // `razermode`, `razerinit`/`razerburst`, `enumall`, and the earlier
    // `rawinputlog`) were removed 2026-07-20 once Phase 1-3 and the
    // Interception-based D-pad/wheel/middle-click remap were all fully
    // verified on real hardware and superseded them — their findings are
    // preserved in `docs/research_internal.md` and this file's other doc comments
    // (e.g. the device-mode-3 unlock sequence right below, and the
    // Interception module doc comment above `run_interception_thread`).
    // Interception's own per-event "[dpad] Interception device N hardware
    // id: ... -> TARTARUS/other" log line gives the same device-
    // classification observability during normal operation that
    // `rawinputlog`/`enumall` used to provide standalone.

    // No argument (the normal day-to-day invocation) -> run indefinitely,
    // stopped only by Ctrl+C/console close (see console_ctrl_handler below).
    // An explicit numeric argument still time-boxes the run, as before —
    // useful for scripted tests. 0 explicitly also means "forever".
    let duration_secs: u64 = subcommand.and_then(|s| s.parse().ok()).unwrap_or(0);
    let run_forever = duration_secs == 0;

    unsafe {
        if SetConsoleCtrlHandler(Some(console_ctrl_handler), true).is_err() {
            eprintln!(
                "WARNING: failed to install Ctrl+C handler — stopping via Ctrl+C may leave a \
                 key stuck down if one happens to be held at that exact moment. Ctrl+C still \
                 works to end the process, just without the usual cleanup."
            );
        }
    }

    let api = HidApi::new().expect("hidapi init failed");
    let model = detect_model_or_exit(&api);
    run_driver(&api, model, run_forever, duration_secs);
}

// `tray` subcommand: a background, console-window-free mode with a system
// tray icon instead (see tray.rs). Detaches the console (best-effort —
// there may not even be one, e.g. if launched from a shortcut) so this
// doesn't leave a window open, starts configui's web server so the tray
// menu's "Open settings" always has something to point the browser at, spawns
// the tray icon itself, then runs the exact same driver loop as the normal
// path — indefinitely, stopped by the tray menu's "Quit" (or Ctrl+C, on the
// off chance a console is still attached after all). The model is detected
// FIRST, before either thread is spawned, so both already see
// device::active() (see detect_model_or_exit).
fn run_tray_mode() {
    detach_console_for_tray_mode();

    let api = HidApi::new().expect("hidapi init failed");
    let model = detect_model_or_exit(&api);

    std::thread::spawn(configui::run_configui_server);
    tray::spawn_tray_icon_thread();

    run_driver(&api, model, true, 0);
}

// Detaches the console (tray mode has no window), then points stdout/stderr
// at NUL. Why the second step (found 2026-11-27): FreeConsole closes the
// console handles but leaves their old VALUES as the process's std handles,
// and Windows recycles closed handle values — so a handle opened later (a
// socket, a HID device, ...) can end up with the same number, and every
// console write would then go to THAT object instead. In practice the first
// eprintln! in tray mode (configui rejecting a request from another origin)
// failed that way, panicked inside std::eprintln!, and killed the configui
// server thread, leaving the settings page down until a restart. Rust's
// stdio looks the std handle up on every write, so redirecting here covers
// every later print. logs/run.log remains the real output.
fn detach_console_for_tray_mode() {
    use std::os::windows::io::IntoRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    unsafe {
        let _ = FreeConsole();
        if let Ok(nul) = std::fs::OpenOptions::new().write(true).open("NUL") {
            // Leaked on purpose: it backs both std handles for the rest of
            // the process's life.
            let nul = HANDLE(nul.into_raw_handle());
            let _ = SetStdHandle(STD_OUTPUT_HANDLE, nul);
            let _ = SetStdHandle(STD_ERROR_HANDLE, nul);
        }
    }
}

// Picks which supported Tartarus this run drives (device::detect: the Pro if
// somehow both are plugged in) and publishes it with device::set_active
// BEFORE any other thread exists — lighting.rs picks the indicator-LED
// transaction id from device::active(), and configui/tray read it for
// display, so none of them may ever observe "not yet detected" while the
// driver is running. No supported device -> a clear error naming both
// models, then exit(1), the same fail-fast startup as before.
fn detect_model_or_exit(api: &HidApi) -> Model {
    let Some(model) = device::detect(api) else {
        let supported: Vec<String> = Model::ALL
            .iter()
            .map(|m| format!("{}: VID {:#06x} / PID {:#06x}", m.name(), device::VID, m.pid()))
            .collect();
        eprintln!(
            "No supported Razer Tartarus found ({}). Is it plugged in?",
            supported.join(", ")
        );
        std::process::exit(1);
    };
    device::set_active(model);
    println!(
        "Detected Razer {} (VID {:#06x} / PID {:#06x}).",
        model.name(),
        device::VID,
        model.pid()
    );
    model
}

// Where run_driver's loop reads key input from, per model.
enum KeyInput {
    // Tartarus Pro: report 0x06 (20 depths) on Interface 1.
    Pro(Vec<(i32, hidapi::HidDevice)>),
    // Tartarus V2 Pro: depth list, thumb buttons and gamepad (v2pro.rs).
    V2Pro(v2pro::V2ProInput),
    // Tartarus V2: its keys arrive on the Interception thread instead.
    None,
}

// How often the V2 Pro's device mode is checked (and analog streaming
// re-enabled if the keypad dropped out of it, e.g. after a USB reset).
const V2_PRO_MODE_CHECK: Duration = Duration::from_secs(5);

// The actual driver loop, shared by the normal (console) invocation and
// `tray` mode. On the Tartarus Pro and V2 Pro: analog-key-read + hysteresis
// + SendInput. On the Tartarus V2 there is nothing to read here (its keys
// are remapped on the Interception thread — dpad.rs/v2keys.rs), so the same
// loop just keeps the config hot-reload, the layer-indicator LED and the
// Ctrl+C/tray shutdown + cleanup running. `duration_secs` is ignored when
// `run_forever` is true.
fn run_driver(api: &HidApi, model: Model, run_forever: bool, duration_secs: u64) {
    // Reverse-engineered 2026-07-18 (see try_razer_mode / docs/research_internal.md
    // §2): the device only streams analog reports on Interface 1
    // after Interface 2 (Razer Control Device) is told to enter "device mode 3"
    // via this class-0x00/cmd-0x04 feature report. Synapse sends this at
    // startup and mode 0 on exit; this is the *entire* lock/unlock mechanism —
    // no Synapse process needs to be running, we just need to send this once.
    // Tartarus V2: no analog stream exists, so no analog interface is opened
    // (and no unlock is sent — see below). Tartarus V2 Pro: the same unlock
    // (on its own control interface) starts its analog stream — v2pro.rs.
    let mut input = match model {
        Model::Pro => KeyInput::Pro(open_analog_devices(api)),
        Model::V2Pro => KeyInput::V2Pro(v2pro::V2ProInput::open_or_exit(api)),
        Model::V2 => KeyInput::None,
    };

    // Phase 4: load config.toml (or built-in placeholder defaults) once,
    // before either the Hypershift hook thread or the Interception thread
    // starts — both read it via cfg() fresh on every event, and v1.0.6's
    // hot-reload (below) is the only thing that ever calls set_cfg() again
    // after this. Loaded here (rather than after the unlock block below)
    // because the lighting command, if any is configured, is sent once at
    // startup right alongside the mode-3 unlock, using the same Interface 2
    // handle.
    set_cfg(config::load());
    let mut config_mtime = config_mtime_now();
    let mut last_reload_check = Instant::now();

    // Kept open (not just a local inside this block) for the lifetime of the
    // function: the layer-indicator LED (below) needs to send a command on
    // every Hypershift press/release, using this same Interface 2 handle.
    // Opened for both models (lighting + layer indicator); only the PID
    // differs (see open_razer_control_device).
    let ctrl = open_razer_control_device(api, model);
    match &ctrl {
        Some(ctrl) => {
            // Pro and V2 Pro. The V2 has no analog stream to unlock (its
            // device mode already reads back as 0x00/normal) and must never
            // be sent this command.
            if model == Model::Pro {
                // Byte-for-byte the hardware-verified Pro unlock, unchanged.
                let cmd = build_razer_cmd(0x01, 0x00, 0x04, &[0x03, 0x00]);
                match ctrl.send_feature_report(&cmd) {
                    Ok(()) => println!("Sent device-mode-3 unlock command to Interface 2."),
                    Err(e) => eprintln!("WARNING: failed to send unlock command: {e} (analog data may not flow)"),
                }
            } else if model.needs_streaming_unlock() {
                if set_device_mode(ctrl, model, 0x03) {
                    println!("{}: analog key streaming on (device mode 3 confirmed).", model.name());
                } else {
                    eprintln!(
                        "WARNING: the {} did not confirm analog mode (device mode 3); its keys may not \
                         work. Unplug and replug it, then restart the driver.",
                        model.name()
                    );
                }
            }
            // The V2 Pro's thumbstick settings stored on the keypad
            // ([thumbstick] stick/orientation; thumbstick.rs).
            if let KeyInput::V2Pro(v2) = &mut input {
                v2.sync_stick_settings(ctrl, model.mode_txn());
            }
            if let Some(lighting_cfg) = &cfg().lighting {
                lighting::apply(ctrl, lighting_cfg);
            }
            if let Some(indicator) = &cfg().layer_indicator {
                // Start in the "off" (Default layer) state; the loop below
                // sends the "on" state the moment Hypershift is first held.
                lighting::set_layer_indicator(ctrl, &indicator.color, false);
            }
        }
        None if model.needs_streaming_unlock() => {
            eprintln!("WARNING: Interface 2 (Razer Control Device) not found; analog data may not flow.")
        }
        None => eprintln!(
            "WARNING: the {}'s Razer control interface (MI_02) was not found or could not be opened; \
             lighting and the layer indicator LED are unavailable (key remapping is unaffected).",
            model.name()
        ),
    }

    if model.has_analog_keys() {
        let opened = match &input {
            KeyInput::Pro(devices) => devices.len(),
            KeyInput::V2Pro(v2) => v2.collection_count(),
            KeyInput::None => 0,
        };
        if run_forever {
            println!(
                "Opened {opened} HID interface(s). Running until Ctrl+C — press keys on the {} now.",
                model.name()
            );
        } else {
            println!(
                "Opened {opened} HID interface(s). Running for {duration_secs}s — press keys on the {} now.",
                model.name()
            );
        }
    } else {
        let how_long = if run_forever {
            "until Ctrl+C".to_string()
        } else {
            format!("for {duration_secs}s")
        };
        println!(
            "{}: digital keys, no analog stream to open — its keys are remapped through the \
             Interception driver. Running {how_long} — press keys on the Tartarus V2 now.",
            model.name()
        );
    }

    // One time base for every `[t=...]` key log line (the Pro's analog loop
    // below and v2keys.rs on the Interception thread), set before that
    // thread exists.
    let start = Instant::now();
    v2keys::set_epoch(start);

    // D-pad / wheel / middle-click remap via the Interception kernel driver
    // (see the module doc comment in dpad.rs for the full design, and
    // README.md "Known limitation / extra setup step" for driver install steps). Phase 3 (docs/DESIGN.md
    // §6②) Hypershift trigger detection now lives INSIDE this too (as of
    // 2026-07-21 — see handle_interception_keyboard in dpad.rs): the old
    // unconditional hook-based approach blocked Alt on every keyboard, not
    // just the Tartarus's, breaking real Alt+Tab while the driver ran.
    // dpad::run_interception_thread only falls back to
    // hypershift::spawn_hypershift_hook_thread() itself, internally, if
    // Interception isn't installed/running. On the Tartarus V2 this thread
    // is also what remaps the 20 main keys (v2keys.rs) — without
    // Interception they type their onboard defaults (dpad.rs warns loudly).
    // The V2 Pro has no D-pad or wheel and reports its keys and Hypershift
    // button on HID collections read right here; on it this thread only
    // blocks the onboard keymap it types on its own (firmware 1.2), and
    // never falls back to the hook (which would block every Alt).
    dpad::spawn_interception_thread();
    let mut last_mode_check = Instant::now();

    // NOTE: reading these HidDevice handles from a *different* thread than the
    // one that opened them silently returned zero reports in testing on
    // Windows (2026-07-18) even though the exact same read loop works fine
    // on the opening thread. So for now this stays single-threaded: read +
    // hysteresis + SendInput all happen in the same loop. Revisit docs/DESIGN.md's
    // two-thread split later if this turns out to matter for latency.
    // Per-key "logically down" tracking. Some(binding) = down, storing the
    // key (and any combo modifiers) actually sent at press time, so KeyUp
    // (normal, forced-by-layer-exit, or forced-at-shutdown) always releases
    // under the keymap the key was pressed with, even if the layer changed in
    // between.
    // (Always empty on the V2 — `devices` is — so every use of it below is a
    // harmless no-op there; the V2's held keys live in v2keys.rs.)
    let mut pressed: [Option<KeyBinding>; NUM_KEYS] = [None; NUM_KEYS];
    let mut layer_prev: usize = 0;
    let deadline = Duration::from_secs(duration_secs);
    let mut buf = [0u8; 64];
    // Pro: 500us, the hardware-verified analog polling cadence. V2: nothing
    // is polled here at all (reload check, LED, shutdown flag only), so a
    // slightly longer tick just avoids waking 2000x/s for no reason.
    let tick = if model.has_analog_keys() {
        Duration::from_micros(500)
    } else {
        Duration::from_millis(2)
    };

    while !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) && (run_forever || start.elapsed() < deadline) {
        // v1.0.6 hot-reload: check config.toml's mtime at most once/sec (a
        // stat() syscall on every 500us tick would be wasteful; ~1s is
        // still plenty responsive for "saved via configui or a text
        // editor"). try_reload() either returns a fully-parsed new config
        // (swapped in below) or None (old config kept as-is) — see its doc
        // comment in config/load.rs for why a syntax error must never fall back
        // to hardcoded defaults on a live reload the way startup's load()
        // does.
        if last_reload_check.elapsed() >= Duration::from_secs(1) {
            last_reload_check = Instant::now();
            let mtime = config_mtime_now();
            if mtime != config_mtime {
                config_mtime = mtime;
                match config::try_reload() {
                    Some(new_cfg) => {
                        set_cfg(new_cfg);
                        println!("config.toml reloaded — new settings now active.");
                        // Any keymap/actuation/layer meaning a currently-held
                        // key had may no longer be valid under the new
                        // config: force a clean reset, same spirit as the
                        // "returned to Default" edge below.
                        force_keyup_on_layer_change(&mut pressed, start);
                        hypershift::CURRENT_LAYER.store(0, Ordering::SeqCst);
                        // Same reset for any held Tartarus V2 key (after the
                        // layer reset, so v2keys takes Default as its new
                        // baseline rather than seeing a return-to-Default).
                        v2keys::release_all();
                        // And any key the V2 Pro's thumbstick is holding (its
                        // mode or keys may have changed).
                        if let KeyInput::V2Pro(v2) = &mut input {
                            v2.release_stick_keys();
                        }
                        if let Some(ctrl) = &ctrl {
                            if let KeyInput::V2Pro(v2) = &mut input {
                                v2.sync_stick_settings(ctrl, model.mode_txn());
                            }
                            if let Some(lighting_cfg) = &cfg().lighting {
                                lighting::apply(ctrl, lighting_cfg);
                            }
                            if let Some(indicator) = &cfg().layer_indicator {
                                lighting::set_layer_indicator(ctrl, &indicator.color, false);
                            }
                        }
                    }
                    None => eprintln!(
                        "WARNING: config.toml changed but could not be reloaded (missing or \
                         invalid TOML) — keeping the previous settings until this is fixed."
                    ),
                }
            }
        }

        let layer = hypershift::CURRENT_LAYER.load(Ordering::SeqCst) as usize;

        // On any Hyper Shift layer change: reflect it on the indicator LED
        // (if configured — on for any non-Default layer, off for Default;
        // TASK-009: unverified on real hardware whether this LED actually
        // lights, kept as a harmless opt-in regardless).
        if layer != layer_prev
            && let Some(ctrl) = &ctrl
            && let Some(indicator) = &cfg().layer_indicator
        {
            lighting::set_layer_indicator(ctrl, &indicator.color, layer != 0);
        }
        // Belt and braces for the Tartarus V2: the Interception thread
        // already pushes every Hyper Shift edge to v2keys itself (dpad.rs),
        // but any layer change this loop notices is pushed too, so a change
        // from any other source still releases held V2 keys promptly.
        // v2keys reads the layer itself under its own lock (never this
        // possibly-stale `layer`), so this can't fake a transition; with no
        // V2 key held (always, on a Pro) it does nothing.
        if layer != layer_prev {
            v2keys::sync_layer();
        }
        // Force-send KeyUp for every key still logically down, but ONLY on
        // the transition back to Default (from any other layer) — NOT on
        // every transition. This matches the original, hardware-verified
        // momentary design exactly (docs/DESIGN.md §6② step 3): a key already
        // held when Hyper Shift engages keeps sending whatever it was
        // pressed with for the rest of that hold, and only gets forcibly
        // reset when the layer returns to Default. v1.0.5 initially
        // generalized this to fire on EVERY transition (including the
        // Default->Layer1 press edge), which turned out to be a real
        // regression: an analog key already held under Default would get an
        // immediate KeyUp+KeyDown pair the instant Hyper Shift engaged,
        // visibly sending BOTH the Default and Layer1 key in quick
        // succession (e.g. "1" then "6") instead of a clean switch —
        // reverted back to this narrower, originally-verified condition.
        if layer_prev != 0 && layer == 0 {
            force_keyup_on_layer_change(&mut pressed, start);
        }
        layer_prev = layer;

        match &mut input {
            KeyInput::Pro(devices) => {
                for (_interface, device) in devices.iter() {
                    if let Ok(len) = device.read(&mut buf) {
                        if len < 1 + PRO_KEYS || buf[0] != ANALOG_REPORT_ID {
                            continue;
                        }
                        let mut depths = [0u8; NUM_KEYS];
                        depths[..PRO_KEYS].copy_from_slice(&buf[1..1 + PRO_KEYS]);
                        process_key_depths(&depths, layer, &mut pressed, start);
                    }
                }
            }
            KeyInput::V2Pro(v2) => {
                v2.poll(layer, &mut pressed, start);
                // Re-enable analog streaming if the keypad dropped out of it.
                if last_mode_check.elapsed() >= V2_PRO_MODE_CHECK
                    && let Some(ctrl) = &ctrl
                {
                    last_mode_check = Instant::now();
                    if let Some(mode) = get_device_mode(ctrl, model)
                        && mode != 0x03
                    {
                        let ok = set_device_mode(ctrl, model, 0x03);
                        println!(
                            "{}: device mode was {mode}, switched back to analog mode 3 ({}).",
                            model.name(),
                            if ok { "confirmed" } else { "NOT confirmed" }
                        );
                    }
                }
            }
            KeyInput::None => {}
        }
        std::thread::sleep(tick);
    }

    // Safety: force-release any key still held when the loop ends so we
    // never leave a stuck key pressed on the OS.
    for slot in pressed.iter_mut() {
        if let Some(binding) = slot.take() {
            combo::release(binding);
        }
    }
    dpad::release_held_dpad_test_keys();
    // Tartarus V2 keys too. shutdown() (not just release_all()) also makes
    // v2keys ignore any key pressed in the last moments before the process
    // exits, which would otherwise be sent down and never released.
    v2keys::shutdown();
    if let KeyInput::V2Pro(v2) = &mut input {
        v2.release_stick_keys();
        // Back to the keypad's own onboard behavior right away (it would also
        // drop analog mode by itself once this process exits).
        if let Some(ctrl) = &ctrl {
            let ok = set_device_mode(ctrl, model, 0x00);
            println!("{}: back to normal mode ({}).", model.name(), if ok { "confirmed" } else { "not confirmed" });
        }
    }
    // Any combo modifier still held (e.g. Hyper Shift's modifier_key while
    // the button is down).
    combo::release_all();
    // Anything still held on a [targeting] background route.
    targeting::release_all();

    println!("Done.");
}
