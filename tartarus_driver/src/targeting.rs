// Window targeting (config.toml's [targeting], configui's "Target Windows"
// panel): send the keypad's keys only to chosen windows — e.g. World of
// Warcraft — even while some other window has focus.
//
// Every key this driver outputs (the 20 main keys on both models, the D-pad,
// wheel, middle-click, and Hyper Shift's modifier_key mode) goes through
// crate::send_key, which calls `send_key` below. With targeting off (the
// default) or no windows listed, that is exactly the old SendInput call, so
// nothing changes. With it on, each key-down picks a route (plan_route):
//
//   - no target window is open at all -> SendInput to the focused window,
//     exactly as if targeting were off ("work normally");
//   - the focused window is a target   -> SendInput, the most compatible
//     path (it is what a real keyboard does), plus — in broadcast mode — a
//     posted copy to every other target window;
//   - a target window exists but is NOT focused -> the key is posted
//     straight to that window's message queue (PostMessageW WM_KEYDOWN/
//     WM_KEYUP), and the focused window gets nothing. Without broadcast that
//     is one window: the most recently used target (the first match in
//     Z-order). With broadcast, every target window.
//
// Media/volume keys always use SendInput: Windows handles them system-wide,
// and posting them to a game would do nothing.
//
// A key-up always follows the exact route its key-down took (HELD below),
// so switching windows mid-hold can never leave a key stuck down anywhere.
//
// Limits of the posted (background) path — these are Windows facts, not
// choices made here: it only works for programs that read keys from their
// window messages (World of Warcraft does; most modern shooters, which use
// Raw Input or poll the keyboard, ignore it while unfocused). A posted Shift/
// Ctrl/Alt doesn't change the target's keyboard state, so modifier combos
// (combo.rs's "CTRL+1" keys: Ctrl and 1 are posted as separate messages, in
// order) only register in a background window if the program tracks
// modifiers from its messages — `sendto <program> CTRL+1` tests exactly
// that. Alt combos are posted as WM_SYSKEY* with the Alt-down bit, like a
// real keyboard (see key_message). And Windows blocks posting to a
// program running as administrator unless this driver runs as administrator
// too (logged once per window).
//
// Window list: enumerated (EnumWindows) on a background thread every 500 ms
// while targeting is active, so a key press only reads a cached list plus
// one GetForegroundWindow — never a full enumeration.

use crate::combo::{KeyBinding, Modifier};
use crate::config::{TargetingConfig, WindowRule};
use crate::{cfg, eprintln, println};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, ERROR_ACCESS_DENIED, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, MAPVK_VK_TO_VSC_EX, VIRTUAL_KEY, VK_CONTROL, VK_F10, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetGUIThreadInfo, GetWindow, GetWindowLongW, GetWindowThreadProcessId,
    InternalGetWindowText, IsChild, IsWindow, IsWindowVisible, PostMessageW, GUITHREADINFO, GWL_EXSTYLE, GW_OWNER,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_EX_TOOLWINDOW,
};

// ===========================================================================
// Matching windows against [[targeting.windows]] rules (pure)
// ===========================================================================

/// Case-insensitive, "/" treated as "\", ".exe" optional: "Wow.exe", "wow"
/// and " WOW.EXE " all become "wow"; "_forever_/Wow.exe" becomes
/// "_forever_\wow". Used for both rules and windows.
pub fn normalize_process(name: &str) -> String {
    let lower = name.trim().to_lowercase().replace('/', "\\");
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// One top-level window, as seen by the last enumeration.
#[derive(Clone, Debug)]
pub struct WindowInfo {
    /// The HWND as an integer (HWND itself isn't Send, and this is shared
    /// across threads).
    pub hwnd: isize,
    pub pid: u32,
    /// The program's full path, e.g. "C:\...\_retail_\Wow.exe".
    pub path: String,
    /// Just its file name, e.g. "Wow.exe".
    pub process: String,
    pub title: String,
    path_norm: String,
    process_norm: String,
    title_lower: String,
}

impl WindowInfo {
    pub fn new(hwnd: isize, pid: u32, path: String, title: String) -> Self {
        let process = file_name(&path).to_string();
        WindowInfo {
            hwnd,
            pid,
            path_norm: normalize_process(&path),
            process_norm: normalize_process(&process),
            title_lower: title.to_lowercase(),
            path,
            process,
            title,
        }
    }
}

impl WindowRule {
    /// Every non-empty part must match; a rule with no parts matches nothing.
    /// `process` without a folder ("Wow.exe") matches the file name. With
    /// one, it matches the end of the full path, so "_forever_\Wow.exe"
    /// picks one WoW edition and a full path works too — needed because
    /// every WoW edition runs a "Wow.exe" titled "World of Warcraft".
    pub fn matches(&self, w: &WindowInfo) -> bool {
        let process_ok = if self.process_norm.is_empty() {
            true
        } else if self.process_norm.contains('\\') {
            let suffix = self.process_norm.trim_start_matches('\\');
            w.path_norm == self.process_norm
                || (w.path_norm.ends_with(suffix) && w.path_norm[..w.path_norm.len() - suffix.len()].ends_with('\\'))
        } else {
            self.process_norm == w.process_norm
        };
        !self.is_empty() && process_ok && (self.title_norm.is_empty() || w.title_lower.contains(&self.title_norm))
    }
}

fn is_target(t: &TargetingConfig, w: &WindowInfo) -> bool {
    t.windows.iter().any(|rule| rule.matches(w))
}

// ===========================================================================
// Routing decision (pure)
// ===========================================================================

/// Where one key edge goes: SendInput (to whatever is focused) and/or posted
/// to these background windows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Route {
    pub send_input: bool,
    pub posted: Vec<isize>,
}

impl Route {
    fn plain() -> Self {
        Route { send_input: true, posted: Vec::new() }
    }

    fn is_plain(&self) -> bool {
        self.send_input && self.posted.is_empty()
    }

    fn merge(&mut self, other: &Route) {
        self.send_input |= other.send_input;
        for h in &other.posted {
            if !self.posted.contains(h) {
                self.posted.push(*h);
            }
        }
    }
}

/// `targets` are the target windows in Z-order (most recently used first),
/// as EnumWindows lists them. `foreground_is_target` is decided from the
/// live foreground window, not the cached list, so a target that just got
/// focus is recognized immediately.
pub(crate) fn plan_route(foreground: Option<isize>, foreground_is_target: bool, targets: &[isize], broadcast: bool) -> Route {
    let background: Vec<isize> = targets.iter().copied().filter(|h| Some(*h) != foreground).collect();
    if foreground_is_target {
        Route { send_input: true, posted: if broadcast { background } else { Vec::new() } }
    } else if background.is_empty() {
        // No target window open: behave exactly as without targeting.
        Route::plain()
    } else if broadcast {
        Route { send_input: false, posted: background }
    } else {
        Route { send_input: false, posted: vec![background[0]] }
    }
}

/// Media, volume and browser/launch keys (VK 0xA6-0xB7) are handled by
/// Windows system-wide, so they always go out through SendInput.
fn is_global_key(vk: VIRTUAL_KEY) -> bool {
    (0xA6..=0xB7).contains(&vk.0)
}

fn is_alt(vk: VIRTUAL_KEY) -> bool {
    matches!(vk, VK_MENU | VK_LMENU | VK_RMENU)
}

/// Window messages carry the generic Shift/Ctrl/Alt codes (left vs right is
/// in the scan code / extended bit), exactly like a real keyboard's.
fn message_vk(vk: VIRTUAL_KEY) -> VIRTUAL_KEY {
    match vk {
        VK_LSHIFT | VK_RSHIFT => VK_SHIFT,
        VK_LCONTROL | VK_RCONTROL => VK_CONTROL,
        VK_LMENU | VK_RMENU => VK_MENU,
        other => other,
    }
}

/// The message and lParam a real keyboard produces for this key edge.
/// `scan_ex` is MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX): the scan code, with
/// 0xE0/0xE1 in the high byte for extended keys (arrows, Insert/Delete/Home/
/// End/PageUp/PageDown, right Ctrl/Alt, ...). `alt_held` = a posted Alt is
/// currently down, which turns other keys into WM_SYSKEY* messages, as Alt+key
/// does on a real keyboard.
fn key_message(vk: VIRTUAL_KEY, key_up: bool, alt_held: bool, scan_ex: u32) -> (u32, u32) {
    let alt = is_alt(vk);
    let sys = alt || alt_held || vk == VK_F10;
    let msg = match (sys, key_up) {
        (false, false) => WM_KEYDOWN,
        (false, true) => WM_KEYUP,
        (true, false) => WM_SYSKEYDOWN,
        (true, true) => WM_SYSKEYUP,
    };
    let mut lparam: u32 = 1; // repeat count
    lparam |= (scan_ex & 0xFF) << 16;
    if matches!((scan_ex >> 8) & 0xFF, 0xE0 | 0xE1) {
        lparam |= 1 << 24; // extended key
    }
    if alt_held || (alt && !key_up) {
        lparam |= 1 << 29; // context code: Alt is down
    }
    if key_up {
        lparam |= (1 << 30) | (1 << 31); // previous state down, transition up
    }
    (msg, lparam)
}

// ===========================================================================
// Window enumeration (Win32)
// ===========================================================================

fn hwnd_of(h: isize) -> HWND {
    HWND(h as *mut core::ffi::c_void)
}

/// The program's full path for a process id, or None if Windows won't say
/// (e.g. a protected system process).
fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(handle);
        result.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// InternalGetWindowText, unlike GetWindowTextW, never sends a message to
/// the window, so it can't block on a busy/hung program.
fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { InternalGetWindowText(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

/// The windows Alt+Tab would show: visible, not owned by another window,
/// and not a tool window.
fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && GetWindow(hwnd, GW_OWNER).map_or(true, |owner| owner.0.is_null())
            && (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0) == 0
    }
}

struct EnumState<'a> {
    out: Vec<WindowInfo>,
    names: &'a mut HashMap<u32, String>,
    own_pid: u32,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut EnumState that enumerate() passed in, alive
    // for the whole (synchronous) EnumWindows call.
    let state = unsafe { &mut *(lparam.0 as *mut EnumState) };
    if is_app_window(hwnd) {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != 0 && pid != state.own_pid {
            let path = state
                .names
                .entry(pid)
                .or_insert_with(|| process_path(pid).unwrap_or_default())
                .clone();
            state.out.push(WindowInfo::new(hwnd.0 as isize, pid, path, window_title(hwnd)));
        }
    }
    BOOL(1) // keep enumerating
}

/// Every app window, in Z-order (most recently used first). `names` caches
/// program paths by pid across calls; entries for pids no longer seen are
/// dropped so a reused pid can't keep a stale name.
fn enumerate(names: &mut HashMap<u32, String>) -> Vec<WindowInfo> {
    let mut state = EnumState { out: Vec::new(), names, own_pid: unsafe { GetCurrentProcessId() } };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut state as *mut EnumState as isize));
    }
    let out = state.out;
    names.retain(|pid, _| out.iter().any(|w| w.pid == *pid));
    out
}

/// A fresh list of every app window (configui's window picker, `sendto`).
pub fn list_windows() -> Vec<WindowInfo> {
    enumerate(&mut HashMap::new())
}

static CACHE: Mutex<Vec<WindowInfo>> = Mutex::new(Vec::new());
static REFRESHER_STARTED: AtomicBool = AtomicBool::new(false);
const REFRESH_EVERY: Duration = Duration::from_millis(500);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Fills the cache once right now (so the very first key press after
/// targeting turns on already sees the windows), then keeps it fresh from a
/// background thread for the rest of the process's life. The thread only
/// enumerates while targeting is active.
fn ensure_refresher() {
    if REFRESHER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let mut names = HashMap::new();
    *lock(&CACHE) = enumerate(&mut names);
    let spawned = std::thread::Builder::new().name("targeting-windows".into()).spawn(move || {
        loop {
            std::thread::sleep(REFRESH_EVERY);
            if cfg().targeting.is_active() {
                let fresh = enumerate(&mut names);
                *lock(&CACHE) = fresh;
            }
        }
    });
    if let Err(e) = spawned {
        eprintln!("[target] WARNING: could not start the window-list thread ({e}); target windows opened later won't be found.");
    }
}

fn foreground_window() -> Option<WindowInfo> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let cached = lock(&CACHE).iter().find(|w| w.pid == pid).map(|w| w.path.clone());
    let path = cached.or_else(|| process_path(pid)).unwrap_or_default();
    Some(WindowInfo::new(hwnd.0 as isize, pid, path, window_title(hwnd)))
}

// ===========================================================================
// Posting a key to a background window (Win32)
// ===========================================================================

enum PostError {
    Closed,
    Failed(windows::core::Error),
}

/// The window inside `top` that has keyboard focus for its own thread (e.g.
/// a text box), else `top` itself. A game like WoW has no child windows, so
/// this is just its main window.
fn focus_target(top: HWND) -> HWND {
    unsafe {
        let tid = GetWindowThreadProcessId(top, None);
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if tid != 0
            && GetGUIThreadInfo(tid, &mut info).is_ok()
            && !info.hwndFocus.0.is_null()
            && (info.hwndFocus == top || IsChild(top, info.hwndFocus).as_bool())
        {
            info.hwndFocus
        } else {
            top
        }
    }
}

fn post_key(top: isize, vk: VIRTUAL_KEY, key_up: bool, alt_held: bool) -> Result<(), PostError> {
    let top = hwnd_of(top);
    unsafe {
        if !IsWindow(top).as_bool() {
            return Err(PostError::Closed);
        }
        let scan_ex = MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC_EX);
        let (msg, lparam) = key_message(vk, key_up, alt_held, scan_ex);
        PostMessageW(focus_target(top), msg, WPARAM(message_vk(vk).0 as usize), LPARAM(lparam as isize))
            .map_err(PostError::Failed)
    }
}

/// The background-window messages for one press (`key_up` false) or release
/// of a combo, in a real keyboard's order: modifiers down, key down / key
/// up, modifiers up in reverse. While Alt is down, the other keys go out as
/// WM_SYSKEY* (`alt_held`), exactly as the live send path does.
fn binding_posts(b: KeyBinding, key_up: bool) -> Vec<(VIRTUAL_KEY, bool, bool)> {
    let has_alt = b.mods.has(Modifier::Alt);
    let mut posts = Vec::new();
    if key_up {
        posts.push((b.key, true, has_alt));
        let mut alt_held = has_alt;
        for m in b.mods.iter().rev() {
            if m == Modifier::Alt {
                alt_held = false;
            }
            posts.push((m.vk(), true, alt_held));
        }
    } else {
        let mut alt_held = false;
        for m in b.mods.iter() {
            posts.push((m.vk(), false, alt_held));
            alt_held |= m == Modifier::Alt;
        }
        posts.push((b.key, false, alt_held));
    }
    posts
}

fn post_binding(top: isize, b: KeyBinding, key_up: bool) -> Result<(), PostError> {
    for (vk, up, alt_held) in binding_posts(b, key_up) {
        post_key(top, vk, up, alt_held)?;
    }
    Ok(())
}

static WARNED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

fn warn_post_failure_once(hwnd: isize, err: &windows::core::Error) {
    let mut warned = lock(&WARNED);
    if warned.contains(&hwnd) {
        return;
    }
    warned.push(hwnd);
    let hint = if err.code() == ERROR_ACCESS_DENIED.to_hresult() {
        " — that program runs as administrator, so Windows only lets this driver send it keys if \
         Tartarus Driver also runs as administrator"
    } else {
        ""
    };
    eprintln!("[target] WARNING: could not send keys to window {hwnd:#x} ({err}){hint}.");
}

// ===========================================================================
// The send path
// ===========================================================================

/// Key-downs that were routed somewhere other than plain SendInput, with
/// the route their key-up must follow. Keyed by VK (two physical keys mapped
/// to the same VK share one entry, merged). The lock is held across the
/// whole send so the Interception thread and the Pro's analog loop can't
/// interleave one key's down/up decisions.
static HELD: Mutex<Vec<(u16, Route)>> = Mutex::new(Vec::new());

fn posted_alt_held(held: &[(u16, Route)]) -> bool {
    held.iter().any(|(vk, route)| is_alt(VIRTUAL_KEY(*vk)) && !route.posted.is_empty())
}

fn deliver(vk: VIRTUAL_KEY, key_up: bool, route: &Route, alt_held: bool) {
    if route.send_input {
        crate::send_input_raw(vk, key_up);
    }
    for &hwnd in &route.posted {
        match post_key(hwnd, vk, key_up, alt_held) {
            Ok(()) | Err(PostError::Closed) => {}
            Err(PostError::Failed(e)) => warn_post_failure_once(hwnd, &e),
        }
    }
}

fn describe(route: &Route, windows: &[WindowInfo]) -> String {
    let names: Vec<String> = route
        .posted
        .iter()
        .map(|h| match windows.iter().find(|w| w.hwnd == *h) {
            Some(w) => format!("{} [{h:#x}]", w.process),
            None => format!("[{h:#x}]"),
        })
        .collect();
    match (route.send_input, names.is_empty()) {
        (true, true) => "focused window".to_string(),
        (true, false) => format!("focused window + background {}", names.join(", ")),
        (false, _) => format!("background {}", names.join(", ")),
    }
}

/// crate::send_key's implementation: SendInput, or routed to target
/// windows when [targeting] is active. See the module doc comment.
pub fn send_key(vk: VIRTUAL_KEY, key_up: bool) {
    let mut held = lock(&HELD);
    if key_up {
        match held.iter().position(|(v, _)| *v == vk.0) {
            Some(i) => {
                let (_, route) = held.remove(i);
                let alt = posted_alt_held(&held);
                deliver(vk, true, &route, alt);
            }
            // Not routed on the way down (or targeting was off then).
            None => crate::send_input_raw(vk, true),
        }
        return;
    }

    let cfg = cfg();
    let targeting = &cfg.targeting;
    if !targeting.is_active() || is_global_key(vk) {
        crate::send_input_raw(vk, false);
        if let Some((_, existing)) = held.iter_mut().find(|(v, _)| *v == vk.0) {
            existing.merge(&Route::plain());
        }
        return;
    }

    ensure_refresher();
    let foreground = foreground_window();
    let foreground_is_target = foreground.as_ref().is_some_and(|w| is_target(targeting, w));
    let targets: Vec<WindowInfo> = lock(&CACHE).iter().filter(|w| is_target(targeting, w)).cloned().collect();
    let target_hwnds: Vec<isize> = targets.iter().map(|w| w.hwnd).collect();
    let route = plan_route(foreground.map(|w| w.hwnd), foreground_is_target, &target_hwnds, targeting.broadcast);

    let alt = posted_alt_held(&held);
    deliver(vk, false, &route, alt);
    if !route.posted.is_empty() {
        println!("[target] vk={:#04x} DOWN -> {}", vk.0, describe(&route, &targets));
    }

    match held.iter_mut().find(|(v, _)| *v == vk.0) {
        Some((_, existing)) => existing.merge(&route),
        None if !route.is_plain() => held.push((vk.0, route)),
        None => {}
    }
}

/// Shutdown safety net: releases anything still held on a routed path (the
/// rest of the driver's own cleanup normally already has).
pub fn release_all() {
    let mut held = lock(&HELD);
    for (vk, route) in std::mem::take(&mut *held) {
        deliver(VIRTUAL_KEY(vk), true, &route, false);
    }
}

// ===========================================================================
// `sendto` subcommand: test whether a program accepts background keys
// ===========================================================================

fn print_window_list() {
    let mut windows: Vec<WindowInfo> = list_windows().into_iter().filter(|w| !w.title.is_empty()).collect();
    windows.sort_by_key(|w| w.process.to_lowercase());
    println!("Open windows (program — title — full path):");
    for w in &windows {
        println!("  {:<28} {}  ({})", w.process, w.title, w.path);
    }
}

/// `tartarus_driver sendto` lists open windows;
/// `tartarus_driver sendto <program> <KEY> [seconds]` waits (default 3 s,
/// so you can switch to some other window), then posts one tap of KEY to
/// every window of that program — the exact background path [targeting]
/// uses — so you can check a game reacts before setting anything up. KEY
/// can be a combo ("CTRL+1"), to check the game sees modifiers too.
pub fn run_sendto(args: &[String]) {
    let usage = "Usage: tartarus_driver sendto <program, e.g. Wow.exe or _forever_\\Wow.exe> \
                 <key name or combo, e.g. 1, F or CTRL+1> [delay seconds, default 3]";
    let (Some(program), Some(key_name)) = (args.first(), args.get(1)) else {
        print_window_list();
        println!();
        println!("{usage}");
        return;
    };
    let Some(binding) = crate::vkname::binding_from_name(key_name) else {
        eprintln!(
            "\"{key_name}\" is not a key name or combo this driver knows (examples: 1, A, F5, SPACE, LEFT, \
             CTRL+1, ALT+1, CTRL+SHIFT+F5)."
        );
        return;
    };
    let delay: u64 = match args.get(2).map(|s| s.parse()) {
        None => 3,
        Some(Ok(n)) if n <= 60 => n,
        Some(_) => {
            eprintln!("The delay must be a whole number of seconds from 0 to 60.");
            return;
        }
    };

    let rule = WindowRule::new(program, "");
    let initial = list_windows().into_iter().filter(|w| rule.matches(w)).count();
    if initial == 0 {
        eprintln!("No open window belongs to \"{program}\". Start it first, or pick a name from this list:");
        print_window_list();
        return;
    }
    println!(
        "Found {initial} \"{program}\" window(s). Sending {key_name} in {delay}s — click into a DIFFERENT window \
         now, so you're testing a window that is not focused."
    );
    std::thread::sleep(Duration::from_secs(delay));

    let foreground = unsafe { GetForegroundWindow() }.0 as isize;
    for w in list_windows().into_iter().filter(|w| rule.matches(w)) {
        let note = if w.hwnd == foreground { " (note: this window WAS focused, so this didn't test the background case)" } else { "" };
        let down = post_binding(w.hwnd, binding, false);
        std::thread::sleep(Duration::from_millis(40));
        let up = post_binding(w.hwnd, binding, true);
        match (down, up) {
            (Ok(()), Ok(())) => println!("  sent to {} \"{}\" [{:#x}]{note}", w.process, w.title, w.hwnd),
            (Err(PostError::Closed), _) | (_, Err(PostError::Closed)) => {
                println!("  {} [{:#x}] closed before the key was sent", w.process, w.hwnd)
            }
            (Err(PostError::Failed(e)), _) | (_, Err(PostError::Failed(e))) => {
                warn_post_failure_once(w.hwnd, &e)
            }
        }
    }
    println!("Done. If the game reacted to {key_name} while it was in the background, [targeting] will work with it.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LEFT, VK_MEDIA_PLAY_PAUSE, VK_VOLUME_UP};

    fn win(hwnd: isize, process: &str, title: &str) -> WindowInfo {
        WindowInfo::new(hwnd, 1, process.to_string(), title.to_string())
    }

    #[test]
    fn process_names_normalize_case_slashes_and_exe() {
        assert_eq!(normalize_process("Wow.exe"), "wow");
        assert_eq!(normalize_process(" WOW.EXE "), "wow");
        assert_eq!(normalize_process("wow"), "wow");
        assert_eq!(normalize_process("_forever_/Wow.exe"), r"_forever_\wow");
        assert_eq!(normalize_process("WowClassic.exe"), "wowclassic");
        assert_eq!(normalize_process(""), "");
    }

    #[test]
    fn a_rule_with_a_folder_tells_wow_editions_apart() {
        let forever = win(1, r"C:\Program Files (x86)\World of Warcraft\_forever_\Wow.exe", "World of Warcraft");
        let retail = win(2, r"C:\Program Files (x86)\World of Warcraft\_retail_\Wow.exe", "World of Warcraft");
        assert_eq!(forever.process, "Wow.exe");

        let any_wow = WindowRule::new("Wow.exe", "");
        assert!(any_wow.matches(&forever) && any_wow.matches(&retail));

        let only_forever = WindowRule::new(r"_forever_\Wow.exe", "");
        assert!(only_forever.matches(&forever));
        assert!(!only_forever.matches(&retail));
        assert!(WindowRule::new("_FOREVER_/wow", "").matches(&forever));

        let full = WindowRule::new(r"c:\program files (x86)\world of warcraft\_retail_\wow.exe", "");
        assert!(full.matches(&retail) && !full.matches(&forever));

        // A folder fragment only matches whole folder names.
        assert!(!WindowRule::new(r"ever_\Wow.exe", "").matches(&forever));
        assert!(WindowRule::new(r"\Wow.exe", "").matches(&forever));
    }

    #[test]
    fn rules_match_on_every_non_empty_part_case_insensitively() {
        let wow = win(1, r"C:\Games\Wow.exe", "World of Warcraft");
        let classic = win(2, "WowClassic.exe", "World of Warcraft");
        let browser = win(3, "chrome.exe", "wow forever guide - Chrome");

        let by_process = WindowRule::new("wow.EXE", "");
        assert!(by_process.matches(&wow));
        assert!(!by_process.matches(&classic)); // exact file name, not a prefix
        assert!(!by_process.matches(&browser));

        let by_title = WindowRule::new("", "WARCRAFT");
        assert!(by_title.matches(&wow) && by_title.matches(&classic));
        assert!(!by_title.matches(&browser));

        let both = WindowRule::new("WowClassic", "world");
        assert!(both.matches(&classic));
        assert!(!both.matches(&wow));

        assert!(!WindowRule::new("", "").matches(&wow)); // an empty rule never matches
    }

    #[test]
    fn route_when_no_target_window_is_open_is_plain_send_input() {
        assert_eq!(plan_route(Some(9), false, &[], false), Route::plain());
        assert_eq!(plan_route(Some(9), false, &[], true), Route::plain());
        assert_eq!(plan_route(None, false, &[], false), Route::plain());
    }

    #[test]
    fn route_when_a_target_is_focused() {
        // Single target: just SendInput to it, other targets get nothing.
        assert_eq!(plan_route(Some(1), true, &[1, 2, 3], false), Route::plain());
        // Broadcast: SendInput to the focused one + posted to the others.
        assert_eq!(plan_route(Some(2), true, &[1, 2, 3], true), Route { send_input: true, posted: vec![1, 3] });
        // Focused target the cached list doesn't know yet (just opened).
        assert_eq!(plan_route(Some(7), true, &[], true), Route::plain());
    }

    #[test]
    fn route_when_targets_are_only_in_the_background() {
        // The focused window (9) gets nothing; without broadcast only the
        // most recently used target (first in Z-order) gets the key.
        assert_eq!(plan_route(Some(9), false, &[3, 1, 2], false), Route { send_input: false, posted: vec![3] });
        assert_eq!(plan_route(Some(9), false, &[3, 1, 2], true), Route { send_input: false, posted: vec![3, 1, 2] });
        assert_eq!(plan_route(None, false, &[5], false), Route { send_input: false, posted: vec![5] });
    }

    #[test]
    fn merged_routes_cover_both_holds() {
        let mut a = Route { send_input: false, posted: vec![1] };
        a.merge(&Route { send_input: true, posted: vec![1, 2] });
        assert_eq!(a, Route { send_input: true, posted: vec![1, 2] });
    }

    #[test]
    fn media_keys_are_global_and_ordinary_keys_are_not() {
        assert!(is_global_key(VK_MEDIA_PLAY_PAUSE));
        assert!(is_global_key(VK_VOLUME_UP));
        assert!(!is_global_key(VIRTUAL_KEY(0x41))); // 'A'
        assert!(!is_global_key(VK_LEFT));
        assert!(!is_global_key(VK_LSHIFT)); // 0xA0, just below the range
    }

    #[test]
    fn key_messages_match_what_a_real_keyboard_sends() {
        let a = VIRTUAL_KEY(0x41);
        assert_eq!(key_message(a, false, false, 0x1E), (WM_KEYDOWN, 0x001E_0001));
        assert_eq!(key_message(a, true, false, 0x1E), (WM_KEYUP, 0xC01E_0001));
        // Extended key: bit 24.
        assert_eq!(key_message(VK_LEFT, false, false, 0xE04B), (WM_KEYDOWN, 0x014B_0001));
        // Alt itself, then a key while a posted Alt is held: WM_SYSKEY* with
        // the context bit (29) while Alt is down.
        assert_eq!(key_message(VK_LMENU, false, false, 0x38), (WM_SYSKEYDOWN, 0x2038_0001));
        assert_eq!(key_message(VK_LMENU, true, false, 0x38), (WM_SYSKEYUP, 0xC038_0001));
        assert_eq!(key_message(VK_RMENU, false, false, 0xE038), (WM_SYSKEYDOWN, 0x2138_0001));
        assert_eq!(key_message(VIRTUAL_KEY(0x31), false, true, 0x02), (WM_SYSKEYDOWN, 0x2002_0001));
        // F10 is a system key on its own.
        assert_eq!(key_message(VK_F10, false, false, 0x44).0, WM_SYSKEYDOWN);
    }

    #[test]
    fn sendto_posts_a_combo_in_real_keyboard_order() {
        let b = |name| crate::vkname::binding_from_name(name).unwrap();
        let one = VIRTUAL_KEY(0x31);
        assert_eq!(binding_posts(b("1"), false), vec![(one, false, false)]);
        assert_eq!(binding_posts(b("1"), true), vec![(one, true, false)]);
        assert_eq!(
            binding_posts(b("CTRL+1"), false),
            vec![(VK_LCONTROL, false, false), (one, false, false)]
        );
        assert_eq!(binding_posts(b("CTRL+1"), true), vec![(one, true, false), (VK_LCONTROL, true, false)]);
        // Keys pressed while Alt is down carry alt_held (-> WM_SYSKEY*);
        // Alt's own up doesn't, and nothing released after it does.
        assert_eq!(
            binding_posts(b("CTRL+ALT+1"), false),
            vec![(VK_LCONTROL, false, false), (VK_LMENU, false, false), (one, false, true)]
        );
        assert_eq!(
            binding_posts(b("CTRL+ALT+1"), true),
            vec![(one, true, true), (VK_LMENU, true, false), (VK_LCONTROL, true, false)]
        );
        assert_eq!(
            binding_posts(b("ALT+SHIFT+1"), true),
            vec![(one, true, true), (VK_LMENU, true, false), (VK_LSHIFT, true, false)]
        );
    }

    #[test]
    fn left_right_modifiers_are_sent_as_their_generic_codes() {
        assert_eq!(message_vk(VK_LSHIFT), VK_SHIFT);
        assert_eq!(message_vk(VK_RCONTROL), VK_CONTROL);
        assert_eq!(message_vk(VK_RMENU), VK_MENU);
        assert_eq!(message_vk(VK_LEFT), VK_LEFT);
    }

    #[test]
    fn a_posted_alt_hold_is_tracked_for_other_keys() {
        let posted = Route { send_input: false, posted: vec![1] };
        assert!(!posted_alt_held(&[(0x41, posted.clone())]));
        assert!(posted_alt_held(&[(VK_LMENU.0, posted)]));
        assert!(!posted_alt_held(&[(VK_LMENU.0, Route::plain())])); // a SendInput Alt doesn't count
    }
}
