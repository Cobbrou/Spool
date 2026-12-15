//! Gamepad button combinations (UX-05).
//!
//! Pure-Rust representation and parser for XInput button combos such as
//! `"LB+RB+Back"` or `"LS+RS"`. Lives in `spool-core` so configuration
//! validation works on every platform while the XInput polling loop lives in
//! `spool-platform`.

use std::fmt;
use std::str::FromStr;

use thiserror::Error;

/// Canonical button bits. Bits `0..=15` match XInput's `XINPUT_GAMEPAD_*`
/// `wButtons` flags directly; bits `16..=17` represent the analog triggers
/// pressed past half travel.
pub const DPAD_UP: u32 = 0x0001;
pub const DPAD_DOWN: u32 = 0x0002;
pub const DPAD_LEFT: u32 = 0x0004;
pub const DPAD_RIGHT: u32 = 0x0008;
pub const START: u32 = 0x0010;
pub const BACK: u32 = 0x0020;
pub const LEFT_THUMB: u32 = 0x0040;
pub const RIGHT_THUMB: u32 = 0x0080;
pub const LEFT_SHOULDER: u32 = 0x0100;
pub const RIGHT_SHOULDER: u32 = 0x0200;
pub const BUTTON_A: u32 = 0x1000;
pub const BUTTON_B: u32 = 0x2000;
pub const BUTTON_X: u32 = 0x4000;
pub const BUTTON_Y: u32 = 0x8000;
pub const LEFT_TRIGGER: u32 = 1 << 16;
pub const RIGHT_TRIGGER: u32 = 1 << 17;

/// Canonical display order and label for every supported button.
const CANONICAL_BUTTONS: &[(u32, &str)] = &[
    (LEFT_TRIGGER, "LT"),
    (RIGHT_TRIGGER, "RT"),
    (LEFT_SHOULDER, "LB"),
    (RIGHT_SHOULDER, "RB"),
    (LEFT_THUMB, "LS"),
    (RIGHT_THUMB, "RS"),
    (BACK, "Back"),
    (START, "Start"),
    (DPAD_UP, "DPadUp"),
    (DPAD_DOWN, "DPadDown"),
    (DPAD_LEFT, "DPadLeft"),
    (DPAD_RIGHT, "DPadRight"),
    (BUTTON_A, "A"),
    (BUTTON_B, "B"),
    (BUTTON_X, "X"),
    (BUTTON_Y, "Y"),
];

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GamepadComboError {
    #[error("gamepad hotkey cannot be empty")]
    Empty,
    #[error("empty button name in \"{input}\"")]
    EmptyToken { input: String },
    #[error(
        "unknown gamepad button \"{token}\" (use LB, RB, LT, RT, LS, RS, Back, Start, DPadUp/Down/Left/Right, A, B, X, Y)"
    )]
    UnknownButton { token: String },
    #[error("duplicate gamepad button \"{token}\"")]
    DuplicateButton { token: String },
}

/// One or more gamepad buttons that must be held simultaneously to trigger an
/// action (UX-05).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GamepadCombo {
    mask: u32,
}

impl GamepadCombo {
    /// Constructs a combo from a raw button bitmask. Returns `None` if no known
    /// button bit is set.
    pub fn from_mask(mask: u32) -> Option<Self> {
        let valid_bits = CANONICAL_BUTTONS
            .iter()
            .fold(0u32, |acc, (bit, _)| acc | *bit);
        let mask = mask & valid_bits;
        if mask == 0 { None } else { Some(Self { mask }) }
    }

    /// Raw button bitmask (`DPAD_UP`, `LEFT_SHOULDER`, `LEFT_TRIGGER`, …).
    pub const fn mask(self) -> u32 {
        self.mask
    }

    /// Returns `true` when every button in this combo is currently pressed.
    pub const fn matches(self, pressed_mask: u32) -> bool {
        (pressed_mask & self.mask) == self.mask
    }

    /// Number of buttons in this combination.
    pub const fn button_count(self) -> u32 {
        self.mask.count_ones()
    }
}

fn parse_button(token: &str) -> Option<u32> {
    match token.to_ascii_lowercase().as_str() {
        "dpadup" | "dpad_up" | "dup" | "up" => Some(DPAD_UP),
        "dpaddown" | "dpad_down" | "ddown" | "down" => Some(DPAD_DOWN),
        "dpadleft" | "dpad_left" | "dleft" | "left" => Some(DPAD_LEFT),
        "dpadright" | "dpad_right" | "dright" | "right" => Some(DPAD_RIGHT),
        "start" | "menu" | "options" => Some(START),
        "back" | "view" | "select" | "share" => Some(BACK),
        "ls" | "l3" | "leftstick" | "left_stick" | "leftthumb" | "left_thumb" => Some(LEFT_THUMB),
        "rs" | "r3" | "rightstick" | "right_stick" | "rightthumb" | "right_thumb" => {
            Some(RIGHT_THUMB)
        }
        "lb" | "l1" | "leftbumper" | "left_bumper" | "leftshoulder" | "left_shoulder" => {
            Some(LEFT_SHOULDER)
        }
        "rb" | "r1" | "rightbumper" | "right_bumper" | "rightshoulder" | "right_shoulder" => {
            Some(RIGHT_SHOULDER)
        }
        "lt" | "l2" | "lefttrigger" | "left_trigger" => Some(LEFT_TRIGGER),
        "rt" | "r2" | "righttrigger" | "right_trigger" => Some(RIGHT_TRIGGER),
        "a" | "cross" => Some(BUTTON_A),
        "b" | "circle" => Some(BUTTON_B),
        "x" | "square" => Some(BUTTON_X),
        "y" | "triangle" => Some(BUTTON_Y),
        _ => None,
    }
}

impl FromStr for GamepadCombo {
    type Err = GamepadComboError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(GamepadComboError::Empty);
        }
        let mut mask = 0u32;
        for raw in trimmed.split('+') {
            let token = raw.trim();
            if token.is_empty() {
                return Err(GamepadComboError::EmptyToken {
                    input: trimmed.to_owned(),
                });
            }
            let bit = parse_button(token).ok_or_else(|| GamepadComboError::UnknownButton {
                token: token.to_owned(),
            })?;
            if (mask & bit) != 0 {
                return Err(GamepadComboError::DuplicateButton {
                    token: token.to_owned(),
                });
            }
            mask |= bit;
        }
        Ok(Self { mask })
    }
}

impl fmt::Display for GamepadCombo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for &(bit, name) in CANONICAL_BUTTONS {
            if (self.mask & bit) != 0 {
                if !first {
                    f.write_str("+")?;
                }
                f.write_str(name)?;
                first = false;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_combos_canonically() {
        let combo: GamepadCombo = "back + rb + lb".parse().unwrap();
        assert_eq!(combo.mask(), LEFT_SHOULDER | RIGHT_SHOULDER | BACK);
        assert_eq!(combo.to_string(), "LB+RB+Back");
        assert_eq!(combo.button_count(), 3);
    }

    #[test]
    fn accepts_playstation_and_xbox_aliases() {
        let combo: GamepadCombo = "L1+R2+L3+Share+Cross".parse().unwrap();
        assert_eq!(combo.to_string(), "RT+LB+LS+Back+A");
    }

    #[test]
    fn matches_superset_of_pressed_buttons() {
        let combo: GamepadCombo = "LB+RB+Back".parse().unwrap();
        assert!(!combo.matches(LEFT_SHOULDER | RIGHT_SHOULDER));
        assert!(combo.matches(LEFT_SHOULDER | RIGHT_SHOULDER | BACK));
        assert!(combo.matches(LEFT_SHOULDER | RIGHT_SHOULDER | BACK | BUTTON_A));
    }

    #[test]
    fn rejects_empty_unknown_and_duplicate_buttons() {
        assert!(matches!(
            "".parse::<GamepadCombo>(),
            Err(GamepadComboError::Empty)
        ));
        assert!(matches!(
            "LB+".parse::<GamepadCombo>(),
            Err(GamepadComboError::EmptyToken { .. })
        ));
        assert!(matches!(
            "LB+Turbo".parse::<GamepadCombo>(),
            Err(GamepadComboError::UnknownButton { .. })
        ));
        assert!(matches!(
            "LB+L1".parse::<GamepadCombo>(),
            Err(GamepadComboError::DuplicateButton { .. })
        ));
    }

    #[test]
    fn from_mask_filters_unknown_bits() {
        assert_eq!(GamepadCombo::from_mask(0), None);
        assert_eq!(GamepadCombo::from_mask(1 << 30), None);
        let combo = GamepadCombo::from_mask(LEFT_SHOULDER | RIGHT_THUMB | (1 << 30)).unwrap();
        assert_eq!(combo.to_string(), "LB+RS");
    }
}
