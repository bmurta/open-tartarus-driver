// `probe` subcommand: a guided discovery session for a Razer device this
// driver doesn't support yet. Written for the Razer Tartarus V2 Pro (PID
// 0x02EB, first seen 2026-11-30), whose input format nothing public
// documents. Usage: `tartarus_driver probe [PID in hex, default 02EB]`.
//
// It walks the user through pressing controls (the STEPS table below) while
// recording, to logs/probe.log (its own file, never truncated mid-session
// like run.log):
//   - every keyboard/mouse stroke from the device, via Interception's RAW C
//     bindings (interception-sys) — the safe `interception` wrapper maps
//     unknown scan codes to Esc, which would hide exactly what we're after.
//     The device's strokes are SUPPRESSED while the probe runs; every other
//     device's strokes are forwarded untouched. Which device holds which of
//     Interception's 20 slots is logged too (it only has 10 keyboard slots);
//   - every keystroke Windows sees at all, from a low-level keyboard hook —
//     it can't tell devices apart, but it sees keystrokes Interception may
//     not (the user is told not to touch the normal keyboard mid-step);
//   - every changed input report from each HID collection Windows lets us
//     read, plus how many reports arrived;
//   - XInput controller state (the thumbstick is an Xbox controller to
//     Windows);
//   - answers to read-only Razer control commands (firmware version, device
//     mode), to find the control collection and its transaction id.
// Steps marked `analog` first switch the device to "device mode 3" — the
// command that makes the Tartarus Pro stream raw analog key depths
// (main.rs), and round 1 showed the V2 Pro does the same. Device mode is
// not persistent, and the probe always switches back to mode 0 before a
// normal step and on the way out, including on Ctrl+C. Nothing ever writes
// the device's onboard profiles or memory.
//
// Round 1 (2026-11-30, local logs/probe-round1.log) found the analog stream (MI_01
// Col07, report 0x0B), the control channel (MI_03, txn 0x1F), the thumbstick
// (XInput right stick, rotated 90°) and thumb-button reports (Col03 0x04,
// Col04 0x05). Round 2 mapped the analog key indices and the thumb buttons
// (logs/probe-round2.log). The current STEPS are round 3: what the
// thumbstick does in each of the keypad's own input modes (class 0x02 cmd
// 0x39: 0 = true analog, 1 = 4-way, presumably 2 = 8-way) — whether the
// Xbox controller stick goes quiet outside true analog, and what the
// keypad sends instead. The probe puts the input mode back the way it
// found it on the way out.

use crate::{build_razer_cmd, SHUTDOWN_REQUESTED};
use hidapi::{HidApi, HidDevice};
use interception_sys as ffi;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufWriter, Write};
use std::os::raw::c_int;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL,
};

const VID: u16 = 0x1532;
const DEFAULT_PID: u16 = 0x02EB;

// Transaction ids Razer devices are known to answer on (0x1f Pro/V2
// lighting, 0xff V2 profile LEDs, 0x3f / 0x9f / 0x08 / 0x01 other models).
const TXN_CANDIDATES: [u8; 6] = [0x1F, 0x3F, 0xFF, 0x9F, 0x08, 0x01];

// Per collection per step: enough to see a stream's shape without
// producing a multi-hundred-MB log from an 8 kHz device.
const MAX_LOGGED_REPORTS_PER_STEP: usize = 6000;
const MAX_LOGGED_MOUSE_STROKES_PER_STEP: usize = 2000;

// ---------------------------------------------------------------------------
// The guided steps
// ---------------------------------------------------------------------------

struct StepDef {
    name: &'static str,
    /// Run with the device in device mode 3 (raw analog stream).
    analog: bool,
    /// Thumbstick input mode to set on the active onboard profile first
    /// (StickInput), or None to leave it.
    stick_input: Option<u8>,
    lines: &'static [&'static str],
}

const STEPS: &[StepDef] = &[
    StepDef {
        name: "stick-true-analog",
        analog: true,
        stick_input: Some(0),
        lines: &[
            "STEP 1 of 3 — THUMBSTICK, TRUE ANALOG (the way it is now)",
            "  Don't touch your normal keyboard during a step (until you press Enter).",
            "  Push the thumbstick all the way UP and hold it about 1 second, let go, count to 2.",
            "  Then the same for RIGHT, then DOWN, then LEFT. Then click the stick in once.",
            "  Then press Enter. (Type q and Enter at any point to stop.)",
        ],
    },
    StepDef {
        name: "stick-4-way",
        analog: true,
        stick_input: Some(1),
        lines: &[
            "STEP 2 of 3 — THUMBSTICK, 4-WAY MODE",
            "  Same again: UP (hold 1 s, let go, count to 2), RIGHT, DOWN, LEFT, then click it once.",
            "  Then press Enter.",
        ],
    },
    StepDef {
        name: "stick-8-way",
        analog: true,
        stick_input: Some(2),
        lines: &[
            "STEP 3 of 3 — THUMBSTICK, 8-WAY MODE (if the line above says it was refused, just press Enter)",
            "  Same again: UP, RIGHT, DOWN, LEFT (hold each 1 s, count to 2 between), then push",
            "  diagonally UP-RIGHT and hold 1 s, then click it once.",
            "  Then press Enter.",
        ],
    },
];

// 0 = setup, 1..=STEPS.len() = that step, anything after = done.
static STEP: AtomicUsize = AtomicUsize::new(0);
static STOP_INTERCEPTION: AtomicBool = AtomicBool::new(false);

fn step_name() -> &'static str {
    match STEP.load(Ordering::SeqCst) {
        0 => "setup",
        n if n <= STEPS.len() => STEPS[n - 1].name,
        _ => "done",
    }
}

// ---------------------------------------------------------------------------
// logs/probe.log
// ---------------------------------------------------------------------------

struct ProbeLog {
    file: Mutex<BufWriter<File>>,
    start: Instant,
}

static LOG: OnceLock<ProbeLog> = OnceLock::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn log(line: impl AsRef<str>) {
    if let Some(l) = LOG.get() {
        let t = l.start.elapsed().as_secs_f64();
        let _ = writeln!(lock(&l.file), "[{t:>9.4}] {}", line.as_ref());
    }
}

fn flush_log() {
    if let Some(l) = LOG.get() {
        let _ = lock(&l.file).flush();
    }
}

/// Console + log.
fn say(line: impl AsRef<str>) {
    let line = line.as_ref();
    let _ = writeln!(std::io::stdout(), "{line}");
    log(line);
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------------------
// Interception (raw bindings): record + suppress the device's strokes
// ---------------------------------------------------------------------------

/// One distinct key seen in a step, for the end-of-step summary.
#[derive(Clone, PartialEq, Eq)]
struct KeySeen {
    iface: String,
    code: u16,
    e0: bool,
    e1: bool,
}

struct StrokeStats {
    keys_in_order: Vec<KeySeen>,
    key_strokes: usize,
    mouse_strokes: usize,
    hook_events: usize,
}

const EMPTY_STATS: StrokeStats = StrokeStats { keys_in_order: Vec::new(), key_strokes: 0, mouse_strokes: 0, hook_events: 0 };
static STROKES: Mutex<StrokeStats> = Mutex::new(EMPTY_STATS);

unsafe extern "C" fn is_keyboard(device: c_int) -> c_int {
    unsafe { ffi::interception_is_keyboard(device) }
}

unsafe extern "C" fn is_mouse(device: c_int) -> c_int {
    unsafe { ffi::interception_is_mouse(device) }
}

fn hardware_id(ctx: ffi::InterceptionContext, device: c_int) -> Option<String> {
    let mut buf = [0u8; 2048];
    let written = unsafe { ffi::interception_get_hardware_id(ctx, device, buf.as_mut_ptr().cast(), buf.len() as u32) } as usize;
    if written == 0 || written >= buf.len() {
        return None;
    }
    let words: Vec<u16> = buf[..written].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    Some(String::from_utf16_lossy(&words).trim_end_matches('\0').to_string())
}

/// "MI_01 Col01" from "HID\VID_1532&PID_02EB&REV_0101&MI_01&Col01".
fn interface_label(hwid: &str) -> String {
    let parts: Vec<&str> = hwid
        .split(['&', '\\'])
        .filter(|p| p.starts_with("MI_") || p.to_ascii_lowercase().starts_with("col") || p.starts_with("IG_"))
        .collect();
    if parts.is_empty() { "(no MI_)".to_string() } else { parts.join(" ") }
}

fn run_interception(pid: u16) {
    if unsafe { LoadLibraryW(w!("interception.dll")) }.is_err() {
        say("  ! interception.dll could not be loaded — Interception can't record anything.");
        return;
    }
    let ctx = unsafe { ffi::interception_create_context() };
    if ctx.is_null() {
        say("  ! The Interception driver is not running — Interception can't record anything.");
        return;
    }
    let marker = format!("PID_{pid:04X}");
    // Interception has 10 keyboard (1-10) and 10 mouse (11-20) slots; a
    // device without a slot is invisible to it.
    let mut slots_for_device = Vec::new();
    for device in 1..=20 {
        let id = hardware_id(ctx, device);
        if let Some(id) = &id
            && id.to_ascii_uppercase().contains(&marker)
        {
            slots_for_device.push(device);
        }
        log(format!(
            "INTERCEPTION slot {device:>2} ({}): {}",
            if device <= 10 { "keyboard" } else { "mouse" },
            id.as_deref().unwrap_or("(empty)")
        ));
    }
    say(format!(
        "  Interception slots held by the keypad: {}",
        if slots_for_device.is_empty() { "NONE".to_string() } else { format!("{slots_for_device:?}") }
    ));
    unsafe {
        ffi::interception_set_filter(ctx, Some(is_keyboard), 0xFFFF);
        ffi::interception_set_filter(ctx, Some(is_mouse), 0xFFFF);
    }
    // device index -> Some(interface label) if it is the probed device.
    let mut devices: HashMap<c_int, Option<String>> = HashMap::new();
    let mut mouse_logged = 0usize;
    let mut mouse_logged_step = 0usize;

    while !STOP_INTERCEPTION.load(Ordering::SeqCst) {
        let device = unsafe { ffi::interception_wait_with_timeout(ctx, 100) };
        if unsafe { ffi::interception_is_invalid(device) } != 0 {
            continue;
        }
        let mut stroke: ffi::InterceptionStroke = [0; 20];
        if unsafe { ffi::interception_receive(ctx, device, &mut stroke, 1) } <= 0 {
            continue;
        }
        let ours = devices
            .entry(device)
            .or_insert_with(|| {
                let id = hardware_id(ctx, device)?;
                id.to_ascii_uppercase().contains(&marker).then(|| {
                    log(format!("INTERCEPTION device {device} = probed device: {id}"));
                    interface_label(&id)
                })
            })
            .clone();
        let Some(iface) = ours else {
            unsafe { ffi::interception_send(ctx, device, &stroke, 1) };
            continue;
        };
        if unsafe { ffi::interception_is_keyboard(device) } != 0 {
            let k: ffi::InterceptionKeyStroke = unsafe { std::ptr::read_unaligned(stroke.as_ptr().cast()) };
            let up = k.state & 1 != 0;
            let e0 = k.state & 2 != 0;
            let e1 = k.state & 4 != 0;
            log(format!(
                "KEY  [{}] dev={device} {iface:<12} code=0x{:02X}{}{} {} state=0x{:02X} info=0x{:X}",
                step_name(),
                k.code,
                if e0 { " E0" } else { "" },
                if e1 { " E1" } else { "" },
                if up { "UP  " } else { "DOWN" },
                k.state,
                k.information
            ));
            let mut stats = lock(&STROKES);
            stats.key_strokes += 1;
            let seen = KeySeen { iface: iface.clone(), code: k.code, e0, e1 };
            if !up && !stats.keys_in_order.contains(&seen) {
                stats.keys_in_order.push(seen);
            }
        } else {
            let m: ffi::InterceptionMouseStroke = unsafe { std::ptr::read_unaligned(stroke.as_ptr().cast()) };
            let step = STEP.load(Ordering::SeqCst);
            if step != mouse_logged_step {
                mouse_logged = 0;
                mouse_logged_step = step;
            }
            if mouse_logged < MAX_LOGGED_MOUSE_STROKES_PER_STEP {
                mouse_logged += 1;
                log(format!(
                    "MOUSE [{}] dev={device} {iface:<12} state=0x{:04X} flags=0x{:04X} rolling={} x={} y={}",
                    step_name(),
                    m.state,
                    m.flags,
                    m.rolling,
                    m.x,
                    m.y
                ));
            }
            lock(&STROKES).mouse_strokes += 1;
        }
        // Suppressed: the probed device's strokes never reach Windows.
    }
    unsafe { ffi::interception_destroy_context(ctx) };
}

// ---------------------------------------------------------------------------
// Low-level keyboard hook: every keystroke Windows sees, from any device
// ---------------------------------------------------------------------------

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let e = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let flags = e.flags.0;
        log(format!(
            "LLHOOK [{}] vk=0x{:02X} scan=0x{:02X}{} {}{}",
            step_name(),
            e.vkCode,
            e.scanCode,
            if flags & 0x01 != 0 { " ext" } else { "" },
            if flags & 0x80 != 0 { "UP  " } else { "DOWN" },
            if flags & 0x10 != 0 { " (injected)" } else { "" }
        ));
        lock(&STROKES).hook_events += 1;
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn spawn_keyboard_hook() {
    std::thread::spawn(|| unsafe {
        let hinstance = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        if let Err(e) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), hinstance, 0) {
            say(format!("  ! keyboard hook failed ({e}) — keystrokes Interception misses won't be recorded."));
            return;
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
    });
}

// ---------------------------------------------------------------------------
// HID collections: raw input reports
// ---------------------------------------------------------------------------

struct Reader {
    label: String,
    dev: HidDevice,
    last: Vec<u8>,
    reports: usize,
    changed: usize,
    logged: usize,
}

fn collection_label(info: &hidapi::DeviceInfo) -> String {
    let path = info.path().to_string_lossy().to_ascii_uppercase();
    let col = path.split(['&', '#']).find(|p| p.starts_with("COL")).map(|c| format!(" {c}")).unwrap_or_default();
    format!("MI_{:02}{col} UP={:04X} U={:04X}", info.interface_number(), info.usage_page(), info.usage())
}

fn is_os_owned(info: &hidapi::DeviceInfo) -> bool {
    info.usage_page() == 0x0001 && (info.usage() == 0x0002 || info.usage() == 0x0006)
}

fn poll_readers(readers: &mut [Reader]) {
    let mut buf = [0u8; 256];
    for r in readers.iter_mut() {
        // Drain what's queued, bounded so one chatty collection can't
        // starve the rest.
        for _ in 0..256 {
            match r.dev.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    r.reports += 1;
                    if buf[..n] != r.last[..] {
                        r.changed += 1;
                        if r.logged < MAX_LOGGED_REPORTS_PER_STEP {
                            r.logged += 1;
                            log(format!("HID  [{}] {} len={n}: {}", step_name(), r.label, hex(&buf[..n])));
                        }
                        r.last = buf[..n].to_vec();
                    }
                }
                Err(_) => break,
            }
        }
    }
}

// ---------------------------------------------------------------------------
// XInput
// ---------------------------------------------------------------------------

#[derive(Default, Clone, Copy)]
struct PadSnapshot {
    connected: bool,
    buttons: u16,
    lt: u8,
    rt: u8,
    lx: i16,
    ly: i16,
    rx: i16,
    ry: i16,
}

fn read_pad(index: u32) -> PadSnapshot {
    let mut st = XINPUT_STATE::default();
    if unsafe { XInputGetState(index, &mut st) } != 0 {
        return PadSnapshot::default();
    }
    let g = st.Gamepad;
    PadSnapshot {
        connected: true,
        buttons: g.wButtons.0,
        lt: g.bLeftTrigger,
        rt: g.bRightTrigger,
        lx: g.sThumbLX,
        ly: g.sThumbLY,
        rx: g.sThumbRX,
        ry: g.sThumbRY,
    }
}

fn moved(a: i16, b: i16) -> bool {
    (a as i32 - b as i32).abs() > 1500
}

fn poll_pads(last: &mut [PadSnapshot; 4], changes: &mut usize) {
    for (i, prev) in last.iter_mut().enumerate() {
        let now = read_pad(i as u32);
        let significant = now.connected != prev.connected
            || now.buttons != prev.buttons
            || now.lt != prev.lt
            || now.rt != prev.rt
            || moved(now.lx, prev.lx)
            || moved(now.ly, prev.ly)
            || moved(now.rx, prev.rx)
            || moved(now.ry, prev.ry);
        if significant {
            *changes += 1;
            log(format!(
                "XINPUT [{}] pad{i} connected={} buttons=0x{:04X} LT={} RT={} L=({}, {}) R=({}, {})",
                step_name(),
                now.connected,
                now.buttons,
                now.lt,
                now.rt,
                now.lx,
                now.ly,
                now.rx,
                now.ry
            ));
            *prev = now;
        }
    }
}

// ---------------------------------------------------------------------------
// Razer control channel
// ---------------------------------------------------------------------------

const STATUS_NAMES: [&str; 6] = ["new", "busy", "success", "failure", "timeout", "not supported"];

/// Sends one razer_report and returns the device's final response (status
/// 0x02-0x05 echoing this class/cmd), or the last thing read on timeout.
fn razer_command(dev: &HidDevice, txn: u8, class: u8, cmd: u8, args: &[u8]) -> Result<[u8; 91], String> {
    let req = build_razer_cmd(txn, class, cmd, args);
    dev.send_feature_report(&req).map_err(|e| format!("send failed: {e}"))?;
    let deadline = Instant::now() + Duration::from_millis(150);
    let mut last = [0u8; 91];
    loop {
        std::thread::sleep(Duration::from_millis(2));
        let mut resp = [0u8; 91];
        match dev.get_feature_report(&mut resp) {
            Ok(n) if n >= 9 => {
                last = resp;
                if (2..=5).contains(&resp[1]) && resp[7] == class && resp[8] == cmd {
                    return Ok(resp);
                }
            }
            Ok(_) => {}
            Err(e) => return Err(format!("read-back failed: {e}")),
        }
        if Instant::now() >= deadline {
            return Err(format!("no final answer within 150 ms (last read: {})", hex(&last[..12])));
        }
    }
}

fn describe_response(resp: &[u8; 91]) -> String {
    let status = STATUS_NAMES.get(resp[1] as usize).copied().unwrap_or("?");
    let size = (resp[6] as usize).min(80);
    format!("status=0x{:02X} ({status}) txn=0x{:02X} size={} args=[{}]", resp[1], resp[2], resp[6], hex(&resp[9..9 + size]))
}

struct Control {
    dev: HidDevice,
    label: String,
    txn: u8,
}

/// Finds the collection + transaction id that answers a firmware-version
/// query (class 0x00, cmd 0x81 — read-only). Tries the device's
/// interface-3 collections, then its mouse-usage collection (where the
/// Tartarus Pro/V2 have their control channel).
fn find_control(api: &HidApi, pid: u16) -> Option<Control> {
    let mut candidates: Vec<hidapi::DeviceInfo> = api
        .device_list()
        .filter(|d| d.vendor_id() == VID && d.product_id() == pid)
        .filter(|d| d.interface_number() == 3 || (d.usage_page() == 0x0001 && d.usage() == 0x0002))
        .cloned()
        .collect();
    candidates.sort_by_key(|d| d.interface_number() != 3);
    for info in candidates {
        let label = collection_label(&info);
        let dev = match info.open_device(api) {
            Ok(d) => d,
            Err(e) => {
                say(format!("  control: {label}: cannot open ({e})"));
                continue;
            }
        };
        for txn in TXN_CANDIDATES {
            match razer_command(&dev, txn, 0x00, 0x81, &[0, 0]) {
                Ok(resp) => {
                    log(format!("CONTROL {label} txn=0x{txn:02X} firmware query -> {}", describe_response(&resp)));
                    if resp[1] == 0x02 {
                        say(format!(
                            "  control: {label} answers on transaction id 0x{txn:02X} — firmware v{}.{}",
                            resp[9], resp[10]
                        ));
                        return Some(Control { dev, label, txn });
                    }
                }
                Err(e) => log(format!("CONTROL {label} txn=0x{txn:02X} firmware query -> {e}")),
            }
        }
        say(format!("  control: {label}: no transaction id got a success answer (details in probe.log)"));
    }
    None
}

fn query_device_mode(c: &Control) -> Option<u8> {
    match razer_command(&c.dev, c.txn, 0x00, 0x84, &[0, 0]) {
        Ok(resp) => {
            log(format!("CONTROL {} get device mode -> {}", c.label, describe_response(&resp)));
            (resp[1] == 0x02).then_some(resp[9])
        }
        Err(e) => {
            log(format!("CONTROL {} get device mode -> {e}", c.label));
            None
        }
    }
}

fn set_device_mode(c: &Control, mode: u8) -> bool {
    match razer_command(&c.dev, c.txn, 0x00, 0x04, &[mode, 0x00]) {
        Ok(resp) => {
            log(format!("CONTROL {} set device mode {mode} -> {}", c.label, describe_response(&resp)));
            resp[1] == 0x02
        }
        Err(e) => {
            log(format!("CONTROL {} set device mode {mode} -> {e}", c.label));
            false
        }
    }
}

/// Tracks the device mode the probe put the keypad in, and puts it back
/// into mode 0 when dropped, however the probe ends.
struct ModeSwitch<'a> {
    control: Option<&'a Control>,
    analog: bool,
}

impl ModeSwitch<'_> {
    fn set_analog(&mut self, analog: bool) {
        let Some(c) = self.control else {
            if analog {
                say("  (No control channel found, so this step runs in normal mode.)");
            }
            return;
        };
        if analog == self.analog {
            return;
        }
        let ok = set_device_mode(c, if analog { 0x03 } else { 0x00 });
        let mode = query_device_mode(c);
        self.analog = analog && ok;
        say(format!(
            "  (Keypad switched to {} mode: {}; device mode reads {}.)",
            if analog { "raw analog" } else { "normal" },
            if ok { "confirmed" } else { "NOT confirmed" },
            mode.map_or("unknown".to_string(), |m| m.to_string())
        ));
        if !analog && !ok {
            say("  ! If the keypad's keys don't type after the probe, unplug it and plug it back in.");
        }
    }
}

impl Drop for ModeSwitch<'_> {
    fn drop(&mut self) {
        self.set_analog(false);
    }
}

// The keypad's thumbstick input mode (firmware 1.2+; see thumbstick.rs):
// class 0x02 cmd 0x39 on the active onboard profile, args [profile, mode];
// read with cmd 0xB9 and args [profile, 0]. The active profile is class 0x05
// cmd 0x84 (args [0] -> [profile]).
const STICK_INPUT_NAMES: [&str; 3] = ["true analog", "4-way", "8-way"];

fn stick_input_name(mode: u8) -> String {
    STICK_INPUT_NAMES.get(mode as usize).map_or(format!("mode {mode}"), |n| n.to_string())
}

/// The active profile and its thumbstick input mode.
fn read_stick_input(c: &Control) -> Option<(u8, u8)> {
    let profile = match razer_command(&c.dev, c.txn, 0x05, 0x84, &[0]) {
        Ok(resp) => {
            log(format!("CONTROL {} get active profile -> {}", c.label, describe_response(&resp)));
            (resp[1] == 0x02).then_some(resp[9])?
        }
        Err(e) => {
            log(format!("CONTROL {} get active profile -> {e}", c.label));
            return None;
        }
    };
    match razer_command(&c.dev, c.txn, 0x02, 0xB9, &[profile, 0]) {
        Ok(resp) => {
            log(format!("CONTROL {} get stick input mode (profile {profile}) -> {}", c.label, describe_response(&resp)));
            (resp[1] == 0x02).then_some((profile, resp[10]))
        }
        Err(e) => {
            log(format!("CONTROL {} get stick input mode (profile {profile}) -> {e}", c.label));
            None
        }
    }
}

/// Puts the thumbstick input mode where a step wants it, and back to what
/// it was when dropped, however the probe ends.
struct StickInput<'a> {
    control: Option<&'a Control>,
    /// (profile, input mode) as found; None if it couldn't be read, in
    /// which case nothing is ever written.
    found: Option<(u8, u8)>,
    current: Option<u8>,
}

impl StickInput<'_> {
    fn set(&mut self, mode: Option<u8>) {
        let (Some(c), Some((profile, _)), Some(mode)) = (self.control, self.found, mode) else {
            if mode.is_some() && self.found.is_none() {
                say("  (The thumbstick input mode couldn't be read, so it isn't changed for this step.)");
            }
            return;
        };
        if self.current == Some(mode) {
            return;
        }
        let result = razer_command(&c.dev, c.txn, 0x02, 0x39, &[profile, mode]);
        match &result {
            Ok(resp) => log(format!("CONTROL {} set stick input mode {mode} -> {}", c.label, describe_response(resp))),
            Err(e) => log(format!("CONTROL {} set stick input mode {mode} -> {e}", c.label)),
        }
        let now = read_stick_input(c).map(|(_, m)| m);
        if now.is_some() {
            self.current = now;
        }
        let ok = matches!(&result, Ok(resp) if resp[1] == 0x02) && now == Some(mode);
        say(format!(
            "  (Thumbstick input mode -> {}: {}; it now reads {}.)",
            stick_input_name(mode),
            if ok { "confirmed" } else { "REFUSED or not confirmed" },
            now.map_or("unknown".to_string(), stick_input_name)
        ));
        std::thread::sleep(Duration::from_millis(300));
    }
}

impl Drop for StickInput<'_> {
    fn drop(&mut self) {
        if let Some((_, original)) = self.found {
            self.set(Some(original));
        }
    }
}

// ---------------------------------------------------------------------------
// Main flow
// ---------------------------------------------------------------------------

enum Input {
    Line(String),
    Closed,
}

fn spawn_stdin_reader() -> Receiver<Input> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            // Piped input (PowerShell) can start with a UTF-8 BOM.
            let line = line.trim_start_matches('\u{feff}').to_string();
            if tx.send(Input::Line(line)).is_err() {
                return;
            }
        }
        let _ = tx.send(Input::Closed);
    });
    rx
}

/// Polls everything until the user presses Enter. Returns the typed line,
/// or None if the probe should stop (stdin closed, Ctrl+C, "q").
fn run_step(index: usize, input: &Receiver<Input>, readers: &mut [Reader], pads: &mut [PadSnapshot; 4]) -> Option<String> {
    STEP.store(index + 1, Ordering::SeqCst);
    *lock(&STROKES) = EMPTY_STATS;
    for r in readers.iter_mut() {
        r.reports = 0;
        r.changed = 0;
        r.logged = 0;
    }
    log(format!("===== STEP {} =====", step_name()));
    let mut pad_changes = 0usize;
    let mut last_pad_poll = Instant::now() - Duration::from_secs(1);
    let answer = loop {
        if SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
            break None;
        }
        match input.try_recv() {
            Ok(Input::Line(l)) if l.trim().eq_ignore_ascii_case("q") => break None,
            Ok(Input::Line(l)) => break Some(l),
            Ok(Input::Closed) | Err(TryRecvError::Disconnected) => break None,
            Err(TryRecvError::Empty) => {}
        }
        poll_readers(readers);
        if last_pad_poll.elapsed() >= Duration::from_millis(8) {
            last_pad_poll = Instant::now();
            poll_pads(pads, &mut pad_changes);
        }
        std::thread::sleep(Duration::from_micros(500));
    };
    summarize(readers, pad_changes);
    if let Some(note) = &answer
        && !note.trim().is_empty()
    {
        log(format!("USER NOTE [{}]: {note}", step_name()));
    }
    flush_log();
    answer
}

fn summarize(readers: &[Reader], pad_changes: usize) {
    let stats = lock(&STROKES);
    log(format!("----- summary of step {} -----", step_name()));
    let keys: Vec<String> = stats
        .keys_in_order
        .iter()
        .map(|k| format!("{}:0x{:02X}{}{}", k.iface, k.code, if k.e0 { "E0" } else { "" }, if k.e1 { "E1" } else { "" }))
        .collect();
    say(format!(
        "  -> Interception: {} distinct keys ({} key strokes, {} mouse strokes); keyboard hook: {} events; \
         controller: {} changes",
        keys.len(),
        stats.key_strokes,
        stats.mouse_strokes,
        stats.hook_events,
        pad_changes
    ));
    log(format!("distinct keys in first-press order: {}", keys.join(", ")));
    for r in readers {
        log(format!("collection {}: {} reports, {} changed", r.label, r.reports, r.changed));
        if r.reports > 0 {
            say(format!("     {}: {} reports ({} changed)", r.label, r.reports, r.changed));
        }
    }
}

pub fn run_probe(args: &[String]) {
    let pid = match args.first() {
        None => DEFAULT_PID,
        Some(s) => match u16::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16) {
            Ok(p) => p,
            Err(_) => {
                let _ = writeln!(std::io::stderr(), "Usage: tartarus_driver probe [PID in hex, default 02EB]");
                return;
            }
        },
    };
    let path = crate::app_root().join("logs").join("probe.log");
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")));
    let file = match File::create(&path) {
        Ok(f) => f,
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "Could not create {}: {e}", path.display());
            return;
        }
    };
    let _ = LOG.set(ProbeLog { file: Mutex::new(BufWriter::new(file)), start: Instant::now() });

    say(format!("tartarus_driver v{} — device probe for VID 1532 / PID {pid:04X}", crate::VERSION));
    say(format!("Recording to {}", path.display()));
    say("Close the normal Tartarus Driver (tray icon -> Quit) before running this.");

    let api = match HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            say(format!("hidapi failed to start: {e}"));
            return;
        }
    };
    let infos: Vec<hidapi::DeviceInfo> =
        api.device_list().filter(|d| d.vendor_id() == VID && d.product_id() == pid).cloned().collect();
    if infos.is_empty() {
        say(format!("No device with VID 1532 / PID {pid:04X} is connected."));
        flush_log();
        return;
    }
    say(format!(
        "Found \"{}\" (firmware release {:04X}), {} HID collections:",
        infos[0].product_string().unwrap_or("?"),
        infos[0].release_number(),
        infos.len()
    ));
    let mut readers = Vec::new();
    for info in &infos {
        let label = collection_label(info);
        log(format!("COLLECTION {label} path={}", info.path().to_string_lossy()));
        if is_os_owned(info) {
            say(format!("  {label}: keyboard/mouse (Windows owns it; seen through Interception instead)"));
            continue;
        }
        match info.open_device(&api) {
            Ok(dev) => {
                let _ = dev.set_blocking_mode(false);
                say(format!("  {label}: reading"));
                readers.push(Reader { label, dev, last: Vec::new(), reports: 0, changed: 0, logged: 0 });
            }
            Err(e) => say(format!("  {label}: cannot open ({e})")),
        }
    }

    let mut pads = [PadSnapshot::default(); 4];
    for (i, p) in pads.iter_mut().enumerate() {
        *p = read_pad(i as u32);
        log(format!("XINPUT pad{i} connected={} at start", p.connected));
    }
    say(format!(
        "  Xbox controllers connected: {}",
        pads.iter().enumerate().filter(|(_, p)| p.connected).map(|(i, _)| format!("#{i}")).collect::<Vec<_>>().join(", ")
    ));

    say("Looking for the Razer control channel (read-only firmware query)...");
    let control = find_control(&api, pid);
    let initial_mode = control.as_ref().and_then(query_device_mode);
    if let Some(m) = initial_mode {
        say(format!("  device mode: {m}"));
    }
    flush_log();

    let interception = std::thread::spawn(move || run_interception(pid));
    spawn_keyboard_hook();
    std::thread::sleep(Duration::from_millis(300));
    let input = spawn_stdin_reader();

    let mut mode = ModeSwitch { control: control.as_ref(), analog: initial_mode == Some(3) };
    let found = control.as_ref().and_then(read_stick_input);
    if let Some((profile, m)) = found {
        say(format!("  thumbstick input mode (profile {profile}): {}", stick_input_name(m)));
    }
    let mut stick = StickInput { control: control.as_ref(), found, current: found.map(|(_, m)| m) };
    let mut finished = true;
    for (i, step) in STEPS.iter().enumerate() {
        mode.set_analog(step.analog);
        stick.set(step.stick_input);
        say("");
        for l in step.lines {
            say(l);
        }
        if run_step(i, &input, &mut readers, &mut pads).is_none() {
            finished = false;
            break;
        }
    }
    drop(stick);
    mode.set_analog(false);
    drop(mode);

    STEP.store(STEPS.len() + 1, Ordering::SeqCst);
    STOP_INTERCEPTION.store(true, Ordering::SeqCst);
    let _ = interception.join();
    if let Some(c) = &control {
        let mode = query_device_mode(c);
        log(format!("final device mode: {mode:?} (initial: {initial_mode:?})"));
    }
    say("");
    say(if finished {
        "Done — thank you! Tell Claude the probe finished."
    } else {
        "Probe stopped early. What was recorded so far is in the log."
    });
    say(format!("Log: {}", path.display()));
    flush_log();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_labels_come_from_the_hardware_id() {
        assert_eq!(interface_label(r"HID\VID_1532&PID_02EB&REV_0101&MI_01&Col01"), "MI_01 Col01");
        assert_eq!(interface_label(r"HID\VID_1532&PID_02EB&REV_0101&MI_02"), "MI_02");
        assert_eq!(interface_label(r"HID\VID_1532&PID_02EB&IG_00"), "IG_00");
        assert_eq!(interface_label(r"HID\VID_1234&PID_5678"), "(no MI_)");
    }

    #[test]
    fn responses_are_described_with_their_status() {
        let mut resp = [0u8; 91];
        resp[1] = 0x02;
        resp[2] = 0x1F;
        resp[6] = 2;
        resp[9] = 1;
        resp[10] = 3;
        assert_eq!(describe_response(&resp), "status=0x02 (success) txn=0x1F size=2 args=[01 03]");
        resp[1] = 0x09;
        assert!(describe_response(&resp).contains("(?)"));
    }

    #[test]
    fn every_step_has_a_unique_name_and_instructions() {
        let mut names: Vec<&str> = STEPS.iter().map(|s| s.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), STEPS.len());
        assert!(STEPS.iter().all(|s| !s.lines.is_empty()));
    }
}
