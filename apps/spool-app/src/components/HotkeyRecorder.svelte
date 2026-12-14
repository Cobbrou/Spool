<script lang="ts">
  import { t } from '../i18n.svelte';
  import { activeModifiers, formatHotkeyEvent } from '../lib/hotkey';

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
  let heldMods = $state<string[]>([]);
  let btnEl = $state<HTMLButtonElement | undefined>(undefined);

  function startRecording() {
    recording = true;
    heldMods = [];
    btnEl?.focus();
  }

  function stopRecording() {
    recording = false;
    heldMods = [];
  }

  function handleKeyDown(e: KeyboardEvent) {
    if (!recording) {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        startRecording();
      }
      return;
    }

    e.preventDefault();
    e.stopPropagation();

    if (e.key === 'Escape') {
      stopRecording();
      return;
    }

    heldMods = activeModifiers(e);
    const formatted = formatHotkeyEvent(e);
    if (formatted) {
      value = formatted;
      stopRecording();
    }
  }

  function handleKeyUp(e: KeyboardEvent) {
    if (!recording) return;
    heldMods = activeModifiers(e);
  }

  const displayLabel = $derived.by(() => {
    if (recording) {
      return heldMods.length > 0 ? `${heldMods.join('+')}+…` : t('hotkey-press');
    }
    return value || placeholder || t('hotkey-press');
  });
</script>

<button
  bind:this={btnEl}
  {id}
  type="button"
  class="recorder"
  class:recording
  class:empty={!recording && !value}
  onclick={startRecording}
  onblur={stopRecording}
  onkeydown={handleKeyDown}
  onkeyup={handleKeyUp}
  title={t('hotkey-cancel-hint')}
  aria-pressed={recording}
>
  <span class="keys">{displayLabel}</span>
</button>

<style>
  .recorder {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 150px;
    padding: 7px 12px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-default);
    background: var(--bg-input);
    color: var(--text-primary);
    font-family: ui-monospace, 'Cascadia Mono', monospace;
    font-size: 13px;
    font-weight: 600;
    cursor: pointer;
    transition: border-color 120ms ease, background 120ms ease, box-shadow 120ms ease;
  }

  .recorder:hover {
    border-color: var(--accent);
  }

  .recorder.empty {
    color: var(--text-muted);
    font-weight: 400;
  }

  .recorder.recording {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-hover);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent) 30%, transparent);
  }

  .keys {
    white-space: nowrap;
  }
</style>
