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
  import Button from './ui/Button.svelte';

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

<div class="inline-flex items-center gap-1.5">
  <input
    {id}
    class="h-8 w-36 rounded-md border border-subtle bg-elevated px-2.5 font-mono text-xs tabular-nums text-foreground placeholder:text-muted transition-colors duration-150 hover:border-strong disabled:opacity-45"
    type="text"
    bind:value
    placeholder={placeholder || 'LB+RB+Back'}
    disabled={recording}
  />
  <Button
    variant={recording ? 'primary' : 'default'}
    size="sm"
    onclick={startRecording}
    aria-pressed={recording}
    title={t('gamepad-record-hint')}
  >
    <Gamepad2 size={14} strokeWidth={1.5} aria-hidden="true" />
    <span>{recordLabel}</span>
  </Button>
</div>
