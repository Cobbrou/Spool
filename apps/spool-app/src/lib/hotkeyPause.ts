import { invoke } from '@tauri-apps/api/core';

// Serialize pause/resume calls across all keyboard and gamepad recorder
// instances so switching directly between fields never races `false` after `true`.
let pauseQueue: Promise<void> = Promise.resolve();

export function enqueuePauseHotkeys(paused: boolean): void {
  pauseQueue = pauseQueue
    .then(() => invoke<void>('pause_hotkeys', { paused }))
    .catch(() => {});
}
