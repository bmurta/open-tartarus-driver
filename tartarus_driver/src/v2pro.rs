// ===========================================================================
// Tartarus V2 Pro (PID 0x02EB): analog keys, thumb buttons, thumbstick
// ===========================================================================
//
// Protocol, reverse-engineered with the `probe` subcommand on the user's
// keypad (2026-11-30, firmware v1.0; the raw logs, logs/probe-round1.log and
// probe-round2.log, are local and gitignored):
//
//   - run_driver switches the keypad to device mode 3 on its control
//     interface (device.rs), exactly like the Tartarus Pro's unlock. From
//     then on its 27 keys are reported here. On firmware 1.0 they also
//     stopped typing on their own; on 1.2 they keep typing the onboard
//     keymap, which dpad.rs blocks through Interception.
//   - MI_01 Col07, report 0x0B: every key currently pressed, as
//     [index, depth_hi, depth_lo] triples, as many as are pressed (several
//     per report), terminated by index 0. Depth is 16-bit big-endian,
//     0x0000 (up) to 0xFFFF (bottomed out); a lone `0B 00 00 00` means no
//     key is pressed. The index is the switch's position in the keypad's
//     internal matrix, not the keycap number — see KEY_INDEX.
//   - MI_01 Col03, report 0x04: the thumb buttons, as a list of codes of the
//     buttons currently held (0x01 Hypershift, 0x67 Keymap Cycle, 0x68
//     Profile Cycle), 0x00 when none is. In mode 3 the keypad no longer
//     switches its onboard keymaps/profiles on those two buttons — they are
//     free buttons, used here as key28/key29 of the keymap.
//   - MI_01 Col04, report 0x05: keymap/profile change notices; only seen in
//     the normal mode, ignored.
//   - The thumbstick: see thumbstick.rs.
//
// Depths are scaled to the 0-255 range the Tartarus Pro reports (the high
// byte), so [actuation] t_on/t_off, per-key overrides and configui's live
// calibration mean the same thing on both models. 255 steps over the
// switch's 4.0 mm of travel is ~0.016 mm per step.
//
// All of this is read on run_driver's own thread: hidapi handles only
// deliver reports to the thread that opened them (see run_driver).

use crate::combo::KeyBinding;
use crate::device::{PID_V2_PRO, VID};
use crate::thumbstick::{self, StickKeys};
use crate::{eprintln, println, NUM_KEYS};
use hidapi::{HidApi, HidDevice};
use std::collections::HashSet;
use std::time::Instant;

/// The keypad's analog keys: key01..key27.
pub const ANALOG_KEYS: usize = 27;
/// The Keymap Cycle / Profile Cycle thumb buttons, as keymap entries key28
/// and key29 (0-based indexes 27 and 28).
pub const KEYMAP_CYCLE_KEY: usize = 27;
pub const PROFILE_CYCLE_KEY: usize = 28;

const REPORT_KEYS: u8 = 0x0B;
const REPORT_BUTTONS: u8 = 0x04;
const REPORT_NOTICE: u8 = 0x05;

const BUTTON_HYPERSHIFT: u8 = 0x01;
const BUTTON_KEYMAP_CYCLE: u8 = 0x67;
const BUTTON_PROFILE_CYCLE: u8 = 0x68;

/// KEY_INDEX[n] is the matrix index report 0x0B uses for keycap n+1 (from
/// the probe: every key pressed once in keycap order). Rows of six for
/// keys 01-18, then 19-23, then the four keys nearest the thumb.
const KEY_INDEX: [u8; ANALOG_KEYS] = [
    1, 2, 3, 4, 5, 6, // key01-06
    16, 17, 18, 19, 20, 21, // key07-12
    30, 31, 32, 33, 34, 35, // key13-18
    44, 46, 47, 48, 49, // key19-23
    58, 50, 24, 61, // key24-27
];

/// The 0-based key (keymap position) a matrix index belongs to.
fn key_for_index(index: u8) -> Option<usize> {
    KEY_INDEX.iter().position(|&i| i == index)
}

/// Report 0x0B -> 0-255 depth per key (keys not listed are up). None for
/// any other report. Unknown matrix indexes are skipped and returned
/// separately so the caller can log them.
fn parse_keys_report(buf: &[u8]) -> Option<([u8; ANALOG_KEYS], Vec<u8>)> {
    if buf.first() != Some(&REPORT_KEYS) {
        return None;
    }
    let mut depths = [0u8; ANALOG_KEYS];
    let mut unknown = Vec::new();
    for triple in buf[1..].as_chunks::<3>().0 {
        let index = triple[0];
        if index == 0 {
            break;
        }
        match key_for_index(index) {
            Some(key) => depths[key] = triple[1], // high byte of the 16-bit depth
            None => unknown.push(index),
        }
    }
    Some((depths, unknown))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ThumbButtons {
    hypershift: bool,
    keymap_cycle: bool,
    profile_cycle: bool,
}

/// Report 0x04 -> which thumb buttons are held, plus any unknown codes.
fn parse_buttons_report(buf: &[u8]) -> Option<(ThumbButtons, Vec<u8>)> {
    if buf.first() != Some(&REPORT_BUTTONS) {
        return None;
    }
    let mut held = ThumbButtons::default();
    let mut unknown = Vec::new();
    for &code in buf[1..].iter().take_while(|&&c| c != 0) {
        match code {
            BUTTON_HYPERSHIFT => held.hypershift = true,
            BUTTON_KEYMAP_CYCLE => held.keymap_cycle = true,
            BUTTON_PROFILE_CYCLE => held.profile_cycle = true,
            other => unknown.push(other),
        }
    }
    Some((held, unknown))
}

/// The collections run_driver (and configui's live calibration) read: the
/// three vendor-usage (0x0001/0x0000) collections on MI_01 — keys, thumb
/// buttons and notices, told apart by report id.
pub fn open_key_collections(api: &HidApi) -> Vec<HidDevice> {
    api.device_list()
        .filter(|d| {
            d.vendor_id() == VID
                && d.product_id() == PID_V2_PRO
                && d.interface_number() == 1
                && d.usage_page() == 0x0001
                && d.usage() == 0x0000
        })
        .filter_map(|info| match info.open_device(api) {
            Ok(dev) => {
                let _ = dev.set_blocking_mode(false);
                Some(dev)
            }
            Err(e) => {
                eprintln!("[v2pro] could not open {}: {e}", info.path().to_string_lossy());
                None
            }
        })
        .collect()
}

fn open_gamepad(api: &HidApi) -> Option<HidDevice> {
    let info = api
        .device_list()
        .find(|d| d.vendor_id() == VID && d.product_id() == PID_V2_PRO && d.usage_page() == 0x0001 && d.usage() == 0x0005)?
        .clone();
    match info.open_device(api) {
        Ok(dev) => {
            let _ = dev.set_blocking_mode(false);
            Some(dev)
        }
        Err(e) => {
            eprintln!("[v2pro] could not open the thumbstick's gamepad interface ({e}); thumbstick keys mode won't work.");
            None
        }
    }
}

/// Depths for configui's live calibration: the keys report, if `buf` is one.
pub fn calibration_depths(buf: &[u8]) -> Option<[u8; ANALOG_KEYS]> {
    parse_keys_report(buf).map(|(depths, _)| depths)
}

pub struct V2ProInput {
    collections: Vec<HidDevice>,
    gamepad: Option<HidDevice>,
    analog: [u8; ANALOG_KEYS],
    buttons: ThumbButtons,
    stick: StickKeys,
    // The keypad's own thumbstick orientation is "rotated" (pushing up
    // already reads as up), so keys mode mustn't turn it again.
    keypad_rotated: bool,
    buf: [u8; 64],
    logged_unknown: HashSet<(u8, u8)>, // (report id, code/index)
}

impl V2ProInput {
    /// Opens the key/button collections (exits the process if none can be,
    /// like the Pro's open_analog_devices) and the gamepad collection.
    pub fn open_or_exit(api: &HidApi) -> Self {
        let collections = open_key_collections(api);
        if collections.is_empty() {
            eprintln!("Tartarus V2 Pro: its key interface (MI_01) could not be opened.");
            std::process::exit(1);
        }
        V2ProInput {
            collections,
            gamepad: open_gamepad(api),
            analog: [0; ANALOG_KEYS],
            buttons: ThumbButtons::default(),
            stick: StickKeys::default(),
            keypad_rotated: false,
            buf: [0; 64],
            logged_unknown: HashSet::new(),
        }
    }

    pub fn collection_count(&self) -> usize {
        self.collections.len() + usize::from(self.gamepad.is_some())
    }

    /// Reads everything queued and acts on it: key depths and the Keymap/
    /// Profile Cycle buttons go through the shared hysteresis + keymap
    /// (process_key_depths), Hypershift through hypershift.rs, the stick
    /// through thumbstick.rs. Every report is handled in order, so a press
    /// and release arriving in the same poll are both seen.
    pub fn poll(&mut self, layer: usize, pressed: &mut [Option<KeyBinding>; NUM_KEYS], start: Instant) {
        for i in 0..self.collections.len() {
            for _ in 0..64 {
                let n = match self.collections[i].read(&mut self.buf) {
                    Ok(n) if n > 0 => n,
                    _ => break,
                };
                let report = self.buf;
                self.handle_report(&report[..n], layer, pressed, start);
            }
        }
        self.poll_stick();
    }

    fn handle_report(&mut self, report: &[u8], layer: usize, pressed: &mut [Option<KeyBinding>; NUM_KEYS], start: Instant) {
        if let Some((depths, unknown)) = parse_keys_report(report) {
            self.log_unknown(REPORT_KEYS, &unknown);
            self.analog = depths;
            self.apply_keys(layer, pressed, start);
        } else if let Some((held, unknown)) = parse_buttons_report(report) {
            self.log_unknown(REPORT_BUTTONS, &unknown);
            if held.hypershift != self.buttons.hypershift && crate::hypershift::trigger_edge_is_new(held.hypershift) {
                println!(
                    "[v2pro] Hypershift button {}",
                    if held.hypershift { "DOWN" } else { "UP" }
                );
                crate::hypershift::on_trigger_edge(held.hypershift);
            }
            let cycle_changed = (held.keymap_cycle, held.profile_cycle)
                != (self.buttons.keymap_cycle, self.buttons.profile_cycle);
            self.buttons = held;
            if cycle_changed {
                self.apply_keys(layer, pressed, start);
            }
        } else if report.first() != Some(&REPORT_NOTICE) {
            self.log_unknown(report.first().copied().unwrap_or(0), &[0]);
        }
    }

    fn apply_keys(&self, layer: usize, pressed: &mut [Option<KeyBinding>; NUM_KEYS], start: Instant) {
        let mut depths = [0u8; NUM_KEYS];
        depths[..ANALOG_KEYS].copy_from_slice(&self.analog);
        // The two cycle buttons are digital: full depth while held.
        depths[KEYMAP_CYCLE_KEY] = if self.buttons.keymap_cycle { 255 } else { 0 };
        depths[PROFILE_CYCLE_KEY] = if self.buttons.profile_cycle { 255 } else { 0 };
        crate::process_key_depths(&depths, layer, pressed, start);
    }

    fn poll_stick(&mut self) {
        let Some(gamepad) = &self.gamepad else { return };
        let mut latest = None;
        for _ in 0..64 {
            match gamepad.read(&mut self.buf) {
                Ok(n) if n > 0 => latest = thumbstick::parse_gamepad_report(&self.buf[..n]).or(latest),
                _ => break,
            }
        }
        if let Some(reading) = latest {
            let sends = self.stick.update(reading, &crate::cfg().thumbstick, self.keypad_rotated);
            send_stick(&sends);
        }
    }

    /// Lets go of any key the thumbstick holds (config reload, shutdown).
    pub fn release_stick_keys(&mut self) {
        let sends = self.stick.release_all();
        send_stick(&sends);
    }

    /// Brings the keypad's own thumbstick settings in line with
    /// [thumbstick] stick/orientation and remembers its orientation for
    /// keys mode (startup and every config reload).
    pub fn sync_stick_settings(&mut self, ctrl: &HidDevice, txn: u8) {
        let settings = thumbstick::sync_keypad_settings(ctrl, txn, &crate::cfg().thumbstick);
        self.keypad_rotated = settings.is_some_and(|s| s.rotated);
    }

    fn log_unknown(&mut self, report: u8, codes: &[u8]) {
        for &code in codes {
            if self.logged_unknown.insert((report, code)) {
                println!(
                    "[v2pro] unrecognized data from the keypad (report 0x{report:02X}, code/index 0x{code:02X}) — \
                     ignored (logged once)"
                );
            }
        }
    }
}

fn send_stick(sends: &[thumbstick::StickSend]) {
    for &(vk, key_up, control) in sends {
        crate::send_key(vk, key_up);
        println!(
            "[v2pro] thumbstick {control} {} -> {}",
            if key_up { "UP  " } else { "DOWN" },
            crate::vkname::vk_to_name(vk)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_index_table_covers_27_distinct_keys() {
        let mut sorted = KEY_INDEX.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ANALOG_KEYS);
        assert!(!KEY_INDEX.contains(&0)); // 0 terminates a report
        assert_eq!(key_for_index(1), Some(0));
        assert_eq!(key_for_index(61), Some(26));
        assert_eq!(key_for_index(45), None);
        assert!(KEYMAP_CYCLE_KEY >= ANALOG_KEYS && PROFILE_CYCLE_KEY < NUM_KEYS);
    }

    #[test]
    fn keys_reports_from_the_probe_decode() {
        // Key 01 alone, depth 0x07F9.
        let (d, unknown) = parse_keys_report(&[0x0B, 0x01, 0x07, 0xF9, 0, 0, 0]).unwrap();
        assert_eq!(d[0], 0x07);
        assert!(d[1..].iter().all(|&x| x == 0) && unknown.is_empty());
        // Keys 01 (bottomed out) and 05 at once, as in the chord step.
        let (d, _) = parse_keys_report(&[0x0B, 0x01, 0xFF, 0xFF, 0x05, 0xC7, 0xF2, 0x00, 0x00, 0x00]).unwrap();
        assert_eq!((d[0], d[4]), (0xFF, 0xC7));
        // Order inside a report doesn't matter.
        let (d, _) = parse_keys_report(&[0x0B, 0x05, 0x5D, 0x2B, 0x01, 0x07, 0xF9]).unwrap();
        assert_eq!((d[0], d[4]), (0x07, 0x5D));
        // Key 27 (index 61), key 24 (index 58).
        let (d, _) = parse_keys_report(&[0x0B, 0x3D, 0x80, 0x00, 0x3A, 0x10, 0x00, 0x00]).unwrap();
        assert_eq!((d[26], d[23]), (0x80, 0x10));
        // Nothing pressed.
        assert_eq!(parse_keys_report(&[0x0B, 0, 0, 0]).unwrap().0, [0; ANALOG_KEYS]);
        // An unknown index is skipped and reported.
        let (d, unknown) = parse_keys_report(&[0x0B, 0x2D, 0x50, 0x00, 0x01, 0x20, 0x00]).unwrap();
        assert_eq!((d[0], unknown), (0x20, vec![0x2D]));
        // Other reports aren't keys reports.
        assert!(parse_keys_report(&[0x04, 0x01]).is_none());
        assert!(parse_keys_report(&[]).is_none());
    }

    #[test]
    fn button_reports_from_the_probe_decode() {
        let none = ThumbButtons::default();
        assert_eq!(parse_buttons_report(&[0x04, 0x00, 0x00]), Some((none, vec![])));
        let (b, _) = parse_buttons_report(&[0x04, 0x01, 0x00]).unwrap();
        assert!(b.hypershift && !b.keymap_cycle && !b.profile_cycle);
        let (b, _) = parse_buttons_report(&[0x04, 0x67, 0x00]).unwrap();
        assert!(b.keymap_cycle && !b.hypershift);
        let (b, _) = parse_buttons_report(&[0x04, 0x68, 0x00]).unwrap();
        assert!(b.profile_cycle);
        // Several at once (assumed to be listed like the keys), unknown codes reported.
        let (b, unknown) = parse_buttons_report(&[0x04, 0x01, 0x68, 0x42, 0x00]).unwrap();
        assert!(b.hypershift && b.profile_cycle && !b.keymap_cycle);
        assert_eq!(unknown, vec![0x42]);
        assert!(parse_buttons_report(&[0x05, 0x5E, 0x02]).is_none());
    }
}
