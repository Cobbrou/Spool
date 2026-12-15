import { describe, expect, it } from 'vitest';
import { formatGamepadCombo, pressedGamepadButtons, type GamepadLike } from './gamepad';

function makePad(pressed: Record<number, number | boolean>): GamepadLike {
  const buttons = Array.from({ length: 16 }, (_, idx) => {
    const raw = pressed[idx];
    if (typeof raw === 'number') {
      return { pressed: raw >= 0.5, value: raw };
    }
    return { pressed: Boolean(raw), value: raw ? 1 : 0 };
  });
  return { connected: true, buttons };
}

describe('gamepad combo helpers', () => {
  it('reads pressed buttons in canonical order', () => {
    const pad = makePad({ 8: true, 5: true, 4: true }); // Back, RB, LB
    expect(pressedGamepadButtons([pad])).toEqual(['LB', 'RB', 'Back']);
    expect(formatGamepadCombo(['Back', 'RB', 'LB'])).toBe('LB+RB+Back');
  });

  it('respects trigger threshold for analog triggers', () => {
    expect(pressedGamepadButtons([makePad({ 6: 0.49 })])).toEqual([]);
    expect(pressedGamepadButtons([makePad({ 6: 0.5, 0: true })])).toEqual(['LT', 'A']);
  });

  it('ignores disconnected or null gamepad slots', () => {
    const disconnected: GamepadLike = { ...makePad({ 4: true }), connected: false };
    expect(pressedGamepadButtons([null, undefined, disconnected])).toEqual([]);
  });
});
