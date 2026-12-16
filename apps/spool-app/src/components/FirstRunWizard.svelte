<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { getLocaleMode, setLocaleMode, t, type LocaleMode } from '../i18n.svelte';
  import { cn } from '../lib/cn';
  import { getThemeMode, setThemeMode } from '../theme.svelte';
  import type { Config, ProbeReport } from '../types';
  import Dropdown from './Dropdown.svelte';
  import HotkeyRecorder from './HotkeyRecorder.svelte';
  import Badge from './ui/Badge.svelte';
  import Button from './ui/Button.svelte';
  import Modal from './ui/Modal.svelte';
  import Switch from './ui/Switch.svelte';

  let {
    initialConfig,
    onComplete,
    onClose,
    onToast,
  }: {
    initialConfig: Config;
    onComplete: (config: Config) => void;
    onClose: () => void;
    onToast: (text: string, tone?: 'info' | 'success' | 'error') => void;
  } = $props();

  let step = $state(1);
  // Intentional one-time copy of initialConfig when the wizard opens.
  // svelte-ignore state_referenced_locally
  let draft = $state<Config>(structuredClone($state.snapshot(initialConfig)));
  // ADR-0011: neither answer preselected in the first-run wizard.
  let autoUpdateChoice = $state<'yes' | 'no' | null>(null);
  let saving = $state(false);
  let probe = $state<ProbeReport | null>(null);
  let userTouchedVideo = false;

  const BUFFER_LENGTHS = [
    { value: 15, label: '15 s' },
    { value: 30, label: '30 s' },
    { value: 60, label: '60 s' },
    { value: 120, label: '2 min' },
    { value: 300, label: '5 min' },
  ];
  const FPS_OPTIONS = [30, 60, 120, 144, 240].map((v) => ({ value: v, label: `${v} FPS` }));
  const qualityOptions = $derived(
    (['low', 'medium', 'high', 'ultra', 'custom'] as const).map((v) => ({ value: v, label: t(`field-quality-${v}`) })),
  );
  const themeOptions = $derived([
    { value: 'system' as const, label: t('theme-system') },
    { value: 'dark' as const, label: t('theme-dark') },
    { value: 'light' as const, label: t('theme-light') },
  ]);
  const languageOptions = $derived([
    { value: 'auto' as const, label: t('language-auto') },
    { value: 'en' as const, label: t('language-en') },
    { value: 'fr' as const, label: t('language-fr') },
  ]);

  onMount(async () => {
    try {
      const report = await invoke<ProbeReport>('probe_capabilities');
      probe = report;
      if (!userTouchedVideo) {
        applyRecommended(report);
      }
    } catch {
      // Non-fatal: keep default values if probing fails.
    }
  });

  function applyRecommended(report: ProbeReport) {
    draft.video.adapter = report.recommended.adapter;
    draft.video.width = report.recommended.width;
    draft.video.height = report.recommended.height;
    draft.video.fps = report.recommended.fps;
    draft.video.quality = report.recommended.quality;
    draft.video.rate_control = report.recommended.rate_control;
  }

  function setResolution(w: number, h: number) {
    userTouchedVideo = true;
    draft.video.width = w;
    draft.video.height = h;
  }

  async function finish() {
    if (autoUpdateChoice === null) return;
    saving = true;
    try {
      const payload = structuredClone($state.snapshot(draft));
      payload.updates.check_automatically = autoUpdateChoice === 'yes';
      await invoke('save_config', { config: payload });
      onToast(t('settings-saved'), 'success');
      onComplete(payload);
    } catch (e) {
      onToast(t('settings-save-error', { error: String(e) }), 'error');
    } finally {
      saving = false;
    }
  }
</script>

<Modal labelledBy="wizard-heading" maxWidth="md" dismissible={!saving} {onClose}>
  <header class="flex items-start justify-between gap-3 px-5 pt-5 pb-3.5">
    <div class="flex flex-col gap-1">
      <div>
        <Badge variant="accent">{t('wizard-step', { current: step, total: 3 })}</Badge>
      </div>
      <h2 id="wizard-heading" class="m-0 text-xl font-semibold tracking-tight text-foreground">{t('wizard-title')}</h2>
      <p class="m-0 text-sm text-secondary">{t('wizard-subtitle')}</p>
    </div>
    <Button variant="ghost" size="sm" onclick={onClose}>{t('wizard-skip')}</Button>
  </header>

  <div class="h-0.5 bg-subtle" aria-hidden="true">
    <div
      class="h-full bg-accent transition-all duration-200 ease-fluid"
      style:width={`${(step / 3) * 100}%`}
    ></div>
  </div>

  <div class="flex flex-col gap-3.5 px-5 py-4.5">
    {#if step === 1}
      <div class="flex flex-col gap-1">
        <h3 class="m-0 text-base font-semibold text-foreground">{t('wizard-step1-title')}</h3>
        <p class="m-0 text-sm text-secondary">{t('wizard-step1-desc')}</p>
      </div>

      {#if probe}
        {@const gpu = probe.adapters.find((a) => a.index === probe?.recommended.adapter)}
        <div class="rounded-md border border-accent-border bg-accent-soft px-3 py-2 text-xs text-foreground">
          {t('wizard-gpu-detected', {
            gpu: gpu?.name ?? 'CPU',
            encoder: probe.recommended.encoder,
          })}
        </div>
      {/if}

      <div class="grid grid-cols-4 gap-2">
        {#each [
          { label: '720p', sub: '1280 × 720', w: 1280, h: 720 },
          { label: '1080p', sub: '1920 × 1080', w: 1920, h: 1080 },
          { label: '1440p', sub: '2560 × 1440', w: 2560, h: 1440 },
          { label: '4K', sub: '3840 × 2160', w: 3840, h: 2160 },
        ] as res (res.h)}
          <button
            type="button"
            class={cn(
              'flex cursor-pointer flex-col items-center gap-0.5 rounded-lg border px-2 py-3 select-none transition-all duration-150 ease-fluid',
              draft.video.height === res.h
                ? 'border-accent bg-accent-soft text-foreground'
                : 'border-subtle bg-surface text-foreground hover:border-strong hover:bg-elevated-hover',
            )}
            onclick={() => setResolution(res.w, res.h)}
          >
            <strong class="text-sm font-semibold">{res.label}</strong>
            <span class="font-mono text-2xs tabular-nums text-secondary">{res.sub}</span>
          </button>
        {/each}
      </div>

      <div class="flex items-center justify-between gap-3">
        <label class="text-sm text-foreground" for="wiz-fps">{t('field-video-fps')}</label>
        <Dropdown
          id="wiz-fps"
          mono
          bind:value={draft.video.fps}
          options={FPS_OPTIONS}
          onchange={() => (userTouchedVideo = true)}
        />
      </div>

      <div class="flex items-center justify-between gap-3">
        <label class="text-sm text-foreground" for="wiz-quality">{t('field-video-quality')}</label>
        <Dropdown
          id="wiz-quality"
          bind:value={draft.video.quality}
          options={qualityOptions}
          onchange={() => (userTouchedVideo = true)}
        />
      </div>

      <div class="flex items-start justify-between gap-3 rounded-lg border border-subtle bg-surface p-3">
        <div class="flex flex-col gap-0.5">
          <label class="text-sm font-medium text-foreground" for="wiz-follow">{t('field-capture-follow-game')}</label>
          <p class="m-0 text-xs text-secondary">{t('field-capture-follow-game-hint')}</p>
        </div>
        <Switch id="wiz-follow" bind:checked={draft.capture.follow_game} />
      </div>
    {:else if step === 2}
      <div class="flex flex-col gap-1">
        <h3 class="m-0 text-base font-semibold text-foreground">{t('wizard-step2-title')}</h3>
        <p class="m-0 text-sm text-secondary">{t('wizard-step2-desc')}</p>
      </div>

      <div class="flex items-center justify-between gap-3">
        <label class="text-sm text-foreground" for="wiz-buf">{t('field-buffer-length')}</label>
        <Dropdown id="wiz-buf" mono bind:value={draft.buffer.length_secs} options={BUFFER_LENGTHS} />
      </div>

      <div class="flex items-start justify-between gap-3 rounded-lg border border-subtle bg-surface p-3">
        <div class="flex flex-col gap-0.5">
          <label class="text-sm font-medium text-foreground" for="wiz-only-gaming">{t('field-buffer-only-gaming')}</label>
          <p class="m-0 text-xs text-secondary">{t('field-buffer-only-gaming-hint')}</p>
        </div>
        <Switch id="wiz-only-gaming" bind:checked={draft.buffer.only_while_gaming} />
      </div>

      <div class="flex items-center justify-between gap-3 rounded-lg border border-subtle bg-surface p-3">
        <label class="text-sm font-medium text-foreground" for="wiz-audio-sys">{t('field-audio-system')}</label>
        <Switch id="wiz-audio-sys" bind:checked={draft.audio.system} />
      </div>

      <div class="flex items-center justify-between gap-3 rounded-lg border border-subtle bg-surface p-3">
        <label class="text-sm font-medium text-foreground" for="wiz-audio-mic">{t('field-audio-mic')}</label>
        <Switch id="wiz-audio-mic" bind:checked={draft.audio.microphone} />
      </div>
    {:else}
      <div class="flex flex-col gap-1">
        <h3 class="m-0 text-base font-semibold text-foreground">{t('wizard-step3-title')}</h3>
        <p class="m-0 text-sm text-secondary">{t('wizard-step3-desc')}</p>
      </div>

      <div class="flex items-center justify-between gap-3">
        <label class="text-sm text-foreground" for="wiz-hk-clip">{t('field-hotkey-clip')}</label>
        <HotkeyRecorder id="wiz-hk-clip" bind:value={draft.hotkeys.save_clip} />
      </div>

      <div class="flex items-center justify-between gap-3">
        <label class="text-sm text-foreground" for="wiz-hk-ss">{t('field-hotkey-screenshot')}</label>
        <HotkeyRecorder id="wiz-hk-ss" bind:value={draft.hotkeys.screenshot} />
      </div>

      <div class="flex items-center justify-between gap-3">
        <label class="text-sm text-foreground" for="wiz-theme">{t('theme-label')}</label>
        <Dropdown id="wiz-theme" value={getThemeMode()} options={themeOptions} onchange={setThemeMode} />
      </div>

      <div class="flex items-center justify-between gap-3">
        <label class="text-sm text-foreground" for="wiz-lang">{t('language-label')}</label>
        <Dropdown
          id="wiz-lang"
          value={getLocaleMode()}
          options={languageOptions}
          onchange={(mode: LocaleMode) => setLocaleMode(mode)}
        />
      </div>

      <fieldset class="m-0 flex flex-col gap-2.5 rounded-lg border border-subtle bg-surface p-3.5">
        <legend class="px-1 text-sm font-semibold text-foreground">{t('wizard-updates-question')}</legend>
        <div class="grid grid-cols-2 gap-2">
          <button
            type="button"
            class={cn(
              'cursor-pointer rounded-md border px-3 py-2 text-sm font-medium select-none transition-all duration-150 ease-fluid',
              autoUpdateChoice === 'yes'
                ? 'border-accent bg-accent-soft text-foreground'
                : 'border-subtle bg-elevated text-secondary hover:border-strong hover:text-foreground',
            )}
            onclick={() => (autoUpdateChoice = 'yes')}
          >
            {t('wizard-updates-yes')}
          </button>
          <button
            type="button"
            class={cn(
              'cursor-pointer rounded-md border px-3 py-2 text-sm font-medium select-none transition-all duration-150 ease-fluid',
              autoUpdateChoice === 'no'
                ? 'border-accent bg-accent-soft text-foreground'
                : 'border-subtle bg-elevated text-secondary hover:border-strong hover:text-foreground',
            )}
            onclick={() => (autoUpdateChoice = 'no')}
          >
            {t('wizard-updates-no')}
          </button>
        </div>
        <p class="m-0 text-xs text-secondary">{t('wizard-updates-privacy')}</p>
      </fieldset>
    {/if}
  </div>

  <footer class="flex items-center justify-between border-t border-subtle bg-surface px-5 py-3.5">
    <div>
      {#if step > 1}
        <Button variant="default" size="sm" onclick={() => (step -= 1)} disabled={saving}>{t('wizard-back')}</Button>
      {/if}
    </div>
    <div>
      {#if step < 3}
        <Button variant="primary" size="sm" onclick={() => (step += 1)}>{t('wizard-next')}</Button>
      {:else}
        <Button variant="primary" size="sm" onclick={finish} disabled={saving || autoUpdateChoice === null}>
          {saving ? t('settings-saving') : t('wizard-finish')}
        </Button>
      {/if}
    </div>
  </footer>
</Modal>
