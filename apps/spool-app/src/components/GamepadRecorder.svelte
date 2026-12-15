<script module lang="ts">
  import { invoke } from '@tauri-apps/api/core';

  let pauseQueue: Promise<void> = Promise.resolve();

  function enqueuePauseHotkeys(paused: boolean) {
    pauseQueue = pauseQueue
      .then(() => invoke<void>('pause_hotkeys', { paused }))
      .catch(() => {});
  }
</script>

<script lang="ts">
  import { Gamepad2 } from '@lucide/svelte';
  import { t } from '../i18n.svelte';
  import { formatGamepadCombo, pressedGamepadButtons } from '../lib/gamepad';

  let {
    id,
    value = $bindable(''),
    placeholder = '',
  }: {
    id?: string;
    value: string;
    placeholder?: string;
  } = $props();

  let recording = $state(false);
  let captured = $state<string[]>([]);
  let rafId = 0;

  function stopRecording(commit: boolean) {
    if (!recording) return;
    recording = false;
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
    enqueuePauseHotkeys(false);
    if (commit && captured.length > 0) {
      value = formatGamepadCombo(captured);
    }
    captured = [];
  }

  function poll() {
    if (!recording) return;
    const pads = typeof navigator !== 'undefined' && navigator.getGamepads
      ? Array.from(navigator.getGamepads())
      : [];
    const pressed = pressedGamepadButtons(pads);
    if (pressed.length > 0) {
      const merged = new Set([...captured, ...pressed]);
      captured = formatGamepadCombo(merged).split('+').filter(Boolean);
    } else if (captured.length > 0) {
      stopRecording(true);
      return;
    }
    rafId = requestAnimationFrame(poll);
  }

  function startRecording() {
    if (recording) {
      stopRecording(false);
      return;
    }
    enqueuePauseHotkeys(true);
    recording = true;
    captured = [];
    rafId = requestAnimationFrame(poll);
  }

  function handleKeyDown(e: KeyboardEvent) {
    if (recording && e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      stopRecording(false);
    }
  }

  $effect(() => () => {
    if (recording) stopRecording(false);
  });

  const recordLabel = $derived.by(() => {
    if (!recording) return t('gamepad-record');
    return captured.length > 0 ? `${captured.join('+')}…` : t('gamepad-press');
  });
</script>

<svelte:window onkeydown={handleKeyDown} />

<div class="gamepad-field">
  <input
    {id}
    class="input mono gamepad-input"
    type="text"
    bind:value
    placeholder={placeholder || 'LB+RB+Back'}
    disabled={recording}
  />
  <button
    type="button"
    class="btn btn-sm record-btn"
    class:recording
    onclick={startRecording}
    aria-pressed={recording}
    title={t('gamepad-record-hint')}
  >
    <Gamepad2 size={14} strokeWidth={1.5} aria-hidden="true" />
    <span>{recordLabel}</span>
  </button>
</div>

<style>
  .gamepad-field {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .gamepad-input {
    width: 150px;
    font-size: 12px;
  }

  .record-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    white-space: nowrap;
  }

  .record-btn.recording {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--text-primary);
  }
</style>
