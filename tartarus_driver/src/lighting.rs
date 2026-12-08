// LED lighting control (Razer "extended matrix" protocol, command_class
// 0x0f) over the same Interface 2 ("Razer Control Device", usage_page
// 0x0001 / usage 0x0002) razer_report channel on both the Tartarus Pro and
// the Tartarus V2. Protocol details are from a research pass over
// OpenRazer's driver source (driver/razerchromacommon.c, razerkbd_driver.c,
// PR #2336/#2710) — see docs/research_internal.md §4 for the full write-up
// and citations. Verified on a real Tartarus V2 (2026-11-27) by reading the
// device state back after the driver ran: "static" (exact RGB), "spectrum"
// and brightness all apply as-is, with the same commands as on the Pro.
//
// Two things this file deliberately does NOT implement, both flagged as
// future work in the research doc:
//   - Per-key custom RGB frames (command_id 0x03): the Tartarus Pro exposes
//     its 20-ish key LEDs as a 1x21 linear matrix, but which physical key is
//     which column index is unconfirmed and needs empirical calibration
//     (light one column at a time and watch which key lights up) — the same
//     kind of hands-on verification the D-pad scancode mapping needed.
//   - Starlight and breathing-random effects: cheap to add later (same
//     command shape as what's here), just not exposed yet to keep the
//     first configui lighting panel small.
//
// Protocol note (per the research): matrix lighting commands use
// transaction_id 0x1f on both the Pro and V2, NOT the 0x01 the Pro's
// device-mode unlock command uses — those are two different, independently-
// confirmed constants for two different command classes, not a typo.

use crate::{eprintln, println};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

pub enum WaveDirection {
    Left,
    Right,
}

pub enum Effect {
    Off,
    Static(Color),
    Breathing(Color),
    Spectrum,
    Wave(WaveDirection),
    Reactive { speed: u8, color: Color },
}

pub struct LightingConfig {
    pub effect: Effect,
    pub brightness: Option<u8>,
}

const LIGHTING_TXN: u8 = 0x1f;
const CLASS_MATRIX: u8 = 0x0f;
const CMD_SET_EFFECT: u8 = 0x02;
const CMD_SET_BRIGHTNESS: u8 = 0x04;
// VARSTORE (persistent) + BACKLIGHT_LED, per razercommon.h — every "set
// effect" / "set brightness" command starts with this same two-byte prefix.
const ARG_VARSTORE_BACKLIGHT: [u8; 2] = [0x01, 0x05];

fn effect_args(effect: &Effect) -> Vec<u8> {
    let mut args = ARG_VARSTORE_BACKLIGHT.to_vec();
    match effect {
        Effect::Off => args.extend([0x00, 0x00, 0x00, 0x00]),
        Effect::Static(c) => args.extend([0x01, 0x00, 0x00, 0x01, c.r, c.g, c.b]),
        Effect::Breathing(c) => args.extend([0x02, 0x01, 0x00, 0x01, c.r, c.g, c.b]),
        Effect::Spectrum => args.extend([0x03, 0x00, 0x00, 0x00]),
        Effect::Wave(dir) => {
            let direction_byte = match dir {
                WaveDirection::Left => 0x01,
                WaveDirection::Right => 0x02,
            };
            args.extend([0x04, direction_byte, 0x28, 0x00]);
        }
        Effect::Reactive { speed, color } => {
            args.extend([0x05, 0x00, *speed, 0x01, color.r, color.g, color.b]);
        }
    }
    args
}

fn effect_name(effect: &Effect) -> &'static str {
    match effect {
        Effect::Off => "off",
        Effect::Static(_) => "static",
        Effect::Breathing(_) => "breathing",
        Effect::Spectrum => "spectrum",
        Effect::Wave(_) => "wave",
        Effect::Reactive { .. } => "reactive",
    }
}

/// Sends a razer_report Feature Report, waits for the device to finish
/// processing it (see wait_for_response), and logs the result: `on_success`
/// (only evaluated if the device confirms it) for the success line, or
/// `WARNING: failed to send {what} command: {e}` on failure. Shared by every
/// lighting-related command below (effect, brightness, profile-indicator
/// LED) so this send-then-log shape only exists once. `what` feeds directly
/// into the WARNING text, so keep it matching what USAGE.md's
/// troubleshooting table tells users to grep for (currently the "lighting
/// effect"/"lighting brightness" call sites — both start with "lighting",
/// matching USAGE.md's `WARNING: failed to send lighting ...`).
/// Returns false only when the device answered with an explicit failure /
/// not-supported status (the command will never work, so callers may stop
/// resending it).
fn send_control_command(
    ctrl: &hidapi::HidDevice,
    cmd: [u8; 91],
    what: &str,
    on_success: impl FnOnce() -> String,
) -> bool {
    if let Err(e) = ctrl.send_feature_report(&cmd) {
        eprintln!("WARNING: failed to send {what} command: {e}");
        return true;
    }
    match wait_for_response(ctrl, &cmd) {
        Ok(Confirmed::Yes) => println!("{}", on_success()),
        Ok(Confirmed::Unreadable(e)) => println!("{} (sent; device response unreadable: {e})", on_success()),
        Err(e) => {
            eprintln!("WARNING: failed to send {what} command: {e}");
            return !(e.contains("status 0x03") || e.contains("status 0x05"));
        }
    }
    true
}

// razer_report status byte (razercommon.h), byte 1 of the response.
const STATUS_SUCCESS: u8 = 0x02;
const STATUS_FAILURE: u8 = 0x03;
const STATUS_TIMEOUT: u8 = 0x04;
const STATUS_NOT_SUPPORTED: u8 = 0x05;
// Upper bound on how long one command may keep the caller waiting. A
// Tartarus V2 answers well within a few ms; this only bounds a misbehaving
// or busy device.
const RESPONSE_TIMEOUT: Duration = Duration::from_millis(50);

enum Confirmed {
    Yes,
    // The command was sent, but reading the response back failed — treated
    // as "probably applied" (exactly the pre-v1.1 fire-and-forget behavior)
    // rather than a failure.
    Unreadable(hidapi::HidError),
}

/// Reads the razer_report response back until the device reports a final
/// status for THIS command (class/cmd echoed), the way OpenRazer's
/// razer_get_usb_response does.
///
/// Why this exists (found on a real Tartarus V2, 2026-11-27): the commands
/// used to be fire-and-forget, sent back to back — effect, brightness, then
/// the layer-indicator LED. The device reported each one as sent, yet the
/// LED command was silently dropped (a read-back showed the LED unchanged),
/// while the very same command sent on its own, or after waiting for the
/// previous response, applied every time. The firmware evidently discards a
/// command that arrives while it's still busy with the previous one. Waiting
/// for each response serializes them, and as a bonus turns a rejected
/// command (failure / not supported) into a real WARNING instead of a false
/// "success" log line. Plausibly also why the indicator never lit on the
/// Pro, whose startup sends the same back-to-back sequence.
fn wait_for_response(ctrl: &hidapi::HidDevice, cmd: &[u8; 91]) -> Result<Confirmed, String> {
    let deadline = Instant::now() + RESPONSE_TIMEOUT;
    loop {
        std::thread::sleep(Duration::from_millis(1));
        let mut resp = [0u8; 91]; // resp[0] = report id 0, same layout as build_razer_cmd
        match ctrl.get_feature_report(&mut resp) {
            Ok(n) if n >= 9 => {
                // Layout (see build_razer_cmd): [1]=status, [7]=class, [8]=cmd.
                let ours = resp[7] == cmd[7] && resp[8] == cmd[8];
                match resp[1] {
                    STATUS_SUCCESS if ours => return Ok(Confirmed::Yes),
                    STATUS_FAILURE if ours => return Err("the device reported failure (status 0x03)".into()),
                    STATUS_TIMEOUT if ours => return Err("the device reported a timeout (status 0x04)".into()),
                    STATUS_NOT_SUPPORTED if ours => {
                        return Err("the device does not support this command (status 0x05)".into());
                    }
                    // 0x00 new / 0x01 busy, or still echoing an older
                    // command: not done yet, keep polling.
                    _ => {}
                }
            }
            Ok(_) => {}
            Err(e) => return Ok(Confirmed::Unreadable(e)),
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "no final response from the device within {} ms (busy?)",
                RESPONSE_TIMEOUT.as_millis()
            ));
        }
    }
}

/// Sends the configured effect (and brightness, if set) to Interface 2.
/// Called once at driver startup, right alongside the device-mode-3 unlock
/// command, using the same already-open control-device handle. Failures are
/// logged but non-fatal — a lighting command failing has no bearing on the
/// analog keys, D-pad, or Hypershift, all of which keep working normally.
pub fn apply(ctrl: &hidapi::HidDevice, lighting: &LightingConfig) {
    let args = effect_args(&lighting.effect);
    let cmd = crate::build_razer_cmd(LIGHTING_TXN, CLASS_MATRIX, CMD_SET_EFFECT, &args);
    send_control_command(ctrl, cmd, "lighting effect", || {
        format!("Lighting: effect set to \"{}\".", effect_name(&lighting.effect))
    });

    if let Some(brightness) = lighting.brightness {
        let args = [ARG_VARSTORE_BACKLIGHT[0], ARG_VARSTORE_BACKLIGHT[1], brightness];
        let cmd = crate::build_razer_cmd(LIGHTING_TXN, CLASS_MATRIX, CMD_SET_BRIGHTNESS, &args);
        send_control_command(ctrl, cmd, "lighting brightness", || format!("Lighting: brightness set to {brightness}."));
    }
}

// ===========================================================================
// Layer indicator: profile LEDs (command_class 0x03, "standard LED")
// ===========================================================================
//
// The keypad has 3 separate fixed-color keymap-indicator LEDs on its side
// strip (red/green/blue, LED ids 0x0C/0x0D/0x0E), physically and
// protocol-wise independent of the main 1x21 key matrix — a completely
// different command_class (0x03, not the matrix's 0x0f), so toggling one
// never disrupts whatever main effect (static/spectrum/breathing/etc.) is
// currently running. Used here to give Hypershift a hardware status light:
// on while a non-Default layer is active, off for Default. Research:
// docs/research_internal.md §5.
//
// Model differences:
//   - Tartarus V2: a read-only hardware probe confirmed that all 3 indicator
//     LEDs exist and report real state. OpenRazer drives the V2's profile
//     LEDs with transaction_id 0xFF (`Model::V2.profile_led_txn()`).
//   - Tartarus Pro: OpenRazer has never implemented these for the Pro (its
//     merged PR left them as "will be added later"). Real-hardware testing
//     (docs/research_internal.md §5.6) tried both 0xFF and 0x1f (default
//     fallback below) — the command completes without error either way, but
//     the LED never visibly lit on the Pro, so Pro support remains
//     unverified.
const LAYER_INDICATOR_TXN: u8 = 0x1f;
const CLASS_STANDARD_LED: u8 = 0x03;
const CMD_SET_LED_STATE: u8 = 0x00;
// NOSTORE (not VARSTORE): this toggles on every Hypershift press/release, so
// deliberately volatile — writing to the device's persistent storage that
// often would be pointless wear with no benefit (the LED only needs to
// reflect live state, never survive a power cycle on its own).
const ARG_NOSTORE: u8 = 0x00;

fn indicator_txn(model: Option<crate::device::Model>) -> u8 {
    model.map_or(LAYER_INDICATOR_TXN, |m| m.profile_led_txn())
}

pub enum ProfileLedColor {
    Red,
    Green,
    Blue,
}

impl ProfileLedColor {
    fn led_id(&self) -> u8 {
        match self {
            ProfileLedColor::Red => 0x0C,
            ProfileLedColor::Green => 0x0D,
            ProfileLedColor::Blue => 0x0E,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            ProfileLedColor::Red => "red",
            ProfileLedColor::Green => "green",
            ProfileLedColor::Blue => "blue",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "red" => Some(ProfileLedColor::Red),
            "green" => Some(ProfileLedColor::Green),
            "blue" => Some(ProfileLedColor::Blue),
            _ => None,
        }
    }
}

pub struct LayerIndicatorConfig {
    pub color: ProfileLedColor,
}

/// Sends a set-LED-state command for one profile indicator LED. Called from
/// the driver loop on every Hypershift active/inactive transition (see
/// run_driver in main.rs), using the same already-open Interface 2 handle as
/// the startup unlock/effect commands. Failures are logged but non-fatal —
/// exactly like the main lighting effect, this has no bearing on keypad
/// keys, D-pad, or Hypershift itself continuing to work correctly.
// Set once the Tartarus V2 Pro has refused the indicator command (its
// side LEDs don't take the class-0x03 command the Pro/V2 use — found
// 2026-11-30, status 0x03): from then on it isn't resent on every Hyper
// Shift press. The Pro and V2 keep sending it every time, as they always
// have.
static INDICATOR_REFUSED: AtomicBool = AtomicBool::new(false);

pub fn set_layer_indicator(ctrl: &hidapi::HidDevice, color: &ProfileLedColor, on: bool) {
    if INDICATOR_REFUSED.load(Ordering::Relaxed) {
        return;
    }
    let args = [ARG_NOSTORE, color.led_id(), on as u8];
    let model = crate::device::active();
    let txn = indicator_txn(model);
    let cmd = crate::build_razer_cmd(txn, CLASS_STANDARD_LED, CMD_SET_LED_STATE, &args);
    let accepted = send_control_command(ctrl, cmd, "layer indicator LED", || {
        format!(
            "Layer indicator: {} LED {}.",
            color.name(),
            if on { "on (non-Default layer active)" } else { "off (Default layer)" }
        )
    });
    if !accepted && model == Some(crate::device::Model::V2Pro) {
        INDICATOR_REFUSED.store(true, Ordering::Relaxed);
        eprintln!(
            "The Tartarus V2 Pro doesn't support the layer indicator LED command; it won't be sent again \
             (turn [layer_indicator] off to skip it at startup too)."
        );
    }
}

/// Parses a 6-hex-digit "RRGGBB" string (case-insensitive, no leading '#').
pub fn parse_hex_color(s: &str) -> Option<Color> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Color { r, g, b })
}

pub fn color_to_hex(c: &Color) -> String {
    format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_color_round_trips() {
        let c = parse_hex_color("Ff6A00").unwrap();
        assert_eq!((c.r, c.g, c.b), (0xff, 0x6a, 0x00));
        assert_eq!(color_to_hex(&c), "FF6A00");
    }

    #[test]
    fn hex_color_rejects_malformed_input() {
        assert!(parse_hex_color("FF6A0").is_none()); // too short
        assert!(parse_hex_color("FF6A00FF").is_none()); // too long
        assert!(parse_hex_color("GGGGGG").is_none()); // not hex
    }

    #[test]
    fn profile_led_color_name_round_trips() {
        for name in ["red", "green", "blue"] {
            let color = ProfileLedColor::from_name(name).unwrap();
            assert_eq!(color.name(), name);
        }
        assert!(ProfileLedColor::from_name("purple").is_none());
    }

    #[test]
    fn indicator_txn_matches_model() {
        assert_eq!(indicator_txn(None), LAYER_INDICATOR_TXN);
        assert_eq!(indicator_txn(Some(crate::device::Model::Pro)), 0x1f);
        assert_eq!(indicator_txn(Some(crate::device::Model::V2)), 0xff);
    }

    #[test]
    fn effect_args_match_researched_data_sizes() {
        // data_size in the wire format is just args.len() (build_razer_cmd
        // sets it from the slice length), so this doubles as a check that
        // each effect produces the byte count the research doc recorded.
        assert_eq!(effect_args(&Effect::Off).len(), 6);
        assert_eq!(effect_args(&Effect::Static(Color { r: 1, g: 2, b: 3 })).len(), 9);
        assert_eq!(effect_args(&Effect::Breathing(Color { r: 1, g: 2, b: 3 })).len(), 9);
        assert_eq!(effect_args(&Effect::Spectrum).len(), 6);
        assert_eq!(effect_args(&Effect::Wave(WaveDirection::Left)).len(), 6);
        assert_eq!(
            effect_args(&Effect::Reactive { speed: 2, color: Color { r: 1, g: 2, b: 3 } }).len(),
            9
        );
    }
}
