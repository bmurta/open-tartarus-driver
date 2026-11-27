// System tray icon for the `tray` subcommand. Runs on its own thread with
// its own hidden window and message loop — the same "auxiliary thread, own
// message pump" pattern already used for the Hypershift hook thread
// (spawn_hypershift_hook_thread), just with a real (invisible) window
// instead of a message-only one, because Shell_NotifyIconW needs an HWND
// that can receive the taskbar callback message and TrackPopupMenu needs a
// window to anchor the popup to.
//
// Menu: "Open settings" opens the configui web page (assumed already running —
// see run_tray_mode in main.rs, which starts it on its own thread before this
// one) in the default browser; "Target windows only" switches config.toml's
// [targeting] on/off (see toggle_targeting); a disabled "Version: vX.Y.Z" line for at-a-
// glance version info; "Check for updates" opens the public repo's Releases
// page (no auto-update check of any kind — this project makes no background
// network calls on its own, by design; it's just a shortcut to the URL);
// "Quit" sets the same SHUTDOWN_REQUESTED flag the console Ctrl handler uses,
// so the main driver loop exits through its normal cleanup path (force-
// releasing any held key — analog, D-pad, or Tartarus V2) exactly the same
// way either shutdown trigger would.
//
// The tooltip names the detected model ("Tartarus Driver (Tartarus V2)"):
// run_tray_mode detects it and calls device::set_active before this thread
// is spawned, so device::active() is already set here.

use crate::{eprintln, println, SHUTDOWN_REQUESTED};
use std::sync::atomic::Ordering;
use windows::core::w;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, LoadIconW, LoadImageW,
    PostQuitMessage, RegisterClassExW, SetForegroundWindow, TrackPopupMenu, TranslateMessage,
    HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MSG, SM_CXSMICON, SM_CYSMICON, SW_SHOWNORMAL, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
    WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSEXW, WS_OVERLAPPED,
};

const WM_TRAYICON: u32 = WM_APP + 1;
const IDM_OPEN_SETTINGS: usize = 1;
const IDM_QUIT: usize = 2;
const IDM_VERSION: usize = 3;
const IDM_CHECK_UPDATES: usize = 4;
const IDM_TOGGLE_TARGETING: usize = 5;
const TRAY_ICON_ID: u32 = 1;
const CLASS_NAME: PCWSTR = w!("TartarusDriverTrayWindowClass");

// Public repo's Releases page — where a newer version, if any, would be
// published. This project has no auto-update check of its own (no telemetry,
// no background network calls by design); this menu item just saves the user
// from having to remember the URL.
const RELEASES_URL: &str = "https://github.com/ultramonaka/open-tartarus-driver/releases";

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            // Pre-NIM_SETVERSION(4) behavior (which we never opt into): lParam
            // is simply the mouse event code, not packed with anything else.
            let event = lparam.0 as u32;
            if event == WM_LBUTTONUP || event == WM_RBUTTONUP {
                show_context_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wparam.0 & 0xffff {
                IDM_OPEN_SETTINGS => open_settings_page(),
                IDM_CHECK_UPDATES => open_releases_page(),
                IDM_TOGGLE_TARGETING => toggle_targeting(),
                IDM_QUIT => {
                    println!("[tray] \"Quit\" selected — shutting down.");
                    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn show_context_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, IDM_OPEN_SETTINGS, w!("Open settings (configui)"));
        // [targeting] on/off (targeting.rs). Greyed out until at least one
        // target window is set up, since turning it on would do nothing.
        let targeting = &crate::cfg().targeting;
        if targeting.windows.is_empty() {
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED | MF_DISABLED,
                IDM_TOGGLE_TARGETING,
                w!("Target windows only (set up in settings)"),
            );
        } else {
            let checked = if targeting.enabled { MF_CHECKED } else { Default::default() };
            let _ = AppendMenuW(menu, MF_STRING | checked, IDM_TOGGLE_TARGETING, w!("Target windows only"));
        }
        let version_label = to_wide(&format!("Version: v{}", crate::VERSION));
        let _ = AppendMenuW(
            menu,
            MF_STRING | MF_GRAYED | MF_DISABLED,
            IDM_VERSION,
            PCWSTR(version_label.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_STRING, IDM_CHECK_UPDATES, w!("Check for updates (GitHub)"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, IDM_QUIT, w!("Quit"));
        let mut point = Default::default();
        let _ = GetCursorPos(&mut point);
        // Undocumented-but-required Win32 gotcha for tray-icon popup menus:
        // without bringing the (invisible) window to the foreground first,
        // TrackPopupMenu's menu can fail to close when the user clicks
        // elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_LEFTALIGN, point.x, point.y, 0, hwnd, None);
    }
}

fn open_settings_page() {
    unsafe {
        // Fire-and-forget: ShellExecuteW's return value here is an HINSTANCE
        // (legacy ABI quirk), not worth inspecting — worst case the browser
        // just doesn't open, which the user notices immediately.
        let _ = ShellExecuteW(None, w!("open"), w!("http://127.0.0.1:7878/"), None, None, SW_SHOWNORMAL);
    }
}

// Flips [targeting] enabled in config.toml (the same save path configui
// uses); the driver loop's hot-reload applies it within about a second, so
// the tray, configui and the file can never disagree.
// try_reload, not load: a broken config.toml must not be overwritten with
// built-in defaults just because this menu item was clicked.
fn toggle_targeting() {
    let Some(current) = crate::config::try_reload() else {
        eprintln!("[tray] WARNING: config.toml is missing or invalid; fix it in settings before toggling Target windows only.");
        return;
    };
    let mut payload = crate::config::ConfigPayload::from_driver_config(&current);
    payload.targeting_enabled = !payload.targeting_enabled;
    match payload.validate_and_save() {
        Ok(()) => println!(
            "[tray] Target windows only turned {}.",
            if payload.targeting_enabled { "on" } else { "off" }
        ),
        Err(e) => eprintln!("[tray] WARNING: could not change Target windows only: {e}"),
    }
}

fn open_releases_page() {
    unsafe {
        let url = to_wide(RELEASES_URL);
        let _ = ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn spawn_tray_icon_thread() {
    std::thread::spawn(|| unsafe {
        let hinstance = GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default();

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            eprintln!("[tray] WARNING: failed to register tray window class; tray icon disabled.");
            return;
        }

        let hwnd = match CreateWindowExW(
            Default::default(),
            CLASS_NAME,
            w!("Tartarus Driver"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("[tray] WARNING: failed to create tray window: {e}; tray icon disabled.");
                return;
            }
        };

        // The app icon build.rs embeds (resource ID 1), loaded at the
        // shell's small-icon size so the tray gets the pixel-aligned 16/20/24/
        // 32 px frame from assets/icon.ico instead of a rescaled one. Falls
        // back to Windows' stock application icon if it can't be loaded.
        let icon: HICON = LoadImageW(
            hinstance,
            // MAKEINTRESOURCEW(1): an integer resource ID passed in the
            // pointer slot, never dereferenced as an address.
            PCWSTR(std::ptr::without_provenance(1)),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_else(|e| {
            eprintln!("[tray] WARNING: failed to load the app icon ({e}); using the default icon.");
            LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
        });
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: icon,
            ..Default::default()
        };
        let tip_text = match crate::device::active() {
            Some(model) => format!("Tartarus Driver ({})", model.name()),
            None => "Tartarus Driver".to_string(),
        };
        let tip = to_wide(&tip_text);
        // szTip is a fixed 128-wchar buffer: copy at most len-1 so the
        // default-zeroed last slot always stays the terminating NUL.
        let max = nid.szTip.len() - 1;
        for (dst, src) in nid.szTip.iter_mut().take(max).zip(tip.iter()) {
            *dst = *src;
        }

        if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            eprintln!("[tray] WARNING: failed to add tray icon.");
        } else {
            println!("[tray] Tray icon shown. Right-click it for the menu (Open settings / Quit).");
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}
