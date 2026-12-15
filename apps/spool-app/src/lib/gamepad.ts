// Standard W3C Gamepad API button index -> canonical Spool XInput name (UX-05).
// Order matches spool_core::gamepad::CANONICAL_BUTTONS.

const STANDARD_BUTTON_ORDER: ReadonlyArray<readonly [index: number, label: string]> = [
  [6, 'LT'],
  [7, 'RT'],
  [4, 'LB'],
  [5, 'RB'],
  [10, 'LS'],
  [11, 'RS'],
  [8, 'Back'],
  [9, 'Start'],
  [12, 'DPadUp'],
  [13, 'DPadDown'],
  [14, 'DPadLeft'],
  [15, 'DPadRight'],
  [0, 'A'],
  [1, 'B'],
  [2, 'X'],
  [3, 'Y'],
];

const TRIGGER_THRESHOLD = 0.5;

export interface ButtonLike {
  readonly pressed: boolean;
  readonly value: number;
}

export interface GamepadLike {
  readonly connected?: boolean;
  readonly buttons: ReadonlyArray<ButtonLike>;
}

/**
 * Returns the canonical button labels currently pressed across the given
 * gamepads (standard W3C mapping).
 */
export function pressedGamepadButtons(gamepads: ReadonlyArray<GamepadLike | null | undefined>): string[] {
  const pressedIndices = new Set<number>();
  for (const pad of gamepads) {
    if (!pad || pad.connected === false) continue;
    for (const [idx] of STANDARD_BUTTON_ORDER) {
      const btn = pad.buttons[idx];
      if (!btn) continue;
      const isTrigger = idx === 6 || idx === 7;
      if (isTrigger ? btn.value >= TRIGGER_THRESHOLD || btn.pressed : btn.pressed) {
        pressedIndices.add(idx);
      }
    }
  }
  const labels: string[] = [];
  for (const [idx, label] of STANDARD_BUTTON_ORDER) {
    if (pressedIndices.has(idx)) {
      labels.push(label);
    }
  }
  return labels;
}

/**
 * Formats a set of canonical button labels in Spool's canonical order.
 */
export function formatGamepadCombo(labels: Iterable<string>): string {
  const set = new Set(labels);
  const ordered: string[] = [];
  for (const [, label] of STANDARD_BUTTON_ORDER) {
    if (set.has(label)) {
      ordered.push(label);
    }
  }
  return ordered.join('+');
}
