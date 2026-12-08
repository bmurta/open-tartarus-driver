// ===========================================================================
// Supported device models: Tartarus Pro / V2 Pro (analog), Tartarus V2 (digital)
// ===========================================================================
//
// Both keypads share the same physical layout (keys 01-19, thumb key 20,
// "Hyperesponse" thumb button, 8-way D-pad, scroll wheel) and the same
// Razer control channel, but deliver key presses completely differently:
//
//   - Tartarus Pro (PID 0x0244): 20 analog optical keys. After the
//     device-mode-3 unlock on the control interface, Interface 1 streams a
//     0-255 depth per key (report ID 0x06), which main.rs's hysteresis loop
//     turns into SendInput keystrokes.
//   - Tartarus V2 (PID 0x022B): 20 plain digital (mecha-membrane) keys. No
//     analog stream exists; with Synapse closed every key is an ordinary
//     keystroke from a standard HID keyboard collection (onboard defaults:
//     1 2 3 4 5 / Tab Q W E R / Caps A S D F / Shift Z X C / thumb = Space,
//     Hyperesponse = Alt, D-pad = arrows — Razer's Tartarus V2 master
//     guide). Remapping therefore has to happen at the Interception layer,
//     exactly like the D-pad already does on the Pro (see dpad.rs/v2keys.rs).
//
// Verified on a real Tartarus V2 (2026-11-27, read-only razer_report
// queries, firmware v1.0):
//   - HID collections: MI_00 boot keyboard; MI_01 = Col01 keyboard, Col02
//     consumer control, Col03 system control, Col04/Col05 vendor; MI_02 =
//     usage_page 0x0001 / usage 0x0002 — the Razer control channel, the
//     SAME interface number and usage as on the Pro, so the existing
//     open_razer_control_device() lookup works unchanged. Note that keys can
//     arrive through EITHER of the two keyboard collections (MI_00, MI_01).
//   - The 3 side "keymap indicator" LEDs (class 0x03, LED ids 0x0C/0x0D/
//     0x0E) exist and report real state (blue was on) — unlike the Pro,
//     where they never lit.
//   - Extended-matrix get-brightness answers for both LED id 0x00 and 0x05,
//     and get-effect for BACKLIGHT_LED (0x05), so lighting.rs's existing
//     class-0x0F commands apply to the V2 as-is.
//   - Device mode reads back as 0x00 (normal); the V2 needs no unlock.
//
// Tartarus V2 Pro (PID 0x02EB, launched 2026-09) is a different design:
// 27 analog optical keys, a TMR thumbstick instead of the D-pad, no scroll
// wheel, and 3 thumb buttons (Hypershift, Keymap Cycle, Profile Cycle).
// Reverse-engineered with the `probe` subcommand (2026-11-30, firmware v1.0,
// local, gitignored logs/probe-round1.log + probe-round2.log; details in
// v2pro.rs):
//   - Razer control channel: MI_03, usage_page 0x000C / usage 0x0001,
//     answering on transaction id 0x1F (NOT MI_02 0x0001/0x0002 like the
//     Pro/V2, and MI_01 has another 0x000C/0x0001 collection, so the
//     interface number has to match too).
//   - The same device-mode-3 command as the Pro (txn 0x1F here) starts an
//     analog stream on MI_01 Col07 and makes the thumb buttons report raw
//     on MI_01 Col03 instead of switching onboard keymaps/profiles. The
//     device drops back to mode 0 by itself when the process that set mode 3
//     exits.
//   - The thumbstick is an Xbox controller to Windows (right stick); its own
//     HID gamepad collection (IG_00, 0x0001/0x0005) is read for the
//     optional thumbstick-as-keys mode (thumbstick.rs).
//   On firmware 1.2 (2026-11-30) the keys ALSO keep typing the onboard
//   keymap in device mode 3 (` 1-5 / Tab Q W E R T / Caps A S D F G /
//   Shift Z X C V / Ctrl B I Space — keys 09/14/15/16 = W/A/S/D) through
//   its keyboard collections (MI_01 Col01, MI_02); firmware 1.0 didn't.
//   Those keystrokes are blocked on the Interception thread (dpad.rs);
//   without Interception everything else still works.

use hidapi::HidApi;
use std::sync::OnceLock;

pub const VID: u16 = 0x1532;
pub const PID_PRO: u16 = 0x0244;
pub const PID_V2: u16 = 0x022B;
pub const PID_V2_PRO: u16 = 0x02EB;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Model {
    Pro,
    V2,
    V2Pro,
}

impl Model {
    /// Detection preference order when more than one is plugged in.
    pub const ALL: [Model; 3] = [Model::Pro, Model::V2, Model::V2Pro];

    pub fn pid(self) -> u16 {
        match self {
            Model::Pro => PID_PRO,
            Model::V2 => PID_V2,
            Model::V2Pro => PID_V2_PRO,
        }
    }

    #[cfg(test)]
    pub fn from_pid(pid: u16) -> Option<Model> {
        Model::ALL.into_iter().find(|m| m.pid() == pid)
    }

    /// Human-readable name for logs and the configui page title.
    pub fn name(self) -> &'static str {
        match self {
            Model::Pro => "Tartarus Pro",
            Model::V2 => "Tartarus V2",
            Model::V2Pro => "Tartarus V2 Pro",
        }
    }

    /// Stable lowercase id for JSON (configui's /api/device).
    pub fn id(self) -> &'static str {
        match self {
            Model::Pro => "pro",
            Model::V2 => "v2",
            Model::V2Pro => "v2pro",
        }
    }

    /// Pro and V2 Pro: per-key depth stream, hysteresis thresholds
    /// (t_on/t_off), and the live calibration view exist only on these.
    pub fn has_analog_keys(self) -> bool {
        matches!(self, Model::Pro | Model::V2Pro)
    }

    /// Pro and V2 Pro: the class-0x00/cmd-0x04 device-mode-3 command that
    /// starts the analog stream. Never sent to the V2.
    pub fn needs_streaming_unlock(self) -> bool {
        matches!(self, Model::Pro | Model::V2Pro)
    }

    /// transaction_id of the device-mode command: 0x01 is what the Pro has
    /// always been sent (hardware-verified, kept as is); the V2 Pro answers
    /// on 0x1F.
    pub fn mode_txn(self) -> u8 {
        match self {
            Model::Pro => 0x01,
            Model::V2 | Model::V2Pro => 0x1F,
        }
    }

    /// How many entries of the [keys.*] keymaps this model uses (key01..):
    /// 20 on the Pro and V2; 27 keys + the Keymap Cycle (key28) and Profile
    /// Cycle (key29) thumb buttons on the V2 Pro.
    pub fn key_count(self) -> usize {
        match self {
            Model::Pro | Model::V2 => 20,
            Model::V2Pro => 29,
        }
    }

    /// How many of those keys have an analog depth (and so an actuation
    /// point): the first 20 on the Pro, the first 27 on the V2 Pro.
    pub fn analog_key_count(self) -> usize {
        match self {
            Model::Pro => 20,
            Model::V2 => 0,
            Model::V2Pro => 27,
        }
    }

    /// The 8-way D-pad and the scroll wheel (+ its click): Pro and V2 only.
    pub fn has_dpad_and_wheel(self) -> bool {
        matches!(self, Model::Pro | Model::V2)
    }

    /// The thumbstick: V2 Pro only.
    pub fn has_thumbstick(self) -> bool {
        matches!(self, Model::V2Pro)
    }

    /// Whether `d` is this model's Razer control collection (razer_report
    /// feature reports: device mode, lighting, LEDs). Pro/V2: the
    /// 0x0001/0x0002 collection, matched exactly as before the V2 Pro
    /// existed. V2 Pro: the 0x000C/0x0001 collection on MI_03. The
    /// interface number matters there, since MI_01 has a consumer-control
    /// collection with the same usage.
    pub fn is_control_collection(self, d: &hidapi::DeviceInfo) -> bool {
        match self {
            Model::Pro | Model::V2 => d.usage_page() == 0x0001 && d.usage() == 0x0002,
            Model::V2Pro => d.interface_number() == 3 && d.usage_page() == 0x000C && d.usage() == 0x0001,
        }
    }

    /// True only for the V2: its 20 main keys are ordinary keyboard input,
    /// so they can only be remapped (device-aware, without touching a real
    /// keyboard) through the Interception driver. On the Pro, Interception
    /// is optional (D-pad/wheel only).
    pub fn keys_require_interception(self) -> bool {
        matches!(self, Model::V2)
    }

    /// transaction_id for the class-0x03 profile/keymap indicator LED
    /// commands. Pro keeps the value lighting.rs always used (0x1F); the V2
    /// uses 0xFF, matching OpenRazer's razerkbd_driver.c profile_led_* path
    /// for USB_DEVICE_ID_RAZER_TARTARUS_V2.
    /// The V2 Pro answers everything probed so far on 0x1F; whether its
    /// profile LEDs take class-0x03 commands at all is unverified.
    pub fn profile_led_txn(self) -> u8 {
        match self {
            Model::Pro | Model::V2Pro => 0x1F,
            Model::V2 => 0xFF,
        }
    }
}

/// Classifies a Windows hardware id / device path string (Interception's
/// get_hardware_id, Raw Input's RIDI_DEVICENAME, hidapi paths), e.g.
/// `HID\VID_1532&PID_022B&MI_00` -> Some(Model::V2). Case-insensitive;
/// requires both the VID marker and the model's PID marker. Any other
/// device -> None (callers must fail open: forward the event untouched).
pub fn model_from_hwid(hardware_id: &str) -> Option<Model> {
    let upper = hardware_id.to_ascii_uppercase();
    if !upper.contains(&format!("VID_{VID:04X}")) {
        return None;
    }
    Model::ALL
        .into_iter()
        .find(|m| upper.contains(&format!("PID_{:04X}", m.pid())))
}

/// First supported model currently enumerated by hidapi, in Model::ALL
/// order (Pro preferred if somehow both are plugged in). None = no
/// supported Tartarus connected.
pub fn detect(api: &HidApi) -> Option<Model> {
    Model::ALL.into_iter().find(|m| {
        api.device_list()
            .any(|d| d.vendor_id() == VID && d.product_id() == m.pid())
    })
}

/// Convenience for callers without an HidApi handle of their own (e.g.
/// configui): creates one, enumerates, drops it. None on hidapi init
/// failure too.
pub fn detect_now() -> Option<Model> {
    HidApi::new().ok().and_then(|api| detect(&api))
}

// The model the running driver (run_driver in main.rs) detected at startup.
// Set exactly once, before any other thread (Interception, Hypershift hook,
// tray, configui) starts; read anywhere afterwards. None = not running the
// driver loop (e.g. standalone `configui`/`emulate`) or not yet detected.
static ACTIVE: OnceLock<Model> = OnceLock::new();

pub fn set_active(model: Model) {
    let _ = ACTIVE.set(model);
}

pub fn active() -> Option<Model> {
    ACTIVE.get().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_round_trips() {
        for m in Model::ALL {
            assert_eq!(Model::from_pid(m.pid()), Some(m));
        }
        assert_eq!(Model::from_pid(0x0000), None);
        assert_eq!(Model::from_pid(0x0217), None); // NOT the V2 (old research.md typo)
    }

    #[test]
    fn hwid_classifies_both_models_case_insensitively() {
        assert_eq!(
            model_from_hwid(r"\??\HID#VID_1532&PID_0244&MI_00#a&146b6398&0&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}"),
            Some(Model::Pro)
        );
        assert_eq!(model_from_hwid(r"HID\VID_1532&PID_022B&MI_00"), Some(Model::V2));
        assert_eq!(model_from_hwid(r"hid\vid_1532&pid_022b&mi_01&col01"), Some(Model::V2));
        assert_eq!(model_from_hwid(r"HID\VID_1532&PID_02EB&REV_0101&MI_01&Col07"), Some(Model::V2Pro));
    }

    #[test]
    fn hwid_fails_open_for_other_devices() {
        assert_eq!(model_from_hwid(r"HID\VID_1532&PID_0000"), None); // other Razer device
        assert_eq!(model_from_hwid(r"HID\VID_046D&PID_022B"), None); // right PID, wrong vendor
        assert_eq!(model_from_hwid(r"HID\VID_046D&PID_C52B"), None);
        assert_eq!(model_from_hwid(""), None);
    }

    #[test]
    fn capability_flags_match_hardware() {
        assert!(Model::Pro.has_analog_keys() && Model::Pro.needs_streaming_unlock());
        assert!(!Model::Pro.keys_require_interception());
        assert!(!Model::V2.has_analog_keys() && !Model::V2.needs_streaming_unlock());
        assert!(Model::V2.keys_require_interception());
        assert_eq!(Model::Pro.profile_led_txn(), 0x1F);
        assert_eq!(Model::V2.profile_led_txn(), 0xFF);
        assert!(Model::V2Pro.has_analog_keys() && Model::V2Pro.needs_streaming_unlock());
        assert!(!Model::V2Pro.keys_require_interception());
        assert!(Model::V2Pro.has_thumbstick() && !Model::V2Pro.has_dpad_and_wheel());
        assert_eq!(Model::Pro.mode_txn(), 0x01);
        assert_eq!(Model::V2Pro.mode_txn(), 0x1F);
        for m in Model::ALL {
            assert!(m.key_count() <= crate::NUM_KEYS);
            assert!(m.analog_key_count() <= m.key_count());
        }
    }
}
