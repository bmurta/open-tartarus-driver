// Interactive-save path: the `configui` web page's GET/POST /api/config
// shape. Unlike load.rs's fail-open-per-field semantics, every field here is
// required and the first invalid name aborts the whole save with a specific
// error message — see the module doc comment in config/mod.rs.

use super::{
    build_effect, DriverConfig, StickMode, StickOrientation, StickSide, MAX_TARGET_FIELD_LEN, MAX_TARGET_WINDOWS,
    THUMBSTICK_DEADZONE_RANGE, THUMBSTICK_ROTATIONS,
};
use crate::lighting::{Effect, LightingConfig, ProfileLedColor, WaveDirection};
use crate::vkname::{binding_from_name, binding_to_name, vk_from_name, vk_to_name};
use crate::NUM_KEYS;
use serde::{Deserialize, Serialize};

// A main-key entry as config.toml stores it: the canonical spelling
// ("ctrl + 1" -> "CTRL+1") when it parses, else unchanged. Only called on
// already-validated payloads, so the fallback never actually triggers.
fn canonical_binding_name(name: &str) -> String {
    binding_from_name(name).map_or_else(|| name.to_string(), binding_to_name)
}

// One [[targeting.windows]] entry as the configui page edits it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TargetWindowPayload {
    pub process: String,
    pub title_contains: String,
}

#[derive(Serialize, Deserialize)]
pub struct ConfigPayload {
    // Exactly NUM_KEYS entries each, key01..key20 in order. Each is a key
    // name or a combo ("CTRL+1" — see vkname::binding_from_name).
    pub keys_default: Vec<String>,
    pub keys_layer1: Vec<String>,
    pub keys_layer2: Vec<String>,
    pub hypershift_mode: String,          // "layer_switch" | "modifier_key"
    pub hypershift_switch_style: String,  // "momentary" | "toggle"
    pub hypershift_layer_count: u8,       // 2 | 3
    pub hypershift_modifier_key: String,
    pub dpad_left: String,
    pub dpad_up: String,
    pub dpad_right: String,
    pub dpad_down: String,
    pub wheel_up: String,
    pub wheel_down: String,
    pub middle_click: String,
    pub thumbstick_mode: String,        // "analog" | "keys" (Tartarus V2 Pro)
    pub thumbstick_stick: String,       // "keypad" | "left" | "right"
    pub thumbstick_orientation: String, // "keypad" | "default" | "rotated"
    pub thumbstick_up: String,
    pub thumbstick_down: String,
    pub thumbstick_left: String,
    pub thumbstick_right: String,
    pub thumbstick_click: String,
    pub thumbstick_deadzone: u8, // percent, THUMBSTICK_DEADZONE_RANGE
    pub thumbstick_rotate: u16,  // 0 | 90 | 180 | 270
    pub t_on: u8,
    pub t_off: u8,
    // Per-key overrides, exactly NUM_KEYS entries each, key01..key20 in
    // order. Both None = "use the global t_on/t_off for this key"; both
    // Some = an override; exactly one Some is rejected by validate() as an
    // incomplete pair.
    pub per_key_t_on: Vec<Option<u8>>,
    pub per_key_t_off: Vec<Option<u8>>,
    pub lighting_effect: String, // "none" | "off" | "static" | "breathing" | "spectrum" | "wave" | "reactive"
    pub lighting_color: String,  // "RRGGBB" hex, relevant for static/breathing/reactive
    pub lighting_brightness: u8,
    pub lighting_wave_direction: String, // "left" | "right", relevant for wave
    pub lighting_reactive_speed: u8,     // 1-4, relevant for reactive
    pub layer_indicator_enabled: bool,
    pub layer_indicator_color: String, // "red" | "green" | "blue"
    pub targeting_enabled: bool,
    pub targeting_broadcast: bool,
    pub targeting_windows: Vec<TargetWindowPayload>,
    pub language: String,              // "en" | "ja" — configui's own display language
}

// Decomposes an Option<LightingConfig> into the flat string/number fields
// ConfigPayload needs. Fields irrelevant to the current effect (e.g. color
// when the effect is "spectrum") are filled with harmless placeholders
// purely so the web page has *something* to prefill those inputs with.
fn lighting_to_payload_fields(lighting: &Option<LightingConfig>) -> (String, String, u8, String, u8) {
    const PLACEHOLDER_COLOR: &str = "FFFFFF";
    const PLACEHOLDER_DIRECTION: &str = "left";
    const PLACEHOLDER_SPEED: u8 = 2;
    let brightness = lighting.as_ref().and_then(|l| l.brightness).unwrap_or(255);
    let Some(l) = lighting else {
        return ("none".to_string(), PLACEHOLDER_COLOR.to_string(), brightness, PLACEHOLDER_DIRECTION.to_string(), PLACEHOLDER_SPEED);
    };
    match &l.effect {
        Effect::Off => ("off".to_string(), PLACEHOLDER_COLOR.to_string(), brightness, PLACEHOLDER_DIRECTION.to_string(), PLACEHOLDER_SPEED),
        Effect::Static(c) => ("static".to_string(), crate::lighting::color_to_hex(c), brightness, PLACEHOLDER_DIRECTION.to_string(), PLACEHOLDER_SPEED),
        Effect::Breathing(c) => ("breathing".to_string(), crate::lighting::color_to_hex(c), brightness, PLACEHOLDER_DIRECTION.to_string(), PLACEHOLDER_SPEED),
        Effect::Spectrum => ("spectrum".to_string(), PLACEHOLDER_COLOR.to_string(), brightness, PLACEHOLDER_DIRECTION.to_string(), PLACEHOLDER_SPEED),
        Effect::Wave(dir) => {
            let dir_str = match dir { WaveDirection::Left => "left", WaveDirection::Right => "right" };
            ("wave".to_string(), PLACEHOLDER_COLOR.to_string(), brightness, dir_str.to_string(), PLACEHOLDER_SPEED)
        }
        Effect::Reactive { speed, color } => ("reactive".to_string(), crate::lighting::color_to_hex(color), brightness, PLACEHOLDER_DIRECTION.to_string(), *speed),
    }
}

impl ConfigPayload {
    pub fn from_driver_config(cfg: &DriverConfig) -> Self {
        let (lighting_effect, lighting_color, lighting_brightness, lighting_wave_direction, lighting_reactive_speed) =
            lighting_to_payload_fields(&cfg.lighting);
        ConfigPayload {
            keys_default: cfg.analog.layers[0].iter().map(|b| binding_to_name(*b)).collect(),
            keys_layer1: cfg.analog.layers[1].iter().map(|b| binding_to_name(*b)).collect(),
            keys_layer2: cfg.analog.layers[2].iter().map(|b| binding_to_name(*b)).collect(),
            hypershift_mode: cfg.hypershift.mode.as_str().to_string(),
            hypershift_switch_style: cfg.hypershift.switch_style.as_str().to_string(),
            hypershift_layer_count: cfg.hypershift.layer_count,
            hypershift_modifier_key: vk_to_name(cfg.hypershift.modifier_key),
            dpad_left: vk_to_name(cfg.dpad.left),
            dpad_up: vk_to_name(cfg.dpad.up),
            dpad_right: vk_to_name(cfg.dpad.right),
            dpad_down: vk_to_name(cfg.dpad.down),
            wheel_up: vk_to_name(cfg.dpad.wheel_up),
            wheel_down: vk_to_name(cfg.dpad.wheel_down),
            middle_click: vk_to_name(cfg.dpad.middle_click),
            thumbstick_mode: cfg.thumbstick.mode.as_str().to_string(),
            thumbstick_stick: cfg.thumbstick.stick.as_str().to_string(),
            thumbstick_orientation: cfg.thumbstick.orientation.as_str().to_string(),
            thumbstick_up: vk_to_name(cfg.thumbstick.up),
            thumbstick_down: vk_to_name(cfg.thumbstick.down),
            thumbstick_left: vk_to_name(cfg.thumbstick.left),
            thumbstick_right: vk_to_name(cfg.thumbstick.right),
            thumbstick_click: vk_to_name(cfg.thumbstick.click),
            thumbstick_deadzone: cfg.thumbstick.deadzone,
            thumbstick_rotate: cfg.thumbstick.rotate,
            t_on: cfg.actuation.t_on,
            t_off: cfg.actuation.t_off,
            per_key_t_on: cfg.actuation.per_key.iter().map(|p| p.map(|(on, _)| on)).collect(),
            per_key_t_off: cfg.actuation.per_key.iter().map(|p| p.map(|(_, off)| off)).collect(),
            lighting_effect,
            lighting_color,
            lighting_brightness,
            lighting_wave_direction,
            lighting_reactive_speed,
            layer_indicator_enabled: cfg.layer_indicator.is_some(),
            layer_indicator_color: cfg
                .layer_indicator
                .as_ref()
                .map(|l| l.color.name().to_string())
                .unwrap_or_else(|| "green".to_string()),
            targeting_enabled: cfg.targeting.enabled,
            targeting_broadcast: cfg.targeting.broadcast,
            targeting_windows: cfg
                .targeting
                .windows
                .iter()
                .map(|w| TargetWindowPayload { process: w.process.clone(), title_contains: w.title_contains.clone() })
                .collect(),
            language: cfg.configui.language.clone(),
        }
    }

    /// Validates every name, failing loud on the FIRST bad one (unlike
    /// load()'s fail-open-per-field: this backs an interactive save the user
    /// is watching in the browser, so surfacing the mistake immediately
    /// beats silently keeping an old value). Pure — no disk I/O — so it's
    /// safe to call from tests.
    pub fn validate(&self) -> Result<(), String> {
        if self.keys_default.len() != NUM_KEYS {
            return Err(format!("keys_default must have exactly {NUM_KEYS} entries"));
        }
        if self.keys_layer1.len() != NUM_KEYS {
            return Err(format!("keys_layer1 must have exactly {NUM_KEYS} entries"));
        }
        if self.keys_layer2.len() != NUM_KEYS {
            return Err(format!("keys_layer2 must have exactly {NUM_KEYS} entries"));
        }

        let check = |label: String, name: &str| -> Result<(), String> {
            if vk_from_name(name).is_some() {
                Ok(())
            } else {
                Err(format!("{label}: \"{name}\" is not a recognized key name"))
            }
        };
        // The 20 main keys also accept combos ("CTRL+1"); everything else
        // below is a single key.
        for (section, names) in [
            ("keys.default", &self.keys_default),
            ("keys.layer1", &self.keys_layer1),
            ("keys.layer2", &self.keys_layer2),
        ] {
            for (i, name) in names.iter().enumerate() {
                if binding_from_name(name).is_none() {
                    return Err(format!(
                        "{section}.key{:02}: \"{name}\" is not a recognized key name or combo (like \"CTRL+1\")",
                        i + 1
                    ));
                }
            }
        }
        if self.hypershift_mode != "layer_switch" && self.hypershift_mode != "modifier_key" {
            return Err(format!(
                "hypershift.mode: \"{}\" must be \"layer_switch\" or \"modifier_key\"",
                self.hypershift_mode
            ));
        }
        if self.hypershift_switch_style != "momentary" && self.hypershift_switch_style != "toggle" {
            return Err(format!(
                "hypershift.switch_style: \"{}\" must be \"momentary\" or \"toggle\"",
                self.hypershift_switch_style
            ));
        }
        if self.hypershift_layer_count != 2 && self.hypershift_layer_count != 3 {
            return Err(format!(
                "hypershift.layer_count: {} must be 2 or 3",
                self.hypershift_layer_count
            ));
        }
        check("hypershift.modifier_key".into(), &self.hypershift_modifier_key)?;
        for (label, name) in [
            ("dpad.left", &self.dpad_left),
            ("dpad.up", &self.dpad_up),
            ("dpad.right", &self.dpad_right),
            ("dpad.down", &self.dpad_down),
            ("wheel.up", &self.wheel_up),
            ("wheel.down", &self.wheel_down),
            ("middle_click.key", &self.middle_click),
            ("thumbstick.up", &self.thumbstick_up),
            ("thumbstick.down", &self.thumbstick_down),
            ("thumbstick.left", &self.thumbstick_left),
            ("thumbstick.right", &self.thumbstick_right),
            ("thumbstick.click", &self.thumbstick_click),
        ] {
            check(label.into(), name)?;
        }
        if StickMode::from_str(&self.thumbstick_mode).is_none() {
            return Err(format!(
                "thumbstick.mode: \"{}\" must be \"analog\" or \"keys\"",
                self.thumbstick_mode
            ));
        }
        if StickSide::from_str(&self.thumbstick_stick).is_none() {
            return Err(format!(
                "thumbstick.stick: \"{}\" must be \"keypad\", \"left\" or \"right\"",
                self.thumbstick_stick
            ));
        }
        if StickOrientation::from_str(&self.thumbstick_orientation).is_none() {
            return Err(format!(
                "thumbstick.orientation: \"{}\" must be \"keypad\", \"default\" or \"rotated\"",
                self.thumbstick_orientation
            ));
        }
        if !THUMBSTICK_DEADZONE_RANGE.contains(&self.thumbstick_deadzone) {
            return Err(format!(
                "thumbstick.deadzone: {} must be between {} and {}",
                self.thumbstick_deadzone,
                THUMBSTICK_DEADZONE_RANGE.start(),
                THUMBSTICK_DEADZONE_RANGE.end()
            ));
        }
        if !THUMBSTICK_ROTATIONS.contains(&self.thumbstick_rotate) {
            return Err(format!("thumbstick.rotate: {} must be 0, 90, 180 or 270", self.thumbstick_rotate));
        }
        if self.t_off >= self.t_on {
            return Err(format!(
                "actuation.t_off ({}) must be less than actuation.t_on ({})",
                self.t_off, self.t_on
            ));
        }
        if self.per_key_t_on.len() != NUM_KEYS || self.per_key_t_off.len() != NUM_KEYS {
            return Err(format!("per_key_t_on/per_key_t_off must each have exactly {NUM_KEYS} entries"));
        }
        for i in 0..NUM_KEYS {
            let label = format!("actuation.per_key.key{:02}", i + 1);
            match (self.per_key_t_on[i], self.per_key_t_off[i]) {
                (None, None) => {}
                (Some(on), Some(off)) if off < on => {}
                (Some(on), Some(off)) => {
                    return Err(format!("{label}: t_off ({off}) must be less than t_on ({on})"));
                }
                _ => return Err(format!("{label}: set both t_on and t_off, or leave both empty")),
            }
        }
        if self.lighting_effect != "none" {
            build_effect(
                &self.lighting_effect,
                &self.lighting_color,
                &self.lighting_wave_direction,
                self.lighting_reactive_speed,
            )
            .map_err(|e| format!("lighting: {e}"))?;
        }
        if self.layer_indicator_enabled && ProfileLedColor::from_name(&self.layer_indicator_color).is_none() {
            return Err(format!(
                "layer_indicator.color: \"{}\" is not a recognized color (must be red, green or blue)",
                self.layer_indicator_color
            ));
        }
        if self.targeting_windows.len() > MAX_TARGET_WINDOWS {
            return Err(format!("targeting: at most {MAX_TARGET_WINDOWS} windows can be listed"));
        }
        for (i, w) in self.targeting_windows.iter().enumerate() {
            let label = format!("targeting.windows entry {}", i + 1);
            if w.process.trim().is_empty() && w.title_contains.trim().is_empty() {
                return Err(format!("{label}: fill in the program name, the title text, or both"));
            }
            for (field, value) in [("program", &w.process), ("title", &w.title_contains)] {
                if value.len() > MAX_TARGET_FIELD_LEN {
                    return Err(format!("{label}: the {field} is longer than {MAX_TARGET_FIELD_LEN} characters"));
                }
                if value.chars().any(char::is_control) {
                    return Err(format!("{label}: the {field} contains a line break or control character"));
                }
            }
        }
        if self.language != "en" && self.language != "ja" {
            return Err(format!(
                "configui.language: \"{}\" must be \"en\" or \"ja\"",
                self.language
            ));
        }
        Ok(())
    }

    /// validate()s, then overwrites config.toml wholesale on success.
    pub fn validate_and_save(&self) -> Result<(), String> {
        self.validate()?;
        std::fs::write(crate::config_path(), self.to_toml_string())
            .map_err(|e| format!("failed to write config.toml: {e}"))
    }

    fn to_toml_string(&self) -> String {
        use std::fmt::Write as _;
        let mut s = String::from("# tartarus_driver key remap config — generated by `configui`\n");
        for (section, names) in [
            ("keys.default", &self.keys_default),
            ("keys.layer1", &self.keys_layer1),
            ("keys.layer2", &self.keys_layer2),
        ] {
            write!(s, "\n[{section}]\n").unwrap();
            for (i, name) in names.iter().enumerate() {
                writeln!(s, "key{:02} = \"{}\"", i + 1, canonical_binding_name(name)).unwrap();
            }
        }
        write!(
            s,
            "\n[hypershift]\nmode = \"{}\"\nswitch_style = \"{}\"\nlayer_count = {}\nmodifier_key = \"{}\"\n",
            self.hypershift_mode, self.hypershift_switch_style, self.hypershift_layer_count, self.hypershift_modifier_key
        )
        .unwrap();
        write!(
            s,
            "\n[dpad]\nleft = \"{}\"\nup = \"{}\"\nright = \"{}\"\ndown = \"{}\"\n",
            self.dpad_left, self.dpad_up, self.dpad_right, self.dpad_down
        )
        .unwrap();
        write!(s, "\n[wheel]\nup = \"{}\"\ndown = \"{}\"\n", self.wheel_up, self.wheel_down).unwrap();
        write!(s, "\n[middle_click]\nkey = \"{}\"\n", self.middle_click).unwrap();
        write!(
            s,
            "\n[thumbstick]\nmode = \"{}\"\nstick = \"{}\"\norientation = \"{}\"\nup = \"{}\"\ndown = \"{}\"\n\
             left = \"{}\"\nright = \"{}\"\nclick = \"{}\"\ndeadzone = {}\nrotate = {}\n",
            self.thumbstick_mode,
            self.thumbstick_stick,
            self.thumbstick_orientation,
            self.thumbstick_up,
            self.thumbstick_down,
            self.thumbstick_left,
            self.thumbstick_right,
            self.thumbstick_click,
            self.thumbstick_deadzone,
            self.thumbstick_rotate
        )
        .unwrap();
        write!(s, "\n[actuation]\nt_on = {}\nt_off = {}\n", self.t_on, self.t_off).unwrap();
        let overrides: Vec<(usize, u8, u8)> = (0..NUM_KEYS)
            .filter_map(|i| match (self.per_key_t_on[i], self.per_key_t_off[i]) {
                (Some(on), Some(off)) => Some((i, on, off)),
                _ => None,
            })
            .collect();
        if !overrides.is_empty() {
            s.push_str("\n[actuation.per_key]\n");
            for (i, on, off) in overrides {
                writeln!(s, "key{:02} = {{ t_on = {on}, t_off = {off} }}", i + 1).unwrap();
            }
        }
        write!(
            s,
            "\n[lighting]\neffect = \"{}\"\ncolor = \"{}\"\nbrightness = {}\nwave_direction = \"{}\"\nreactive_speed = {}\n",
            self.lighting_effect, self.lighting_color, self.lighting_brightness, self.lighting_wave_direction, self.lighting_reactive_speed
        )
        .unwrap();
        write!(
            s,
            "\n[layer_indicator]\nenabled = {}\ncolor = \"{}\"\n",
            self.layer_indicator_enabled, self.layer_indicator_color
        )
        .unwrap();
        write!(
            s,
            "\n[targeting]\nenabled = {}\nbroadcast = {}\n",
            self.targeting_enabled, self.targeting_broadcast
        )
        .unwrap();
        for w in &self.targeting_windows {
            // User-typed text (a window title can contain quotes or
            // backslashes), so it goes through toml's own string quoting
            // rather than being pasted between quotes like the key names.
            write!(
                s,
                "\n[[targeting.windows]]\nprocess = {}\ntitle_contains = {}\n",
                toml::Value::String(w.process.trim().to_string()),
                toml::Value::String(w.title_contains.trim().to_string())
            )
            .unwrap();
        }
        write!(s, "\n[configui]\nlanguage = \"{}\"\n", self.language).unwrap();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hypershift_defaults_and_payload_round_trip() {
        let cfg = DriverConfig::defaults();
        assert!(matches!(cfg.hypershift.mode, crate::config::HypershiftMode::LayerSwitch));
        assert!(matches!(cfg.hypershift.switch_style, crate::config::SwitchStyle::Momentary));
        assert_eq!(cfg.hypershift.layer_count, 2);
        assert_eq!(cfg.hypershift.modifier_key, windows::Win32::UI::Input::KeyboardAndMouse::VK_LMENU);
        let payload = ConfigPayload::from_driver_config(&cfg);
        assert_eq!(payload.hypershift_mode, "layer_switch");
        assert_eq!(payload.hypershift_switch_style, "momentary");
        assert_eq!(payload.hypershift_layer_count, 2);
        assert_eq!(payload.hypershift_modifier_key, "LALT");
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn payload_rejects_bad_hypershift_fields() {
        let cfg = DriverConfig::defaults();
        let mut payload = ConfigPayload::from_driver_config(&cfg);

        payload.hypershift_mode = "bogus".to_string();
        assert!(payload.validate().is_err());
        payload.hypershift_mode = "modifier_key".to_string();
        assert!(payload.validate().is_ok());

        payload.hypershift_switch_style = "bogus".to_string();
        assert!(payload.validate().is_err());
        payload.hypershift_switch_style = "toggle".to_string();
        assert!(payload.validate().is_ok());

        payload.hypershift_layer_count = 4;
        assert!(payload.validate().is_err());
        payload.hypershift_layer_count = 3;
        assert!(payload.validate().is_ok());

        payload.hypershift_modifier_key = "NOT_A_KEY".to_string();
        assert!(payload.validate().is_err());
        payload.hypershift_modifier_key = "RALT".to_string();
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn keys_layer2_round_trips_and_is_validated() {
        let cfg = DriverConfig::defaults();
        assert_eq!(cfg.analog.layers[2], crate::LAYER2_TEST_KEYMAP.map(crate::combo::KeyBinding::plain));
        let mut payload = ConfigPayload::from_driver_config(&cfg);
        assert_eq!(payload.keys_layer2.len(), NUM_KEYS);

        payload.keys_layer2[0] = "NOT_A_KEY".to_string();
        let err = payload.validate().unwrap_err();
        assert!(err.contains("keys.layer2.key01"));

        payload.keys_layer2 = payload.keys_layer2.iter().map(|_| "Z".to_string()).collect();
        let toml_text = payload.to_toml_string();
        assert!(toml_text.contains("[keys.layer2]"));
        assert!(toml_text.contains("key01 = \"Z\""));
    }

    #[test]
    fn key_combos_validate_and_round_trip_through_toml() {
        let mut payload = ConfigPayload::from_driver_config(&DriverConfig::defaults());
        payload.keys_default[1] = "CTRL+1".to_string();
        payload.keys_default[2] = "alt + 1".to_string();
        payload.keys_layer1[0] = "Ctrl+Shift+Alt+F5".to_string();
        assert!(payload.validate().is_ok());

        let toml_text = payload.to_toml_string();
        assert!(toml_text.contains("key02 = \"CTRL+1\""));
        assert!(toml_text.contains("key03 = \"ALT+1\"")); // saved in canonical form
        assert!(toml_text.contains("key01 = \"CTRL+SHIFT+ALT+F5\""));

        let path = std::env::temp_dir().join("tartarus_test_key_combos_round_trip.toml");
        std::fs::write(&path, &toml_text).unwrap();
        let cfg = super::super::load::try_reload_from_for_tests(&path).expect("generated TOML must parse");
        let _ = std::fs::remove_file(&path);
        let reloaded = ConfigPayload::from_driver_config(&cfg);
        assert_eq!(reloaded.keys_default[1], "CTRL+1");
        assert_eq!(reloaded.keys_default[2], "ALT+1");
        assert_eq!(reloaded.keys_layer1[0], "CTRL+SHIFT+ALT+F5");
        assert_eq!(reloaded.keys_default[0], "1");
    }

    #[test]
    fn bad_key_combos_and_combos_outside_the_main_keys_are_rejected() {
        let mut payload = ConfigPayload::from_driver_config(&DriverConfig::defaults());
        payload.keys_layer2[4] = "CTRL+CTRL+1".to_string();
        assert!(payload.validate().unwrap_err().contains("keys.layer2.key05"));
        payload.keys_layer2[4] = "SHIFT+5".to_string();
        assert!(payload.validate().is_ok());

        payload.dpad_left = "CTRL+1".to_string();
        assert!(payload.validate().unwrap_err().contains("dpad.left"));
        payload.dpad_left = "K".to_string();
        payload.hypershift_modifier_key = "CTRL+1".to_string();
        assert!(payload.validate().unwrap_err().contains("hypershift.modifier_key"));
    }

    #[test]
    fn thumbstick_round_trips_and_is_validated() {
        let mut payload = ConfigPayload::from_driver_config(&DriverConfig::defaults());
        assert_eq!(payload.thumbstick_mode, "analog");
        assert_eq!((payload.thumbstick_stick.as_str(), payload.thumbstick_orientation.as_str()), ("keypad", "keypad"));
        assert_eq!((payload.thumbstick_deadzone, payload.thumbstick_rotate), (40, 0));
        payload.thumbstick_mode = "keys".to_string();
        payload.thumbstick_stick = "left".to_string();
        payload.thumbstick_orientation = "rotated".to_string();
        payload.thumbstick_up = "UP".to_string();
        payload.thumbstick_rotate = 180;
        assert!(payload.validate().is_ok());

        let path = std::env::temp_dir().join("tartarus_test_thumbstick_round_trip.toml");
        std::fs::write(&path, payload.to_toml_string()).unwrap();
        let cfg = super::super::load::try_reload_from_for_tests(&path).expect("generated TOML must parse");
        let _ = std::fs::remove_file(&path);
        assert_eq!(cfg.thumbstick.mode, StickMode::Keys);
        assert_eq!(cfg.thumbstick.stick, StickSide::Left);
        assert_eq!(cfg.thumbstick.orientation, StickOrientation::Rotated);
        assert_eq!(cfg.thumbstick.rotate, 180);
        assert_eq!(vk_to_name(cfg.thumbstick.up), "UP");

        for (field, bad) in [("mode", 0), ("deadzone", 1), ("rotate", 2), ("key", 3), ("stick", 4), ("orientation", 5)] {
            let mut p = ConfigPayload::from_driver_config(&DriverConfig::defaults());
            match bad {
                0 => p.thumbstick_mode = "joystick".to_string(),
                1 => p.thumbstick_deadzone = 5,
                2 => p.thumbstick_rotate = 45,
                4 => p.thumbstick_stick = "middle".to_string(),
                5 => p.thumbstick_orientation = "sideways".to_string(),
                _ => p.thumbstick_click = "NOT_A_KEY".to_string(),
            }
            assert!(p.validate().unwrap_err().contains("thumbstick"), "{field}");
        }
    }

    #[test]
    fn payload_round_trips_through_defaults() {
        let cfg = DriverConfig::defaults();
        let payload = ConfigPayload::from_driver_config(&cfg);
        assert_eq!(payload.keys_default.len(), NUM_KEYS);
        assert_eq!(payload.keys_default[0], "1"); // TEST_KEYMAP key01 -> '1'
        assert_eq!(payload.dpad_left, "K");
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn invalid_name_is_rejected_with_a_specific_message() {
        let cfg = DriverConfig::defaults();
        let mut payload = ConfigPayload::from_driver_config(&cfg);
        payload.dpad_left = "NOT_A_KEY".to_string();
        let err = payload.validate().unwrap_err();
        assert!(err.contains("dpad.left"));
    }

    #[test]
    fn actuation_defaults_and_payload_round_trip() {
        let cfg = DriverConfig::defaults();
        assert_eq!(cfg.actuation.t_on, crate::T_ON);
        assert_eq!(cfg.actuation.t_off, crate::T_OFF);
        let payload = ConfigPayload::from_driver_config(&cfg);
        assert_eq!(payload.t_on, crate::T_ON);
        assert_eq!(payload.t_off, crate::T_OFF);
    }

    #[test]
    fn t_off_must_be_less_than_t_on() {
        let cfg = DriverConfig::defaults();
        let mut payload = ConfigPayload::from_driver_config(&cfg);
        payload.t_on = 50;
        payload.t_off = 50;
        let err = payload.validate().unwrap_err();
        assert!(err.contains("actuation"));

        payload.t_off = 49;
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn payload_per_key_pair_must_be_complete_or_absent() {
        let cfg = DriverConfig::defaults();
        let mut payload = ConfigPayload::from_driver_config(&cfg);
        payload.per_key_t_on[4] = Some(60);
        // t_off left None: an incomplete pair.
        let err = payload.validate().unwrap_err();
        assert!(err.contains("key05"));

        payload.per_key_t_off[4] = Some(30);
        assert!(payload.validate().is_ok());

        payload.per_key_t_off[4] = Some(90); // now off > on
        assert!(payload.validate().is_err());
    }

    #[test]
    fn to_toml_string_only_writes_overridden_keys() {
        let cfg = DriverConfig::defaults();
        let mut payload = ConfigPayload::from_driver_config(&cfg);
        payload.per_key_t_on[4] = Some(60);
        payload.per_key_t_off[4] = Some(30);
        let toml_text = payload.to_toml_string();
        assert!(toml_text.contains("[actuation.per_key]"));
        assert!(toml_text.contains("key05 = { t_on = 60, t_off = 30 }"));
        assert!(!toml_text.contains("key01 = { t_on"));
    }

    #[test]
    fn lighting_defaults_to_none_and_round_trips_as_the_none_sentinel() {
        let cfg = DriverConfig::defaults();
        assert!(cfg.lighting.is_none());
        let payload = ConfigPayload::from_driver_config(&cfg);
        assert_eq!(payload.lighting_effect, "none");
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn lighting_static_requires_a_valid_color() {
        let cfg = DriverConfig::defaults();
        let mut payload = ConfigPayload::from_driver_config(&cfg);
        payload.lighting_effect = "static".to_string();
        payload.lighting_color = "NOTHEX".to_string();
        let err = payload.validate().unwrap_err();
        assert!(err.contains("lighting"));

        payload.lighting_color = "FF6A00".to_string();
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn lighting_reactive_speed_must_be_in_range() {
        let cfg = DriverConfig::defaults();
        let mut payload = ConfigPayload::from_driver_config(&cfg);
        payload.lighting_effect = "reactive".to_string();
        payload.lighting_color = "00FF00".to_string();
        payload.lighting_reactive_speed = 9;
        assert!(payload.validate().is_err());
        payload.lighting_reactive_speed = 4;
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn layer_indicator_defaults_to_disabled_and_round_trips() {
        let cfg = DriverConfig::defaults();
        assert!(cfg.layer_indicator.is_none());
        let payload = ConfigPayload::from_driver_config(&cfg);
        assert!(!payload.layer_indicator_enabled);
        assert_eq!(payload.layer_indicator_color, "green");
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn payload_rejects_unknown_layer_indicator_color_only_when_enabled() {
        let cfg = DriverConfig::defaults();
        let mut payload = ConfigPayload::from_driver_config(&cfg);
        payload.layer_indicator_color = "purple".to_string();
        // Disabled: an invalid color is harmless (never sent), so this must
        // still validate cleanly.
        assert!(payload.validate().is_ok());

        payload.layer_indicator_enabled = true;
        assert!(payload.validate().is_err());

        payload.layer_indicator_color = "red".to_string();
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn configui_language_defaults_to_english_and_round_trips() {
        let cfg = DriverConfig::defaults();
        assert_eq!(cfg.configui.language, "en");
        let payload = ConfigPayload::from_driver_config(&cfg);
        assert_eq!(payload.language, "en");
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn targeting_round_trips_through_toml_including_awkward_titles() {
        let mut payload = ConfigPayload::from_driver_config(&DriverConfig::defaults());
        assert!(!payload.targeting_enabled);
        assert!(payload.targeting_windows.is_empty());
        payload.targeting_enabled = true;
        payload.targeting_broadcast = true;
        payload.targeting_windows = vec![
            TargetWindowPayload { process: "Wow.exe".into(), title_contains: String::new() },
            TargetWindowPayload { process: String::new(), title_contains: r#"My "Main" \ toon"#.into() },
        ];
        assert!(payload.validate().is_ok());

        let path = std::env::temp_dir().join("tartarus_test_targeting_round_trip.toml");
        std::fs::write(&path, payload.to_toml_string()).unwrap();
        let cfg = super::super::load::try_reload_from_for_tests(&path).expect("generated TOML must parse");
        let _ = std::fs::remove_file(&path);
        assert!(cfg.targeting.enabled);
        assert!(cfg.targeting.broadcast);
        assert_eq!(cfg.targeting.windows.len(), 2);
        assert_eq!(cfg.targeting.windows[0].process, "Wow.exe");
        assert_eq!(cfg.targeting.windows[1].title_contains, r#"My "Main" \ toon"#);
        assert_eq!(ConfigPayload::from_driver_config(&cfg).targeting_windows, payload.targeting_windows);
    }

    #[test]
    fn payload_rejects_bad_target_windows() {
        let mut payload = ConfigPayload::from_driver_config(&DriverConfig::defaults());
        payload.targeting_windows = vec![TargetWindowPayload { process: " ".into(), title_contains: String::new() }];
        assert!(payload.validate().unwrap_err().contains("entry 1"));
        payload.targeting_windows = vec![TargetWindowPayload { process: "a\nb".into(), title_contains: String::new() }];
        assert!(payload.validate().is_err());
        payload.targeting_windows =
            vec![TargetWindowPayload { process: "x".repeat(MAX_TARGET_FIELD_LEN + 1), title_contains: String::new() }];
        assert!(payload.validate().is_err());
        payload.targeting_windows =
            vec![TargetWindowPayload { process: "Wow.exe".into(), title_contains: String::new() }; MAX_TARGET_WINDOWS + 1];
        assert!(payload.validate().is_err());
        payload.targeting_windows.truncate(MAX_TARGET_WINDOWS);
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn payload_rejects_unrecognized_language() {
        let cfg = DriverConfig::defaults();
        let mut payload = ConfigPayload::from_driver_config(&cfg);
        payload.language = "fr".to_string();
        assert!(payload.validate().is_err());

        payload.language = "ja".to_string();
        assert!(payload.validate().is_ok());
    }
}
