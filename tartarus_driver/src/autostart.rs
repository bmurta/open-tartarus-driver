// ===========================================================================
// "Start with Windows" (configui's Startup panel)
// ===========================================================================
//
// Per-user autostart through Windows' standard sign-in startup list:
//
//   HKCU\Software\Microsoft\Windows\CurrentVersion\Run
//     "Tartarus Driver" = "\"<path to this tartarus_driver.exe>\" tray"
//
// Why the Run key (and not a Startup-folder shortcut or a scheduled task):
// no admin rights, no COM, one registry value to add or remove, and Windows
// lists it under Task Manager > Startup apps (and Settings > Apps > Startup)
// like any other app, so the user can also see and switch it off there.
//
// That Task Manager/Settings switch does NOT delete our Run value: Windows
// records it separately under ...\Explorer\StartupApproved\Run (same value
// name, a REG_BINARY whose first byte is odd when disabled). So status()
// reads both — otherwise the page would claim "on" for an entry Windows
// skips — and set() clears that marker, so ticking the box here really turns
// it back on even after it was switched off in Task Manager.
//
// It always registers the executable that is running right now
// (std::env::current_exe), in tray mode. Moving the program folder therefore
// needs one off/on toggle to re-register the new path; status() reports
// whether the registered command still points at this copy (points_here).

use serde::Serialize;
use std::io::ErrorKind;
use std::path::Path;
use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
use winreg::RegKey;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE_NAME: &str = "Tartarus Driver";

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Status {
    /// Windows will start it at the next sign-in (registered AND not
    /// switched off in Task Manager/Settings).
    pub enabled: bool,
    /// Registered, but switched off in Task Manager/Settings.
    pub disabled_by_windows: bool,
    /// The command currently registered, if any.
    pub registered_command: Option<String>,
    /// The command turning it on would register (this exe, tray mode).
    pub this_command: String,
    /// registered_command is this exact copy of the program.
    pub points_here: bool,
}

/// The Run-key command for `exe`: quoted path (it may contain spaces) +
/// tray mode.
pub fn command_for(exe: &Path) -> String {
    format!("\"{}\" tray", exe.display())
}

fn this_command() -> Result<String, String> {
    std::env::current_exe()
        .map(|exe| command_for(&exe))
        .map_err(|e| format!("could not determine this program's path: {e}"))
}

/// StartupApproved\Run value data: an odd first byte means "switched off by
/// the user in Task Manager/Settings" (0x02/0x06 = on, 0x03/0x07 = off).
fn approved_bytes_mean_disabled(bytes: &[u8]) -> bool {
    bytes.first().is_some_and(|b| b & 1 == 1)
}

/// Windows paths are case-insensitive.
fn same_command(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn build_status(registered: Option<String>, disabled_marker: bool, this: String) -> Status {
    let points_here = registered.as_deref().is_some_and(|r| same_command(r, &this));
    Status {
        enabled: registered.is_some() && !disabled_marker,
        disabled_by_windows: registered.is_some() && disabled_marker,
        registered_command: registered,
        this_command: this,
        points_here,
    }
}

/// Current state, read fresh from the registry (it can change behind our
/// back via Task Manager/Settings).
pub fn status() -> Status {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let registered: Option<String> = hkcu
        .open_subkey(RUN_KEY)
        .ok()
        .and_then(|key| key.get_value(VALUE_NAME).ok());
    let disabled_marker = hkcu
        .open_subkey(APPROVED_KEY)
        .ok()
        .and_then(|key| key.get_raw_value(VALUE_NAME).ok())
        .is_some_and(|value| approved_bytes_mean_disabled(&value.bytes));
    build_status(registered, disabled_marker, this_command().unwrap_or_default())
}

/// Turns autostart on (registering this exe in tray mode) or off.
pub fn set(enable: bool) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if enable {
        let command = this_command()?;
        let (run, _) = hkcu
            .create_subkey(RUN_KEY)
            .map_err(|e| format!("could not open the Windows startup list (Run key): {e}"))?;
        run.set_value(VALUE_NAME, &command)
            .map_err(|e| format!("could not add Tartarus Driver to the Windows startup list: {e}"))?;
    } else if let Ok(run) = hkcu.open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE) {
        match run.delete_value(VALUE_NAME) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {} // already off
            Err(e) => return Err(format!("could not remove Tartarus Driver from the Windows startup list: {e}")),
        }
    }
    // Either way, clear Windows' own on/off marker for this entry (see the
    // module doc): on -> a leftover "off" from Task Manager must not keep it
    // disabled; off -> no stale marker is left behind. Best-effort: it is
    // simply absent unless the user has toggled it in Task Manager/Settings.
    if let Ok(approved) = hkcu.open_subkey_with_flags(APPROVED_KEY, KEY_SET_VALUE) {
        let _ = approved.delete_value(VALUE_NAME);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Pure logic only — these tests never touch the real registry.

    #[test]
    fn command_quotes_the_path_and_starts_tray_mode() {
        assert_eq!(
            command_for(Path::new(r"C:\Users\Some One\AppData\Local\Programs\TartarusDriver\tartarus_driver.exe")),
            r#""C:\Users\Some One\AppData\Local\Programs\TartarusDriver\tartarus_driver.exe" tray"#
        );
    }

    #[test]
    fn startup_approved_marker_decoding() {
        assert!(!approved_bytes_mean_disabled(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!approved_bytes_mean_disabled(&[0x06]));
        assert!(approved_bytes_mean_disabled(&[0x03, 0x1a, 0x2b]));
        assert!(approved_bytes_mean_disabled(&[0x07]));
        assert!(!approved_bytes_mean_disabled(&[]));
    }

    #[test]
    fn status_combines_run_value_and_windows_marker() {
        let this = r#""C:\App\tartarus_driver.exe" tray"#.to_string();
        // Not registered.
        let s = build_status(None, false, this.clone());
        assert!(!s.enabled && !s.disabled_by_windows && !s.points_here);
        // Registered for this copy (case-insensitive path match).
        let s = build_status(Some(r#""c:\app\TARTARUS_DRIVER.exe" tray"#.into()), false, this.clone());
        assert!(s.enabled && !s.disabled_by_windows && s.points_here);
        // Registered but switched off in Task Manager.
        let s = build_status(Some(this.clone()), true, this.clone());
        assert!(!s.enabled && s.disabled_by_windows && s.points_here);
        // Registered for a different copy (e.g. the folder was moved).
        let s = build_status(Some(r#""D:\Old\tartarus_driver.exe" tray"#.into()), false, this);
        assert!(s.enabled && !s.points_here);
    }
}
