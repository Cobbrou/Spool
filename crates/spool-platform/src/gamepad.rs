//! XInput gamepad hotkey listener (UX-05).
//!
//! Polls up to 4 connected XInput controllers on a dedicated background thread
//! and dispatches [`Action`]s to the platform message loop when a configured
//! button combination is pressed. When no gamepad bindings are configured or
//! hotkeys are paused, the thread parks on a condvar (zero CPU). When bindings
//! are active but no controller is connected, polling backs off to 500 ms.

use std::str::FromStr;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use spool_core::gamepad::{GamepadCombo, LEFT_TRIGGER, RIGHT_TRIGGER};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState, XUSER_MAX_COUNT};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, PostThreadMessageW};

use crate::windows::{Action, HotkeyBindings};

/// Polling cadence when at least one XInput controller is connected (50 Hz).
const ACTIVE_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Polling cadence when no XInput controller is connected.
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Analog trigger threshold (`0..=255`) above which `LT` / `RT` counts as
/// pressed.
const TRIGGER_THRESHOLD: u8 = 128;

const MAX_CONTROLLERS: usize = XUSER_MAX_COUNT as usize;

/// A single parsed gamepad hotkey binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GamepadBinding {
    pub combo: GamepadCombo,
    pub action: Action,
}

/// Pure rising-edge detector for gamepad button combinations across up to 4
/// controllers. Separated from XInput calls so it can be unit-tested without
/// hardware.
#[derive(Debug, Default)]
pub(crate) struct ComboDetector {
    bindings: Vec<GamepadBinding>,
    /// Per-controller, per-binding "currently held" latch so each press fires
    /// once and requires releasing at least one button before re-triggering.
    held: [Vec<bool>; MAX_CONTROLLERS],
}

impl ComboDetector {
    #[cfg(test)]
    pub fn new(bindings: Vec<GamepadBinding>) -> Self {
        let len = bindings.len();
        Self {
            bindings,
            held: std::array::from_fn(|_| vec![false; len]),
        }
    }

    pub fn set_bindings(&mut self, bindings: Vec<GamepadBinding>) {
        let len = bindings.len();
        self.bindings = bindings;
        for slots in &mut self.held {
            slots.clear();
            slots.resize(len, false);
        }
    }

    /// Resets held state (e.g. when hotkeys are paused or a controller
    /// disconnects) so the next press after resume is detected cleanly.
    pub fn reset_all(&mut self) {
        for slots in &mut self.held {
            slots.fill(false);
        }
    }

    pub fn reset_controller(&mut self, controller: usize) {
        if let Some(slots) = self.held.get_mut(controller) {
            slots.fill(false);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    /// Evaluates `pressed_mask` for `controller` (`0..4`) and calls `on_fire`
    /// for each combo that transitioned from released to pressed.
    pub fn update(
        &mut self,
        controller: usize,
        pressed_mask: u32,
        mut on_fire: impl FnMut(Action),
    ) {
        let Some(slots) = self.held.get_mut(controller) else {
            return;
        };
        for (idx, binding) in self.bindings.iter().enumerate() {
            let active = binding.combo.matches(pressed_mask);
            let was_active = slots[idx];
            slots[idx] = active;
            if active && !was_active {
                on_fire(binding.action);
            }
        }
    }
}

/// Converts raw XInput button and trigger state into a [`GamepadCombo`] mask.
pub(crate) const fn xinput_to_mask(buttons: u16, left_trigger: u8, right_trigger: u8) -> u32 {
    let mut mask = buttons as u32;
    if left_trigger >= TRIGGER_THRESHOLD {
        mask |= LEFT_TRIGGER;
    }
    if right_trigger >= TRIGGER_THRESHOLD {
        mask |= RIGHT_TRIGGER;
    }
    mask
}

/// Extracts all configured, valid gamepad bindings from [`HotkeyBindings`].
/// Invalid strings are logged and skipped so the remaining bindings keep working.
pub(crate) fn parse_bindings(bindings: &HotkeyBindings) -> Vec<GamepadBinding> {
    let candidates = [
        (
            "hotkeys.gamepad_save_clip",
            bindings.gamepad_save_clip.as_str(),
            Action::SaveClip(None),
        ),
        (
            "hotkeys.gamepad_screenshot",
            bindings.gamepad_screenshot.as_str(),
            Action::Screenshot,
        ),
        (
            "hotkeys.gamepad_record",
            bindings.gamepad_record.as_str(),
            Action::ToggleRecording,
        ),
        (
            "hotkeys.gamepad_mic_mute",
            bindings.gamepad_mic_mute.as_str(),
            Action::ToggleMicMute,
        ),
        (
            "hotkeys.gamepad_mark",
            bindings.gamepad_mark.as_str(),
            Action::Mark,
        ),
    ];
    let mut parsed = Vec::new();
    for (field, raw, action) in candidates {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        match GamepadCombo::from_str(trimmed) {
            Ok(combo) => {
                tracing::info!("gamepad hotkey {combo} bound to {field}");
                parsed.push(GamepadBinding { combo, action });
            }
            Err(e) => {
                tracing::warn!("ignoring invalid {field} \"{trimmed}\": {e}");
            }
        }
    }
    parsed
}

struct SharedState {
    bindings: Vec<GamepadBinding>,
    revision: u64,
    paused: bool,
    stop: bool,
}

/// Background XInput listener owned by [`crate::windows::run`].
pub(crate) struct GamepadListener {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    receiver: Receiver<Action>,
    thread: Option<JoinHandle<()>>,
}

impl GamepadListener {
    pub fn start(
        bindings: &HotkeyBindings,
        wake_hwnd: isize,
        wake_thread_id: u32,
        wake_msg: u32,
    ) -> Self {
        let parsed = parse_bindings(bindings);
        let shared = Arc::new((
            Mutex::new(SharedState {
                bindings: parsed,
                revision: 1,
                paused: false,
                stop: false,
            }),
            Condvar::new(),
        ));
        let (sender, receiver) = mpsc::channel();
        let worker_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("gamepad-hotkeys".into())
            .spawn(move || {
                poll_loop(&worker_shared, &sender, wake_hwnd, wake_thread_id, wake_msg);
            })
            .ok();
        Self {
            shared,
            receiver,
            thread,
        }
    }

    pub fn reload(&self, bindings: &HotkeyBindings) {
        let parsed = parse_bindings(bindings);
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.bindings = parsed;
        state.revision = state.revision.wrapping_add(1);
        cvar.notify_all();
    }

    pub fn set_paused(&self, paused: bool) {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if state.paused != paused {
            state.paused = paused;
            cvar.notify_all();
        }
    }

    pub fn try_iter(&self) -> mpsc::TryIter<'_, Action> {
        self.receiver.try_iter()
    }
}

impl Drop for GamepadListener {
    fn drop(&mut self) {
        {
            let (lock, cvar) = &*self.shared;
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.stop = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn wake_message_loop(wake_hwnd: isize, wake_thread_id: u32, wake_msg: u32) {
    // SAFETY: `wake_hwnd` is the message-only wake window owned by the
    // platform message loop (which drops this listener before destroying the
    // window). Falls back to `PostThreadMessageW` if window creation failed.
    unsafe {
        if wake_hwnd != 0 {
            let _ = PostMessageW(Some(HWND(wake_hwnd as _)), wake_msg, WPARAM(0), LPARAM(0));
        } else {
            let _ = PostThreadMessageW(wake_thread_id, wake_msg, WPARAM(0), LPARAM(0));
        }
    }
}

fn poll_loop(
    shared: &(Mutex<SharedState>, Condvar),
    sender: &Sender<Action>,
    wake_hwnd: isize,
    wake_thread_id: u32,
    wake_msg: u32,
) {
    let (lock, cvar) = shared;
    let mut detector = ComboDetector::default();
    let mut seen_revision = 0u64;

    loop {
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if guard.stop {
                return;
            }
            if guard.revision != seen_revision {
                detector.set_bindings(guard.bindings.clone());
                seen_revision = guard.revision;
            }
            if !guard.paused && !detector.is_empty() {
                break;
            }
            detector.reset_all();
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        drop(guard);

        let mut any_connected = false;
        let mut fired = false;
        for controller in 0..MAX_CONTROLLERS {
            let mut xstate = XINPUT_STATE::default();
            // SAFETY: `XInputGetState` writes to the valid `xstate` pointer for
            // controller index `0..XUSER_MAX_COUNT`.
            let status = unsafe { XInputGetState(controller as u32, &mut xstate) };
            if status == ERROR_SUCCESS.0 {
                any_connected = true;
                let mask = xinput_to_mask(
                    xstate.Gamepad.wButtons.0,
                    xstate.Gamepad.bLeftTrigger,
                    xstate.Gamepad.bRightTrigger,
                );
                detector.update(controller, mask, |action| {
                    if sender.send(action).is_ok() {
                        fired = true;
                    }
                });
            } else {
                detector.reset_controller(controller);
            }
        }
        if fired {
            wake_message_loop(wake_hwnd, wake_thread_id, wake_msg);
        }

        let delay = if any_connected {
            ACTIVE_POLL_INTERVAL
        } else {
            IDLE_POLL_INTERVAL
        };
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.stop || guard.paused || guard.revision != seen_revision {
            continue;
        }
        let _ = cvar.wait_timeout(guard, delay);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spool_core::gamepad::{BACK, BUTTON_A, LEFT_SHOULDER, RIGHT_SHOULDER};

    #[test]
    fn fires_once_on_rising_edge_and_resets_on_release() {
        let bindings = vec![GamepadBinding {
            combo: "LB+RB+Back".parse().unwrap(),
            action: Action::SaveClip(None),
        }];
        let mut detector = ComboDetector::new(bindings);
        let mut fired = Vec::new();

        // Partial press does not fire.
        detector.update(0, LEFT_SHOULDER | RIGHT_SHOULDER, |a| fired.push(a));
        assert!(fired.is_empty());

        // Completing the combo fires once.
        let full = LEFT_SHOULDER | RIGHT_SHOULDER | BACK;
        detector.update(0, full, |a| fired.push(a));
        assert_eq!(fired, vec![Action::SaveClip(None)]);

        // Holding the combo (even with extra buttons) does not re-fire.
        detector.update(0, full | BUTTON_A, |a| fired.push(a));
        assert_eq!(fired.len(), 1);

        // Releasing one button and pressing again fires a second time.
        detector.update(0, LEFT_SHOULDER | RIGHT_SHOULDER, |a| fired.push(a));
        detector.update(0, full, |a| fired.push(a));
        assert_eq!(fired.len(), 2);
    }

    #[test]
    fn tracks_controllers_independently() {
        let bindings = vec![GamepadBinding {
            combo: "LB+LT".parse().unwrap(),
            action: Action::Mark,
        }];
        let mut detector = ComboDetector::new(bindings);
        let mut fired = Vec::new();

        let mask = xinput_to_mask(LEFT_SHOULDER as u16, 200, 0);
        detector.update(0, mask, |a| fired.push(a));
        detector.update(1, mask, |a| fired.push(a));
        assert_eq!(fired, vec![Action::Mark, Action::Mark]);

        // Disconnecting controller 0 resets only controller 0.
        detector.reset_controller(0);
        detector.update(0, mask, |a| fired.push(a));
        detector.update(1, mask, |a| fired.push(a));
        assert_eq!(fired.len(), 3);
    }

    #[test]
    fn trigger_threshold_gates_analog_triggers() {
        assert_eq!(xinput_to_mask(0, 127, 127), 0);
        assert_eq!(xinput_to_mask(0, 128, 0), LEFT_TRIGGER);
        assert_eq!(xinput_to_mask(0, 0, 255), RIGHT_TRIGGER);
    }
}
