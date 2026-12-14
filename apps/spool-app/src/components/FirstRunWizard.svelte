<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { getLocaleMode, setLocaleMode, t, type LocaleMode } from '../i18n.svelte';
  import { getThemeMode, setThemeMode } from '../theme.svelte';
  import type { Config, ProbeReport, ThemeMode } from '../types';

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

  onMount(async () => {
    try {
      const report = await invoke<ProbeReport>('probe_capabilities');
      probe = report;
      applyRecommended(report);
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
    draft.video.width = w;
    draft.video.height = h;
  }

  async function finish() {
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

<div class="backdrop" role="dialog" aria-modal="true" aria-labelledby="wizard-heading">
  <div class="modal">
    <header class="modal-header">
      <div>
        <span class="step-badge">{t('wizard-step', { current: step, total: 3 })}</span>
        <h2 id="wizard-heading">{t('wizard-title')}</h2>
        <p class="subtitle">{t('wizard-subtitle')}</p>
      </div>
      <button class="btn btn-ghost btn-sm" onclick={onClose}>{t('wizard-skip')}</button>
    </header>

    <div class="progress-bar" aria-hidden="true">
      <div class="progress-fill" style={`width:${(step / 3) * 100}%`}></div>
    </div>

    <div class="modal-body">
      {#if step === 1}
        <h3>{t('wizard-step1-title')}</h3>
        <p class="desc">{t('wizard-step1-desc')}</p>

        {#if probe}
          {@const gpu = probe.adapters.find((a) => a.index === probe?.recommended.adapter)}
          <div class="probe-banner">
            <span>
              {t('wizard-gpu-detected', {
                gpu: gpu?.name ?? 'CPU',
                encoder: probe.recommended.encoder,
              })}
            </span>
          </div>
        {/if}

        <div class="choice-grid">
          <button
            class="choice-card"
            class:selected={draft.video.height === 720}
            onclick={() => setResolution(1280, 720)}
          >
            <strong>720p</strong>
            <span>1280 × 720</span>
          </button>
          <button
            class="choice-card"
            class:selected={draft.video.height === 1080}
            onclick={() => setResolution(1920, 1080)}
          >
            <strong>1080p</strong>
            <span>1920 × 1080</span>
          </button>
          <button
            class="choice-card"
            class:selected={draft.video.height === 1440}
            onclick={() => setResolution(2560, 1440)}
          >
            <strong>1440p</strong>
            <span>2560 × 1440</span>
          </button>
        </div>

        <div class="row">
          <label for="wiz-quality">{t('field-video-quality')}</label>
          <select id="wiz-quality" class="select" bind:value={draft.video.quality}>
            <option value="low">{t('field-quality-low')}</option>
            <option value="medium">{t('field-quality-medium')}</option>
            <option value="high">{t('field-quality-high')}</option>
            <option value="ultra">{t('field-quality-ultra')}</option>
          </select>
        </div>

        <label class="toggle">
          <input type="checkbox" bind:checked={draft.capture.follow_game} />
          <div>
            <span>{t('field-capture-follow-game')}</span>
            <p class="hint">{t('field-capture-follow-game-hint')}</p>
          </div>
        </label>
      {:else if step === 2}
        <h3>{t('wizard-step2-title')}</h3>
        <p class="desc">{t('wizard-step2-desc')}</p>

        <div class="row">
          <label for="wiz-buf">{t('field-buffer-length')}</label>
          <select id="wiz-buf" class="select" bind:value={draft.buffer.length_secs}>
            <option value={15}>15 s</option>
            <option value={30}>30 s</option>
            <option value={60}>60 s</option>
            <option value={120}>2 min</option>
            <option value={300}>5 min</option>
          </select>
        </div>

        <label class="toggle">
          <input type="checkbox" bind:checked={draft.buffer.only_while_gaming} />
          <div>
            <span>{t('field-buffer-only-gaming')}</span>
            <p class="hint">{t('field-buffer-only-gaming-hint')}</p>
          </div>
        </label>

        <label class="toggle">
          <input type="checkbox" bind:checked={draft.audio.system} />
          <span>{t('field-audio-system')}</span>
        </label>

        <label class="toggle">
          <input type="checkbox" bind:checked={draft.audio.microphone} />
          <span>{t('field-audio-mic')}</span>
        </label>
      {:else}
        <h3>{t('wizard-step3-title')}</h3>
        <p class="desc">{t('wizard-step3-desc')}</p>

        <div class="row">
          <label for="wiz-hk-clip">{t('field-hotkey-clip')}</label>
          <input id="wiz-hk-clip" class="input mono" type="text" bind:value={draft.hotkeys.save_clip} />
        </div>

        <div class="row">
          <label for="wiz-hk-ss">{t('field-hotkey-screenshot')}</label>
          <input id="wiz-hk-ss" class="input mono" type="text" bind:value={draft.hotkeys.screenshot} />
        </div>

        <div class="row">
          <label for="wiz-theme">{t('theme-label')}</label>
          <select
            id="wiz-theme"
            class="select"
            value={getThemeMode()}
            onchange={(e) => setThemeMode(e.currentTarget.value as ThemeMode)}
          >
            <option value="system">{t('theme-system')}</option>
            <option value="dark">{t('theme-dark')}</option>
            <option value="light">{t('theme-light')}</option>
          </select>
        </div>

        <div class="row">
          <label for="wiz-lang">{t('language-label')}</label>
          <select
            id="wiz-lang"
            class="select"
            value={getLocaleMode()}
            onchange={(e) => setLocaleMode(e.currentTarget.value as LocaleMode)}
          >
            <option value="auto">{t('language-auto')}</option>
            <option value="en">{t('language-en')}</option>
            <option value="fr">{t('language-fr')}</option>
          </select>
        </div>

        <fieldset class="updates-choice">
          <legend>{t('wizard-updates-question')}</legend>
          <div class="choice-row">
            <button
              type="button"
              class="choice-card"
              class:selected={autoUpdateChoice === 'yes'}
              onclick={() => (autoUpdateChoice = 'yes')}
            >
              {t('wizard-updates-yes')}
            </button>
            <button
              type="button"
              class="choice-card"
              class:selected={autoUpdateChoice === 'no'}
              onclick={() => (autoUpdateChoice = 'no')}
            >
              {t('wizard-updates-no')}
            </button>
          </div>
          <p class="hint">{t('wizard-updates-privacy')}</p>
        </fieldset>
      {/if}
    </div>

    <footer class="modal-footer">
      <div>
        {#if step > 1}
          <button class="btn" onclick={() => (step -= 1)} disabled={saving}>{t('wizard-back')}</button>
        {/if}
      </div>
      <div>
        {#if step < 3}
          <button class="btn btn-primary" onclick={() => (step += 1)}>{t('wizard-next')}</button>
        {:else}
          <button class="btn btn-primary" onclick={finish} disabled={saving}>
            {saving ? t('settings-saving') : t('wizard-finish')}
          </button>
        {/if}
      </div>
    </footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(6, 8, 12, 0.72);
    backdrop-filter: blur(6px);
    display: grid;
    place-items: center;
    padding: 20px;
    z-index: 90;
  }

  .modal {
    width: 100%;
    max-width: 540px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-default);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-lg);
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }

  .modal-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 20px 22px 14px;
  }

  .step-badge {
    display: inline-block;
    padding: 2px 8px;
    border-radius: var(--radius-pill);
    background: var(--accent-soft);
    color: var(--accent);
    font-size: 11px;
    font-weight: 700;
    margin-bottom: 6px;
  }

  .modal-header h2 {
    margin: 0;
    font-size: 19px;
  }

  .subtitle {
    margin: 4px 0 0;
    font-size: 13px;
    color: var(--text-secondary);
  }

  .progress-bar {
    height: 3px;
    background: var(--border-subtle);
  }

  .progress-fill {
    height: 100%;
    background: var(--accent);
    transition: width 180ms ease;
  }

  .modal-body {
    padding: 18px 22px 22px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .modal-body h3 {
    margin: 0;
    font-size: 15px;
  }

  .desc {
    margin: -6px 0 4px;
    font-size: 13px;
    color: var(--text-secondary);
  }

  .choice-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 10px;
  }

  .choice-card {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    padding: 12px 8px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-default);
    background: var(--bg-surface);
    cursor: pointer;
  }

  .choice-card span {
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .choice-card.selected {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .toggle {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    cursor: pointer;
  }

  .toggle input[type='checkbox'] {
    margin-top: 3px;
    width: 16px;
    height: 16px;
    accent-color: var(--accent);
  }

  .hint {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .mono {
    font-family: ui-monospace, 'Cascadia Mono', monospace;
    width: 150px;
  }

  .updates-choice {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    padding: 12px 14px;
    margin: 2px 0 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .updates-choice legend {
    font-size: 13px;
    font-weight: 600;
    padding: 0 4px;
  }

  .choice-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .probe-banner {
    padding: 8px 12px;
    border-radius: var(--radius-sm);
    background: var(--accent-soft);
    border: 1px solid var(--border-subtle);
    font-size: 12.5px;
    color: var(--text-primary);
  }

  .modal-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 22px;
    border-top: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
  }
</style>
