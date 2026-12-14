// Formats KeyboardEvent presses into strings accepted by `global_hotkey::HotKey::from_str`.

const MODIFIER_KEYS = new Set(['Control', 'Alt', 'Shift', 'Meta', 'AltGraph']);

const SPECIAL_CODES: Record<string, string> = {
  Space: 'Space',
  Tab: 'Tab',
  Enter: 'Enter',
  Backspace: 'Backspace',
  Insert: 'Insert',
  Delete: 'Delete',
  Home: 'Home',
  End: 'End',
  PageUp: 'PageUp',
  PageDown: 'PageDown',
  ArrowUp: 'ArrowUp',
  ArrowDown: 'ArrowDown',
  ArrowLeft: 'ArrowLeft',
  ArrowRight: 'ArrowRight',
  PrintScreen: 'PrintScreen',
  Pause: 'Pause',
  ScrollLock: 'ScrollLock',
  NumpadAdd: 'NumpadAdd',
  NumpadSubtract: 'NumpadSubtract',
  NumpadMultiply: 'NumpadMultiply',
  NumpadDivide: 'NumpadDivide',
  NumpadDecimal: 'NumpadDecimal',
  NumpadEnter: 'NumpadEnter',
};

export interface HotkeyEventLike {
  key: string;
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

/** Returns the active modifier labels in canonical order. */
export function activeModifiers(e: HotkeyEventLike): string[] {
  const mods: string[] = [];
  if (e.ctrlKey) mods.push('Ctrl');
  if (e.altKey) mods.push('Alt');
  if (e.shiftKey) mods.push('Shift');
  if (e.metaKey) mods.push('Super');
  return mods;
}

/**
 * Converts a key press into a `global_hotkey` string (e.g. `"Alt+F10"`,
 * `"Ctrl+Shift+S"`). Returns `null` for lone modifier presses or unsupported
 * keys.
 */
export function formatHotkeyEvent(e: HotkeyEventLike): string | null {
  if (MODIFIER_KEYS.has(e.key)) return null;

  let main: string | null = null;
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(e.code)) {
    main = e.code;
  } else if (/^Numpad[0-9]$/.test(e.code)) {
    main = e.code;
  } else if (/^Digit[0-9]$/.test(e.code)) {
    // Use physical Digit0..9 so AZERTY/international layouts produce "1" instead of "&".
    main = e.code.slice(5);
  } else if (/^[a-z]$/i.test(e.key)) {
    // Prefer the printed letter (AZERTY-friendly).
    main = e.key.toUpperCase();
  } else if (/^Key[A-Z]$/.test(e.code)) {
    main = e.code.slice(3);
  } else if (SPECIAL_CODES[e.code]) {
    main = SPECIAL_CODES[e.code];
  }

  if (!main) return null;

  const parts = activeModifiers(e);
  parts.push(main);
  return parts.join('+');
}
