// The Tartarus V2 Pro's thumbstick ([thumbstick] in config.toml, configui's
// Thumbstick panel).
//
// To Windows the stick is an Xbox controller stick (the keypad's MI_00
// XInput interface) — the right one out of the box — so in the default
// mode, "analog", the driver leaves its input alone: games that support
// controllers read it directly. Which stick it is (`stick`) and whether it's
// turned to read "up" when pushed up (`orientation`) are settings stored on
// the keypad itself, which the driver can write (sync_keypad_settings). Mode
// "keys" turns it into up to two held direction keys (8-way: a diagonal
// holds both, e.g. W+D) plus a key for clicking the stick — the V2 Pro's
// stand-in for the old Tartarus D-pad. Games that read controllers still
// see the stick in that mode too (Windows offers no way to hide one
// controller without a filter driver); World of Warcraft ignores
// controllers unless its gamepad option is turned on.
//
// The stick is read from the keypad's own HID gamepad collection (IG_00),
// not through XInput: XInput numbers controllers 0-3 with no way to tell
// which one is the keypad, and this PC also has other controller devices.
//
// Probe findings (2026-11-30, see device.rs): out of the box the reported
// vector is the physical push rotated 90° clockwise (pushing up reads as
// right) — the stick is mounted turned. Firmware 1.2's "Rotated"
// orientation fixes that on the keypad; with the keypad on "Default" (or
// older firmware) keys mode turns the reading back by 90° itself, so either
// way pushing up presses the up key. `rotate` is any extra turn on top.
//
// The keypad settings (firmware 1.2+), found 2026-11-30 by recording Synapse
// Web's USB traffic (USBPcap) while flipping each one and reading XInput
// after every change: class 0x02 on the control interface, kept per onboard
// profile, args [profile, value]; reading one is the same command with bit
// 7 set and args [profile, 0], answering [profile, value]. The active
// profile is class 0x05 cmd 0x84 (args [0] -> [profile]).
//   0x39 input mode:  0 = true analog, 1 = 4-way (Synapse's 8-way is
//                     presumably 2). Stick and orientation only apply in
//                     true analog.
//   0x44 stick:       0 = right, 1 = left
//   0x45 orientation: 0 = default (as mounted), 1 = rotated
//
// Probe round 3 (2026-11-30, logs/probe.log): in device mode 3, 4-way (1)
// and 8-way (2) input modes change nothing a game sees — the Xbox
// controller stick still reports full analog values, and the keypad types
// no keys for the stick. So they can't be used to stop games reading the
// stick in keys mode. Switching the input mode away from true analog and
// back also reset stick/orientation to right/default.

use crate::config::{StickMode, StickOrientation, StickSide, ThumbstickConfig};
use crate::{eprintln, println};
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

const CLASS_PROFILE: u8 = 0x05;
const CMD_ACTIVE_PROFILE: u8 = 0x84;
const CLASS_STICK: u8 = 0x02;
const CMD_INPUT_MODE: u8 = 0x39;
const CMD_STICK_SIDE: u8 = 0x44;
const CMD_ORIENTATION: u8 = 0x45;
const READ: u8 = 0x80;
const INPUT_TRUE_ANALOG: u8 = 0;
const STATUS_OK: u8 = 0x02;
const STATUS_NOT_SUPPORTED: u8 = 0x05;

/// The keypad's thumbstick settings for its active profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeypadStick {
    pub profile: u8,
    pub left: bool,
    pub rotated: bool,
    pub input_mode: u8,
}

fn status_error(class: u8, cmd: u8, status: u8) -> String {
    let what = match status {
        0x03 => "failed",
        0x04 => "timed out",
        STATUS_NOT_SUPPORTED => "not supported",
        _ => "unexpected status",
    };
    format!("command 0x{class:02X}/0x{cmd:02X} {what} (status 0x{status:02X})")
}

/// Sends one command and returns its answer's first argument bytes
/// (resp[9..]), or why it didn't work (Err carries the status, if any).
fn command(ctrl: &hidapi::HidDevice, txn: u8, class: u8, cmd: u8, args: &[u8]) -> Result<[u8; 2], (String, Option<u8>)> {
    let resp = crate::razer_command(ctrl, txn, class, cmd, args).map_err(|e| (e, None))?;
    if resp[1] != STATUS_OK {
        return Err((status_error(class, cmd, resp[1]), Some(resp[1])));
    }
    Ok([resp[9], resp[10]])
}

/// Reads the active profile's thumbstick settings.
pub fn read_keypad_settings(ctrl: &hidapi::HidDevice, txn: u8) -> Result<KeypadStick, (String, Option<u8>)> {
    let profile = command(ctrl, txn, CLASS_PROFILE, CMD_ACTIVE_PROFILE, &[0])?[0];
    let read = |cmd: u8| command(ctrl, txn, CLASS_STICK, cmd | READ, &[profile, 0]).map(|a| a[1]);
    Ok(KeypadStick {
        profile,
        left: read(CMD_STICK_SIDE)? == 1,
        rotated: read(CMD_ORIENTATION)? == 1,
        input_mode: read(CMD_INPUT_MODE)?,
    })
}

/// What has to be written to the keypad so it matches `cfg`, as
/// (command, value) pairs in order. Pure (for tests).
fn planned_writes(current: KeypadStick, cfg: &ThumbstickConfig) -> Vec<(u8, u8)> {
    let mut writes = Vec::new();
    let want_left = match cfg.stick {
        StickSide::Keypad => current.left,
        StickSide::Left => true,
        StickSide::Right => false,
    };
    let want_rotated = match cfg.orientation {
        StickOrientation::Keypad => current.rotated,
        StickOrientation::Default => false,
        StickOrientation::Rotated => true,
    };
    let asked = cfg.stick != StickSide::Keypad || cfg.orientation != StickOrientation::Keypad;
    // Stick and orientation are only used in true analog input mode.
    if asked && current.input_mode != INPUT_TRUE_ANALOG {
        writes.push((CMD_INPUT_MODE, INPUT_TRUE_ANALOG));
    }
    if want_left != current.left {
        writes.push((CMD_STICK_SIDE, want_left as u8));
    }
    if want_rotated != current.rotated {
        writes.push((CMD_ORIENTATION, want_rotated as u8));
    }
    writes
}

fn describe(s: &KeypadStick) -> String {
    format!(
        "{} stick, orientation {}{}",
        if s.left { "left" } else { "right" },
        if s.rotated { "rotated (pushing up reads as up)" } else { "default (pushing up reads as right)" },
        if s.input_mode == INPUT_TRUE_ANALOG { String::new() } else { format!(", input mode {} (not true analog)", s.input_mode) }
    )
}

/// Reads the keypad's thumbstick settings and writes any that `cfg` asks
/// to change (only what differs, so the keypad's memory isn't rewritten on
/// every start). Returns the settings now in effect, or None if they can't
/// be read (e.g. firmware older than 1.2) — keys mode then assumes the
/// out-of-the-box orientation.
pub fn sync_keypad_settings(ctrl: &hidapi::HidDevice, txn: u8, cfg: &ThumbstickConfig) -> Option<KeypadStick> {
    let mut current = match read_keypad_settings(ctrl, txn) {
        Ok(s) => s,
        Err((e, status)) => {
            if status == Some(STATUS_NOT_SUPPORTED) {
                eprintln!(
                    "Tartarus V2 Pro thumbstick: this firmware has no stick/orientation settings \
                     (they need firmware 1.2 or newer, installed through Razer Synapse); \
                     [thumbstick] stick/orientation are ignored."
                );
            } else {
                eprintln!("WARNING: couldn't read the Tartarus V2 Pro's thumbstick settings: {e}");
            }
            return None;
        }
    };
    for (cmd, value) in planned_writes(current, cfg) {
        if let Err((e, _)) = command(ctrl, txn, CLASS_STICK, cmd, &[current.profile, value]) {
            eprintln!("WARNING: couldn't change the Tartarus V2 Pro's thumbstick settings: {e}");
            break;
        }
        match cmd {
            CMD_INPUT_MODE => current.input_mode = value,
            CMD_STICK_SIDE => current.left = value == 1,
            _ => current.rotated = value == 1,
        }
        println!(
            "Tartarus V2 Pro thumbstick: set {} (profile {}).",
            match (cmd, value) {
                (CMD_INPUT_MODE, _) => "input mode to true analog",
                (CMD_STICK_SIDE, 1) => "the left stick",
                (CMD_STICK_SIDE, _) => "the right stick",
                (_, 1) => "orientation to rotated",
                _ => "orientation to default",
            },
            current.profile
        );
    }
    println!(
        "Tartarus V2 Pro thumbstick (profile {}): {}.",
        current.profile,
        describe(&current)
    );
    Some(current)
}

/// One reading of the stick in XInput's convention: x grows to the right,
/// y grows upward, both -32768..=32767.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StickReading {
    pub x: i32,
    pub y: i32,
    pub click: bool,
}

/// Parses one report from the gamepad collection (14 bytes as hidapi
/// returns them): LX, LY, RX, RY and triggers as u16 little-endian centred
/// on 0x8000 (Y grows downward in HID, the opposite of XInput), then a
/// 16-bit button word (bit 8 = left stick click, bit 9 = right stick click)
/// and the hat switch. Uses whichever stick is deflected more — the V2 Pro
/// reports as the right stick, but Synapse can switch it to the left one.
pub fn parse_gamepad_report(buf: &[u8]) -> Option<StickReading> {
    if buf.len() < 12 {
        return None;
    }
    let word = |i: usize| u16::from_le_bytes([buf[i], buf[i + 1]]) as i32;
    let (lx, ly) = (word(0) - 0x8000, 0x7FFF - word(2));
    let (rx, ry) = (word(4) - 0x8000, 0x7FFF - word(6));
    let magnitude = |x: i32, y: i32| (x as i64) * (x as i64) + (y as i64) * (y as i64);
    let (x, y) = if magnitude(rx, ry) >= magnitude(lx, ly) { (rx, ry) } else { (lx, ly) };
    let buttons = word(10);
    Some(StickReading { x, y, click: buttons & 0x0300 != 0 })
}

/// Rotates (x, y) counter-clockwise by `degrees` (0, 90, 180 or 270).
pub fn rotate(x: i32, y: i32, degrees: u16) -> (i32, i32) {
    match degrees % 360 {
        90 => (-y, x),
        180 => (-x, -y),
        270 => (y, -x),
        _ => (x, y),
    }
}

const UP: usize = 0;
const DOWN: usize = 1;
const LEFT: usize = 2;
const RIGHT: usize = 3;
const CLICK: usize = 4;
const NAMES: [&str; 5] = ["up", "down", "left", "right", "click"];

/// One key edge to send, in order: (key, key_up, which control).
pub type StickSend = (VIRTUAL_KEY, bool, &'static str);

/// Which keys the stick is holding in "keys" mode. Pure: returns the key
/// edges to send instead of sending them.
#[derive(Default)]
pub struct StickKeys {
    // Some(vk) = held, with the key actually sent at press time (released
    // with that key even if the config changed meanwhile).
    held: [Option<VIRTUAL_KEY>; 5],
}

/// Degrees keys mode turns a reading by: the 90° the stick is mounted
/// turned, unless the keypad already corrects it (`keypad_rotated`), plus
/// the configured extra `rotate`.
pub fn keys_rotation(cfg: &ThumbstickConfig, keypad_rotated: bool) -> u16 {
    (cfg.rotate + if keypad_rotated { 0 } else { 90 }) % 360
}

impl StickKeys {
    pub fn update(&mut self, reading: StickReading, cfg: &ThumbstickConfig, keypad_rotated: bool) -> Vec<StickSend> {
        if cfg.mode != StickMode::Keys {
            return self.release_all();
        }
        let (x, y) = rotate(reading.x, reading.y, keys_rotation(cfg, keypad_rotated));
        // Press past `deadzone` percent of full tilt; let go below three
        // quarters of that, so a push resting right at the edge can't
        // flutter the key.
        let press_at = cfg.deadzone.clamp(1, 99) as i32 * 32767 / 100;
        let release_at = press_at * 3 / 4;
        let pushes = [(UP, y), (DOWN, -y), (LEFT, -x), (RIGHT, x)];
        let keys = [cfg.up, cfg.down, cfg.left, cfg.right, cfg.click];
        let mut out = Vec::new();
        for (dir, amount) in pushes {
            let want = match self.held[dir] {
                Some(_) => amount >= release_at,
                None => amount > press_at,
            };
            self.set(dir, want, keys[dir], &mut out);
        }
        self.set(CLICK, reading.click, keys[CLICK], &mut out);
        out
    }

    fn set(&mut self, control: usize, want: bool, key: VIRTUAL_KEY, out: &mut Vec<StickSend>) {
        match (self.held[control], want) {
            (None, true) => {
                self.held[control] = Some(key);
                out.push((key, false, NAMES[control]));
            }
            (Some(held), false) => {
                self.held[control] = None;
                out.push((held, true, NAMES[control]));
            }
            _ => {}
        }
    }

    pub fn release_all(&mut self) -> Vec<StickSend> {
        let mut out = Vec::new();
        for (control, slot) in self.held.iter_mut().enumerate() {
            if let Some(key) = slot.take() {
                out.push((key, true, NAMES[control]));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vkname::vk_from_name;

    fn keys_cfg() -> ThumbstickConfig {
        ThumbstickConfig { mode: StickMode::Keys, ..ThumbstickConfig::defaults() }
    }

    fn vk(name: &str) -> VIRTUAL_KEY {
        vk_from_name(name).unwrap()
    }

    #[test]
    fn gamepad_reports_from_the_probe_decode_to_xinput_values() {
        // At rest (probe round 1): every axis centred.
        let rest = [0x00, 0x80, 0xFF, 0x7F, 0x00, 0x80, 0xFF, 0x7F, 0x00, 0x80, 0, 0, 0, 0];
        assert_eq!(parse_gamepad_report(&rest), Some(StickReading { x: 0, y: 0, click: false }));
        // RX 0x9117 / RY 0x7C76 was logged next to XInput R=(4160, 905).
        let r = parse_gamepad_report(&[0x00, 0x80, 0xFF, 0x7F, 0x17, 0x91, 0x76, 0x7C, 0x00, 0x80, 0, 0, 0, 0]).unwrap();
        assert_eq!((r.x, r.y), (0x1117, 0x7FFF - 0x7C76));
        // RY 0x2376 was logged next to XInput R=(3670, 19369): up is positive.
        let up = parse_gamepad_report(&[0x00, 0x80, 0xFF, 0x7F, 0x2D, 0x8F, 0x76, 0x23, 0x00, 0x80, 0, 0, 0, 0]).unwrap();
        assert!(up.y > 19000);
        // Stick click: button word 0x0200.
        let click = parse_gamepad_report(&[0x00, 0x80, 0xFF, 0x7F, 0x38, 0x8E, 0x53, 0x90, 0x00, 0x80, 0x00, 0x02, 0, 0]).unwrap();
        assert!(click.click);
        assert_eq!(parse_gamepad_report(&[0; 8]), None);
    }

    #[test]
    fn the_more_deflected_stick_wins() {
        // Left stick pushed fully left, right stick centred.
        let r = parse_gamepad_report(&[0x00, 0x00, 0xFF, 0x7F, 0x00, 0x80, 0xFF, 0x7F, 0x00, 0x80, 0, 0, 0, 0]).unwrap();
        assert_eq!((r.x, r.y), (-0x8000, 0));
    }

    #[test]
    fn rotation_undoes_the_probed_orientation() {
        // Probe: pushing up read as +x, left as +y, right as -y, down as -x.
        assert_eq!(rotate(32767, 0, 90), (0, 32767)); // up
        assert_eq!(rotate(0, 32767, 90), (-32767, 0)); // left
        assert_eq!(rotate(0, -32768, 90), (32768, 0)); // right
        assert_eq!(rotate(-32768, 0, 90), (0, -32768)); // down
        assert_eq!(rotate(5, 7, 0), (5, 7));
        assert_eq!(rotate(5, 7, 180), (-5, -7));
        assert_eq!(rotate(5, 7, 270), (7, -5));
    }

    // Readings in these tests are already "pushing up reads as up", i.e. a
    // keypad set to the rotated orientation.
    const ROTATED: bool = true;

    #[test]
    fn keys_mode_holds_direction_keys_with_diagonals_and_hysteresis() {
        let cfg = ThumbstickConfig { deadzone: 40, ..keys_cfg() };
        let mut s = StickKeys::default();
        let at = |x, y| StickReading { x, y, click: false };
        // Small wiggles inside the deadzone do nothing.
        assert_eq!(s.update(at(5000, -5000), &cfg, ROTATED), vec![]);
        // Up past 40%.
        assert_eq!(s.update(at(0, 20000), &cfg, ROTATED), vec![(vk("W"), false, "up")]);
        // Up-right diagonal adds D, keeps W.
        assert_eq!(s.update(at(20000, 20000), &cfg, ROTATED), vec![(vk("D"), false, "right")]);
        // Easing to 35% keeps both (release only below 30%).
        assert_eq!(s.update(at(11500, 11500), &cfg, ROTATED), vec![]);
        // Back to centre releases both.
        assert_eq!(s.update(at(0, 0), &cfg, ROTATED), vec![(vk("W"), true, "up"), (vk("D"), true, "right")]);
        // Down-left.
        assert_eq!(
            s.update(at(-30000, -30000), &cfg, ROTATED),
            vec![(vk("S"), false, "down"), (vk("A"), false, "left")]
        );
        assert_eq!(s.release_all(), vec![(vk("S"), true, "down"), (vk("A"), true, "left")]);
    }

    #[test]
    fn pushing_up_is_the_up_key_in_either_keypad_orientation() {
        // Keypad on "default" (or firmware < 1.2): pushing up reads as +x,
        // as the probe and the Synapse Web capture both saw.
        let mut s = StickKeys::default();
        assert_eq!(
            s.update(StickReading { x: 32767, y: 0, click: false }, &keys_cfg(), false),
            vec![(vk("W"), false, "up")]
        );
        // Keypad on "rotated": pushing up reads as up.
        let mut s = StickKeys::default();
        assert_eq!(
            s.update(StickReading { x: 0, y: 32767, click: false }, &keys_cfg(), ROTATED),
            vec![(vk("W"), false, "up")]
        );
        // The configured extra rotation comes on top.
        let cfg = ThumbstickConfig { rotate: 270, ..keys_cfg() };
        assert_eq!((keys_rotation(&cfg, false), keys_rotation(&cfg, true)), (0, 270));
    }

    #[test]
    fn click_and_mode_changes() {
        let mut s = StickKeys::default();
        let cfg = keys_cfg();
        assert_eq!(s.update(StickReading { x: 0, y: 0, click: true }, &cfg, ROTATED), vec![(vk("SPACE"), false, "click")]);
        // A key held under one config is released with that same key, even
        // if the mapping changes meanwhile.
        let remapped = ThumbstickConfig { click: vk("M"), ..cfg };
        assert_eq!(
            s.update(StickReading { x: 0, y: 0, click: false }, &remapped, ROTATED),
            vec![(vk("SPACE"), true, "click")]
        );
        // Analog mode releases anything held and sends nothing.
        s.update(StickReading { x: 0, y: 32767, click: false }, &cfg, ROTATED);
        let analog = ThumbstickConfig::defaults();
        assert_eq!(analog.mode, StickMode::Analog);
        assert_eq!(s.update(StickReading { x: 0, y: 32767, click: true }, &analog, ROTATED), vec![(vk("W"), true, "up")]);
        assert_eq!(s.update(StickReading { x: 0, y: 32767, click: true }, &analog, ROTATED), vec![]);
    }

    #[test]
    fn keypad_settings_are_only_written_when_they_differ() {
        let current = KeypadStick { profile: 1, left: false, rotated: false, input_mode: INPUT_TRUE_ANALOG };
        let cfg = ThumbstickConfig::defaults();
        // "keypad" for both: nothing is ever written.
        assert!(planned_writes(current, &cfg).is_empty());
        assert!(planned_writes(KeypadStick { input_mode: 1, ..current }, &cfg).is_empty());
        // Left + rotated, as captured from Synapse Web: 0x44 [p, 1], 0x45 [p, 1].
        let want = ThumbstickConfig { stick: StickSide::Left, orientation: StickOrientation::Rotated, ..cfg };
        assert_eq!(planned_writes(current, &want), vec![(0x44, 1), (0x45, 1)]);
        // Already that way: nothing to do.
        let done = KeypadStick { left: true, rotated: true, ..current };
        assert!(planned_writes(done, &want).is_empty());
        // Back to the right stick only; orientation left as the keypad has it.
        let right = ThumbstickConfig { stick: StickSide::Right, ..cfg };
        assert_eq!(planned_writes(done, &right), vec![(0x44, 0)]);
        // A keypad on 4-way input is switched to true analog first.
        let four_way = KeypadStick { input_mode: 1, ..done };
        assert_eq!(planned_writes(four_way, &right), vec![(0x39, 0), (0x44, 0)]);
        let default_orientation = ThumbstickConfig { orientation: StickOrientation::Default, ..cfg };
        assert_eq!(planned_writes(done, &default_orientation), vec![(0x45, 0)]);
    }
}
