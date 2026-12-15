<script lang="ts">
  import { onMount } from 'svelte';
  import { convertFileSrc, invoke } from '@tauri-apps/api/core';
  import HotkeyRecorder from './HotkeyRecorder.svelte';
  import { getLocaleMode, setLocaleMode, t, type LocaleMode } from '../i18n.svelte';
  import { getThemeMode, setThemeMode } from '../theme.svelte';
  import type {
    AudioDevices,
    Config,
    ConfigState,
    InstallBlocker,
    ProbeReport,
    ProbedDisplay,
    QueueSummary,
    ThemeMode,
    UpdateCheckResult,
  } from '../types';

  type Tab = 'general' | 'capture' | 'audio' | 'hotkeys' | 'games' | 'storage';

  const RESOLUTIONS = [
    { label: '1280 × 720 (720p)', w: 1280, h: 720 },
    { label: '1920 × 1080 (1080p)', w: 1920, h: 1080 },
    { label: '2560 × 1440 (1440p)', w: 2560, h: 1440 },
  ];

  let {
    configState,
    updateInfo,
    checkingUpdate,
    onSaved,
    onCheckUpdate,
    onInstallUpdate,
    onToast,
  }: {
    configState: ConfigState | null;
    updateInfo: UpdateCheckResult | null;
    checkingUpdate: boolean;
    onSaved: (config: Config) => void;
    onCheckUpdate: () => void;
    onInstallUpdate: () => void;
    onToast: (text: string, tone?: 'info' | 'success' | 'error') => void;
  } = $props();

  interface DetectedGame {
    name: string;
    dir: string;
    steam_app_id: number | null;
    icon: string | null;
  }

  let displays = $state<ProbedDisplay[]>([]);
  let audioDevices = $state<AudioDevices>({ outputs: [], inputs: [] });
  let detectedGames = $state<DetectedGame[]>([]);
  let detectedFilter = $state('');
  let syncSummary = $state<QueueSummary | null>(null);
  let testingBackend = $state<string | null>(null);
  let webhookSet = $state(false);
  let webhookUrl = $state('');

  const filteredDetectedGames = $derived.by(() => {
    const q = detectedFilter.trim().toLowerCase();
    if (!q) return detectedGames;
    return detectedGames.filter((g) => g.name.toLowerCase().includes(q) || g.dir.toLowerCase().includes(q));
  });

  onMount(async () => {
    try {
      const report = await invoke<ProbeReport>('probe_capabilities');
      displays = report.adapters.flatMap((a) => a.displays);
    } catch {
      // Non-fatal: keep primary monitor option.
    }
    try {
      detectedGames = await invoke<DetectedGame[]>('detected_games');
    } catch {
      // Non-fatal.
    }
    try {
      audioDevices = await invoke<AudioDevices>('list_audio_devices');
    } catch {
      // Non-fatal: keep Windows default option.
    }
    try {
      syncSummary = await invoke<QueueSummary>('sync_status');
    } catch {
      // Non-fatal: sync.db may not exist yet.
    }
    try {
      webhookSet = await invoke<boolean>('discord_webhook_set');
    } catch {
      // Non-fatal: no keychain entry.
    }
  });

  async function retryFailedSync() {
    try {
      const count = await invoke<number>('sync_retry', { clipId: null });
      onToast(t('field-sync-retried', { count }), 'success');
      syncSummary = await invoke<QueueSummary>('sync_status');
    } catch (e) {
      onToast(String(e), 'error');
    }
  }

  // Saves the Discord webhook in the OS keychain (SHR-03), or forgets it when `url` is empty.
  async function saveWebhook(url: string) {
    try {
      await invoke('discord_save_webhook', { url });
      webhookSet = url.trim() !== '';
      webhookUrl = '';
      onToast(t(webhookSet ? 'field-discord-webhook-saved' : 'field-discord-webhook-removed'), 'success');
    } catch (e) {
      onToast(String(e), 'error');
    }
  }

  async function testBackend(backendId: string) {
    testingBackend = backendId;
    try {
      const count = await invoke<number>('storage_test', { backendId });
      onToast(t('field-storage-test-ok', { count }), 'success');
    } catch (e) {
      onToast(t('field-storage-test-error', { error: String(e) }), 'error');
    } finally {
      testingBackend = null;
    }
  }

  function blockerText(blocker: InstallBlocker): string {
    switch (blocker.kind) {
      case 'game_running':
        return t('update-block-game', { game: blocker.game });
      case 'recording_active':
        return t('update-block-recording');
      case 'save_in_progress':
        return t('update-block-saving');
      case 'upload_in_progress':
        return t('update-block-uploading');
      case 'managed_externally':
        return blocker.install_source === 'scoop' ? t('update-block-scoop') : t('update-block-portable');
    }
  }

  async function openNotes(url: string) {
    try {
      await invoke('open_release_notes', { url });
    } catch (e) {
      onToast(String(e), 'error');
    }
  }

  let tab = $state<Tab>('general');
  let draft = $state<Config | null>(null);
  let saving = $state(false);
  let newShortKeys = $state('');
  let newShortSecs = $state(15);
  let newGameExe = $state('');
  let newGameName = $state('');
  let newExclude = $state('');

  $effect(() => {
    if (configState) {
      draft = structuredClone($state.snapshot(configState.config));
    }
  });

  const dirty = $derived(
    draft !== null &&
      configState !== null &&
      JSON.stringify(draft) !== JSON.stringify(configState.config),
  );

  function currentResolutionKey(): string {
    if (!draft) return '1920x1080';
    return `${draft.video.width}x${draft.video.height}`;
  }

  function setResolution(val: string) {
    if (!draft) return;
    const [w, h] = val.split('x').map(Number);
    if (w && h) {
      draft.video.width = w;
      draft.video.height = h;
    }
  }

  function addShortClip() {
    if (!draft) return;
    const keys = newShortKeys.trim();
    const secs = Math.max(1, Math.min(draft.buffer.length_secs, Math.round(newShortSecs)));
    if (!keys) return;
    draft.hotkeys.short_clips = [...draft.hotkeys.short_clips, { keys, secs }];
    newShortKeys = '';
  }

  function removeShortClip(index: number) {
    if (!draft) return;
    draft.hotkeys.short_clips = draft.hotkeys.short_clips.filter((_, i) => i !== index);
  }

  function addCustomGame() {
    if (!draft) return;
    const exe = newGameExe.trim();
    const name = newGameName.trim();
    if (!exe || !name) return;
    draft.games.custom = [...draft.games.custom, { exe, name }];
    newGameExe = '';
    newGameName = '';
  }

  function removeCustomGame(index: number) {
    if (!draft) return;
    draft.games.custom = draft.games.custom.filter((_, i) => i !== index);
  }

  function addExclude() {
    if (!draft) return;
    const exe = newExclude.trim();
    if (!exe || draft.games.exclude.some((x) => x.toLowerCase() === exe.toLowerCase())) return;
    draft.games.exclude = [...draft.games.exclude, exe];
    newExclude = '';
  }

  function removeExclude(index: number) {
    if (!draft) return;
    draft.games.exclude = draft.games.exclude.filter((_, i) => i !== index);
  }

  function discard() {
    if (configState) {
      draft = structuredClone($state.snapshot(configState.config));
    }
  }

  async function save() {
    if (!draft) return;
    saving = true;
    try {
      const payload = structuredClone($state.snapshot(draft));
      // Normalize empty optional folder string to null.
      if (payload.storage.folder !== null && payload.storage.folder.trim() === '') {
        payload.storage.folder = null;
      }
      if (payload.discord.application_id !== null) {
        const trimmed = payload.discord.application_id.trim();
        payload.discord.application_id = trimmed === '' ? null : trimmed;
      }
      await invoke('save_config', { config: payload });
      onSaved(payload);
      onToast(t('settings-saved'), 'success');
    } catch (e) {
      onToast(t('settings-save-error', { error: String(e) }), 'error');
    } finally {
      saving = false;
    }
  }

  async function openConfigFolder() {
    if (!configState) return;
    try {
      await invoke('open_folder', { path: configState.config_path });
    } catch (e) {
      onToast(String(e), 'error');
    }
  }
</script>

<section class="settings" aria-label={t('settings-title')}>
  <header class="settings-header">
    <div>
      <h1>{t('settings-title')}</h1>
      <p class="subtitle">{t('settings-subtitle')}</p>
    </div>
    <div class="header-actions">
      {#if configState}
        <button class="btn btn-ghost" onclick={openConfigFolder}>{t('settings-open-config-folder')}</button>
      {/if}
      {#if dirty}
        <button class="btn" onclick={discard} disabled={saving}>{t('settings-reset')}</button>
      {/if}
      <button class="btn btn-primary" onclick={save} disabled={!dirty || saving}>
        {saving ? t('settings-saving') : t('settings-save')}
      </button>
    </div>
  </header>

  <div class="settings-body">
    <nav class="tabs" aria-label={t('settings-title')}>
      <button class="tab" class:active={tab === 'general'} onclick={() => (tab = 'general')}>{t('settings-tab-general')}</button>
      <button class="tab" class:active={tab === 'capture'} onclick={() => (tab = 'capture')}>{t('settings-tab-capture')}</button>
      <button class="tab" class:active={tab === 'audio'} onclick={() => (tab = 'audio')}>{t('settings-tab-audio')}</button>
      <button class="tab" class:active={tab === 'hotkeys'} onclick={() => (tab = 'hotkeys')}>{t('settings-tab-hotkeys')}</button>
      <button class="tab" class:active={tab === 'games'} onclick={() => (tab = 'games')}>{t('settings-tab-games')}</button>
      <button class="tab" class:active={tab === 'storage'} onclick={() => (tab = 'storage')}>{t('settings-tab-storage')}</button>
    </nav>

    <div class="panel">
      {#if !draft}
        <p class="muted">Loading…</p>
      {:else if tab === 'general'}
        <div class="field-group">
          <div class="field-row">
            <label for="pref-theme">{t('theme-label')}</label>
            <select
              id="pref-theme"
              class="select"
              value={getThemeMode()}
              onchange={(e) => setThemeMode(e.currentTarget.value as ThemeMode)}
            >
              <option value="system">{t('theme-system')}</option>
              <option value="dark">{t('theme-dark')}</option>
              <option value="light">{t('theme-light')}</option>
            </select>
          </div>

          <div class="field-row">
            <label for="pref-lang">{t('language-label')}</label>
            <select
              id="pref-lang"
              class="select"
              value={getLocaleMode()}
              onchange={(e) => setLocaleMode(e.currentTarget.value as LocaleMode)}
            >
              <option value="auto">{t('language-auto')}</option>
              <option value="en">{t('language-en')}</option>
              <option value="fr">{t('language-fr')}</option>
            </select>
          </div>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.startup.at_login} />
            <span>{t('field-startup-login')}</span>
          </label>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.feedback.sound} />
            <span>{t('field-feedback-sound')}</span>
          </label>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.feedback.notification} />
            <span>{t('field-feedback-notification')}</span>
          </label>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.discord.rich_presence} />
            <div>
              <span>{t('field-discord-rpc')}</span>
              <p class="hint">{t('field-discord-rpc-hint')}</p>
            </div>
          </label>

          {#if draft.discord.rich_presence}
            <label class="toggle-row">
              <input type="checkbox" bind:checked={draft.discord.show_game} />
              <span>{t('field-discord-show-game')}</span>
            </label>

            <label class="toggle-row">
              <input type="checkbox" bind:checked={draft.discord.show_clip_count} />
              <span>{t('field-discord-show-clips')}</span>
            </label>

            <div class="field-row">
              <label for="discord-app-id">{t('field-discord-app-id')}</label>
              <input
                id="discord-app-id"
                type="text"
                inputmode="numeric"
                class="input"
                placeholder={t('field-discord-app-id-placeholder')}
                value={draft.discord.application_id ?? ''}
                oninput={(e) => {
                  if (!draft) return;
                  const val = e.currentTarget.value.trim();
                  draft.discord.application_id = val === '' ? null : val;
                }}
              />
            </div>
          {/if}

          <div class="field-row">
            <label for="discord-webhook">{t('field-discord-webhook')}</label>
            <input
              id="discord-webhook"
              type="password"
              autocomplete="off"
              class="input"
              placeholder={webhookSet ? t('field-discord-webhook-set') : 'https://discord.com/api/webhooks/…'}
              bind:value={webhookUrl}
            />
            <button class="btn btn-sm" disabled={!webhookUrl.trim()} onclick={() => saveWebhook(webhookUrl)}>
              {t('field-discord-webhook-save')}
            </button>
            {#if webhookSet}
              <button class="btn btn-sm btn-ghost" onclick={() => saveWebhook('')}>
                {t('field-discord-webhook-remove')}
              </button>
            {/if}
          </div>
          <p class="hint">{t('field-discord-webhook-hint')}</p>
          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.updates.check_automatically} />
            <div>
              <span>{t('field-updates-auto')}</span>
              <p class="hint">{t('update-privacy-note')}</p>
            </div>
          </label>

          <label class="field">
            <span>{t('field-update-channel')}</span>
            <select bind:value={draft.updates.channel}>
              <option value="stable">{t('update-channel-stable')}</option>
              <option value="beta">{t('update-channel-beta')}</option>
            </select>
          </label>

          <div class="update-card">
            <div class="update-top">
              <div>
                <h3>{t('update-section-title')}</h3>
                {#if updateInfo}
                  <p class="hint">{t('update-current-version', { version: updateInfo.current_version })}</p>
                {/if}
              </div>
              <button class="btn btn-sm" onclick={onCheckUpdate} disabled={checkingUpdate}>
                {checkingUpdate ? t('update-checking') : t('update-check-btn')}
              </button>
            </div>

            {#if updateInfo?.available}
              {@const avail = updateInfo.available}
              <div class="update-banner">
                <strong>{t('update-available', { version: avail.version })}</strong>
                <div class="update-actions">
                  <button class="btn btn-sm btn-ghost" onclick={() => openNotes(avail.notes_url)}>
                    {t('update-release-notes')}
                  </button>
                  <button
                    class="btn btn-sm btn-primary"
                    disabled={updateInfo.blocker !== null}
                    onclick={onInstallUpdate}
                  >
                    {t('update-install-btn')}
                  </button>
                </div>
                {#if updateInfo.blocker}
                  <p class="blocker-note" role="status">{blockerText(updateInfo.blocker)}</p>
                {/if}
              </div>
            {:else if updateInfo}
              <p class="hint">{t('update-up-to-date', { version: updateInfo.current_version })}</p>
            {/if}
          </div>

          <div class="field-row">
            <label for="logs-level">{t('field-logs-level')}</label>
            <select id="logs-level" class="select" bind:value={draft.logs.level}>
              <option value="error">Error</option>
              <option value="warn">Warn</option>
              <option value="info">Info</option>
              <option value="debug">Debug</option>
              <option value="trace">Trace</option>
            </select>
          </div>

          <div class="field-row">
            <div>
              <span>{t('field-crashes-title')}</span>
              <p class="hint">{t('field-crashes-hint')}</p>
            </div>
            <button
              class="btn btn-sm"
              onclick={async () => {
                try {
                  await invoke('open_crashes_folder');
                } catch (e) {
                  onToast(String(e), 'error');
                }
              }}
            >
              {t('field-crashes-open')}
            </button>
          </div>
        </div>
      {:else if tab === 'capture'}
        <div class="field-group">
          <div class="field-row">
            <label for="video-res">{t('field-video-resolution')}</label>
            <select
              id="video-res"
              class="select"
              value={currentResolutionKey()}
              onchange={(e) => setResolution(e.currentTarget.value)}
            >
              {#each RESOLUTIONS as res (res.label)}
                <option value={`${res.w}x${res.h}`}>{res.label}</option>
              {/each}
            </select>
          </div>

          <div class="field-row">
            <label for="video-fps">{t('field-video-fps')}</label>
            <select id="video-fps" class="select" bind:value={draft.video.fps}>
              <option value={30}>30 FPS</option>
              <option value={60}>60 FPS</option>
            </select>
          </div>

          <div class="field-row">
            <label for="video-quality">{t('field-video-quality')}</label>
            <select id="video-quality" class="select" bind:value={draft.video.quality}>
              <option value="low">{t('field-quality-low')}</option>
              <option value="medium">{t('field-quality-medium')}</option>
              <option value="high">{t('field-quality-high')}</option>
              <option value="ultra">{t('field-quality-ultra')}</option>
              <option value="custom">{t('field-quality-custom')}</option>
            </select>
          </div>

          <div class="field-row">
            <label for="video-rc">{t('field-video-rate-control')}</label>
            <select id="video-rc" class="select" bind:value={draft.video.rate_control}>
              <option value="vbr">VBR</option>
              <option value="cbr">CBR</option>
              <option value="cqp">CQP</option>
            </select>
          </div>

          {#if draft.video.quality === 'custom'}
            {#if draft.video.rate_control === 'cqp'}
              <div class="field-row">
                <label for="video-qp">{t('field-video-qp')}</label>
                <input id="video-qp" class="input num-input" type="number" min="1" max="51" bind:value={draft.video.qp} />
              </div>
            {:else}
              <div class="field-row">
                <label for="video-bitrate">{t('field-video-bitrate')}</label>
                <input
                  id="video-bitrate"
                  class="input num-input"
                  type="number"
                  min="1000"
                  max="100000"
                  step="500"
                  bind:value={draft.video.bitrate_kbps}
                />
              </div>
            {/if}
          {/if}

          <div class="field-row">
            <label for="capture-monitor">{t('field-capture-monitor')}</label>
            <select
              id="capture-monitor"
              class="select"
              value={draft.capture.monitor ?? ''}
              onchange={(e) => {
                if (!draft) return;
                draft.capture.monitor = e.currentTarget.value || null;
              }}
            >
              <option value="">{t('field-monitor-primary')}</option>
              {#each displays as d (d.name)}
                <option value={d.name}>
                  {d.name} ({d.width}×{d.height}{d.refresh_hz ? ` @ ${d.refresh_hz} Hz` : ''}{d.main ? ' ★' : ''})
                </option>
              {/each}
            </select>
          </div>

          <div class="field-row">
            <label for="capture-backend">{t('field-capture-backend')}</label>
            <select id="capture-backend" class="select" bind:value={draft.capture.backend}>
              <option value="auto">{t('field-backend-auto')}</option>
              <option value="wgc">{t('field-backend-wgc')}</option>
              <option value="dxgi">{t('field-backend-dxgi')}</option>
            </select>
          </div>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.capture.follow_game} />
            <div>
              <span>{t('field-capture-follow-game')}</span>
              <p class="hint">{t('field-capture-follow-game-hint')}</p>
            </div>
          </label>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.capture.cursor} />
            <div>
              <span>{t('field-capture-cursor')}</span>
              <p class="hint">{t('field-capture-cursor-hint')}</p>
            </div>
          </label>
        </div>
      {:else if tab === 'audio'}
        <div class="field-group">
          <div class="field-row">
            <label for="buf-len">{t('field-buffer-length')}</label>
            <input
              id="buf-len"
              class="input num-input"
              type="number"
              min="15"
              max="600"
              bind:value={draft.buffer.length_secs}
            />
          </div>

          <div class="field-row">
            <label for="buf-ram">{t('field-buffer-memory')}</label>
            <input
              id="buf-ram"
              class="input num-input"
              type="number"
              min="64"
              max="8192"
              step="64"
              bind:value={draft.buffer.max_memory_mb}
            />
          </div>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.buffer.only_while_gaming} />
            <div>
              <span>{t('field-buffer-only-gaming')}</span>
              <p class="hint">{t('field-buffer-only-gaming-hint')}</p>
            </div>
          </label>

          <hr class="divider" />

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.audio.system} />
            <span>{t('field-audio-system')}</span>
          </label>

          {#if draft.audio.system}
            <div class="field-row">
              <label for="audio-out-dev">{t('field-audio-output-device')}</label>
              <select
                id="audio-out-dev"
                class="select"
                value={draft.audio.system_device ?? ''}
                onchange={(e) => {
                  if (draft) draft.audio.system_device = e.currentTarget.value || null;
                }}
              >
                <option value="">{t('field-audio-device-default')}</option>
                {#each audioDevices.outputs as dev (dev.id)}
                  <option value={dev.id}>{dev.name}{dev.is_default ? ' ★' : ''}</option>
                {/each}
              </select>
            </div>
          {/if}

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.audio.microphone} />
            <span>{t('field-audio-mic')}</span>
          </label>

          {#if draft.audio.microphone}
            <div class="field-row">
              <label for="audio-in-dev">{t('field-audio-input-device')}</label>
              <select
                id="audio-in-dev"
                class="select"
                value={draft.audio.microphone_device ?? ''}
                onchange={(e) => {
                  if (draft) draft.audio.microphone_device = e.currentTarget.value || null;
                }}
              >
                <option value="">{t('field-audio-device-default')}</option>
                {#each audioDevices.inputs as dev (dev.id)}
                  <option value={dev.id}>{dev.name}{dev.is_default ? ' ★' : ''}</option>
                {/each}
              </select>
            </div>
          {/if}

          <div class="field-row">
            <label for="audio-br">{t('field-audio-bitrate')}</label>
            <select id="audio-br" class="select" bind:value={draft.audio.bitrate_kbps}>
              <option value={96}>96 kb/s</option>
              <option value={128}>128 kb/s</option>
              <option value={160}>160 kb/s</option>
              <option value={192}>192 kb/s</option>
              <option value={256}>256 kb/s</option>
            </select>
          </div>
        </div>
      {:else if tab === 'hotkeys'}
        <div class="field-group">
          <div class="field-row">
            <label for="hk-clip">{t('field-hotkey-clip')}</label>
            <HotkeyRecorder id="hk-clip" bind:value={draft.hotkeys.save_clip} />
          </div>
          <div class="field-row">
            <label for="hk-ss">{t('field-hotkey-screenshot')}</label>
            <HotkeyRecorder id="hk-ss" bind:value={draft.hotkeys.screenshot} />
          </div>
          <div class="field-row">
            <label for="hk-rec">{t('field-hotkey-record')}</label>
            <HotkeyRecorder id="hk-rec" bind:value={draft.hotkeys.record} />
          </div>

          <hr class="divider" />

          <h3>{t('field-hotkey-short-clips')}</h3>
          {#each draft.hotkeys.short_clips as sc, i (i)}
            <div class="list-row">
              <span class="mono">{sc.keys}</span>
              <span class="muted">{sc.secs}s</span>
              <button class="btn btn-sm btn-ghost" onclick={() => removeShortClip(i)}>{t('field-remove')}</button>
            </div>
          {/each}

          <div class="add-row">
            <HotkeyRecorder bind:value={newShortKeys} placeholder={t('field-hotkey-short-keys')} />
            <input
              class="input num-input"
              type="number"
              min="1"
              max={draft.buffer.length_secs}
              bind:value={newShortSecs}
              aria-label={t('field-hotkey-short-secs')}
            />
            <button class="btn btn-sm" onclick={addShortClip} disabled={!newShortKeys.trim()}>
              {t('field-hotkey-short-add')}
            </button>
          </div>
        </div>
      {:else if tab === 'games'}
        <div class="field-group">
          <div>
            <h3>{t('field-games-detected', { count: detectedGames.length })}</h3>
            <p class="hint">{t('field-games-detected-hint')}</p>
          </div>

          {#if detectedGames.length > 0}
            <input
              class="input"
              type="search"
              bind:value={detectedFilter}
              placeholder={t('field-games-detected-search')}
            />
            <div class="detected-list">
              {#each filteredDetectedGames as game (game.dir)}
                <div class="detected-row">
                  {#if game.icon}
                    <img class="detected-icon" src={convertFileSrc(game.icon)} alt="" loading="lazy" />
                  {:else}
                    <span class="detected-badge" aria-hidden="true">{game.name.slice(0, 1).toUpperCase()}</span>
                  {/if}
                  <div class="detected-meta">
                    <span class="detected-name">{game.name}</span>
                    <span class="detected-dir mono muted">{game.dir}</span>
                  </div>
                </div>
              {/each}
            </div>
          {:else}
            <p class="hint">{t('field-games-detected-empty')}</p>
          {/if}

          <hr class="divider" />

          <div>
            <h3>{t('field-games-custom')}</h3>
            <p class="hint">{t('field-games-custom-hint')}</p>
          </div>

          {#each draft.games.custom as game, i (i)}
            <div class="list-row">
              <strong>{game.name}</strong>
              <span class="mono muted">{game.exe}</span>
              <button class="btn btn-sm btn-ghost" onclick={() => removeCustomGame(i)}>{t('field-remove')}</button>
            </div>
          {/each}

          <div class="add-row">
            <input class="input" type="text" bind:value={newGameExe} placeholder={t('field-games-custom-exe')} />
            <input class="input" type="text" bind:value={newGameName} placeholder={t('field-games-custom-name')} />
            <button class="btn btn-sm" onclick={addCustomGame} disabled={!newGameExe.trim() || !newGameName.trim()}>
              {t('field-games-custom-add')}
            </button>
          </div>

          <hr class="divider" />

          <div>
            <h3>{t('field-games-exclude')}</h3>
            <p class="hint">{t('field-games-exclude-hint')}</p>
          </div>

          {#each draft.games.exclude as exe, i (i)}
            <div class="list-row">
              <span class="mono">{exe}</span>
              <button class="btn btn-sm btn-ghost" onclick={() => removeExclude(i)}>{t('field-remove')}</button>
            </div>
          {/each}

          <div class="add-row">
            <input class="input" type="text" bind:value={newExclude} placeholder={t('field-games-exclude-placeholder')} />
            <button class="btn btn-sm" onclick={addExclude} disabled={!newExclude.trim()}>
              {t('field-games-exclude-add')}
            </button>
          </div>
        </div>
      {:else if tab === 'storage'}
        <div class="field-group">
          <div class="field-stack">
            <label for="storage-folder">{t('field-storage-folder')}</label>
            <input
              id="storage-folder"
              class="input"
              type="text"
              value={draft.storage.folder ?? ''}
              placeholder={configState?.default_clips_dir ?? ''}
              oninput={(e) => {
                if (draft) draft.storage.folder = e.currentTarget.value.trim() || null;
              }}
            />
            {#if configState?.default_clips_dir}
              <p class="hint">{t('field-storage-folder-hint', { folder: configState.default_clips_dir })}</p>
            {/if}
          </div>

          <hr class="divider" />

          <div class="field-row">
            <div>
              <label for="ret-days">{t('field-retention-days')}</label>
              <p class="hint">{t('field-retention-days-hint')}</p>
            </div>
            <input
              id="ret-days"
              class="input num-input"
              type="number"
              min="1"
              value={draft.retention.local.delete_after_days ?? ''}
              oninput={(e) => {
                if (!draft) return;
                const v = Number(e.currentTarget.value);
                draft.retention.local.delete_after_days = Number.isFinite(v) && v >= 1 ? Math.round(v) : null;
              }}
            />
          </div>

          <div class="field-row">
            <div>
              <label for="ret-size">{t('field-retention-size')}</label>
              <p class="hint">{t('field-retention-size-hint')}</p>
            </div>
            <input
              id="ret-size"
              class="input num-input"
              type="number"
              min="1"
              value={draft.retention.local.max_size_gb ?? ''}
              oninput={(e) => {
                if (!draft) return;
                const v = Number(e.currentTarget.value);
                draft.retention.local.max_size_gb = Number.isFinite(v) && v >= 1 ? Math.round(v) : null;
              }}
            />
          </div>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.retention.local.keep_favorites} />
            <span>{t('field-retention-favorites')}</span>
          </label>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.retention.local.only_if_synced} />
            <span>{t('field-retention-synced')}</span>
          </label>

          <hr class="divider" />

          <div class="field-stack">
            <span class="section-label">{t('field-sync-title')}</span>
            {#if syncSummary}
              <div class="field-row">
                <p class="hint">
                  {t('field-sync-summary', {
                    queued: syncSummary.queued,
                    uploading: syncSummary.uploading,
                    synced: syncSummary.synced,
                    failed: syncSummary.failed,
                  })}
                </p>
                {#if syncSummary.failed > 0}
                  <button class="btn-secondary" type="button" onclick={retryFailedSync}>
                    {t('field-sync-retry')}
                  </button>
                {/if}
              </div>
            {/if}
          </div>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.storage.sync.pause_while_gaming} />
            <span>{t('field-sync-pause-gaming')}</span>
          </label>

          <div class="field-row">
            <label for="sync-concurrency">{t('field-sync-concurrency')}</label>
            <input
              id="sync-concurrency"
              class="input num-input"
              type="number"
              min="1"
              max="8"
              value={draft.storage.sync.max_concurrent_uploads}
              oninput={(e) => {
                if (!draft) return;
                const v = Number(e.currentTarget.value);
                draft.storage.sync.max_concurrent_uploads = Number.isFinite(v) && v >= 1 ? Math.round(v) : 1;
              }}
            />
          </div>

          <div class="field-row">
            <div>
              <label for="sync-bw">{t('field-sync-bandwidth')}</label>
              <p class="hint">{t('field-sync-bandwidth-hint')}</p>
            </div>
            <input
              id="sync-bw"
              class="input num-input"
              type="number"
              min="100"
              value={draft.storage.sync.bandwidth_limit_kbps ?? ''}
              oninput={(e) => {
                if (!draft) return;
                const v = Number(e.currentTarget.value);
                draft.storage.sync.bandwidth_limit_kbps = Number.isFinite(v) && v >= 1 ? Math.round(v) : null;
              }}
            />
          </div>

          <div class="field-stack">
            <span class="section-label">{t('field-storage-backends')}</span>
            {#if draft.storage.backends.length === 0}
              <p class="hint">{t('field-storage-backends-empty')}</p>
            {:else}
              {#each draft.storage.backends as backend (backend.id)}
                <div class="field-row">
                  <label class="toggle-row">
                    <input type="checkbox" bind:checked={backend.enabled} />
                    <span>{backend.name} ({backend.type} · {backend.id})</span>
                  </label>
                  <button
                    class="btn-secondary"
                    type="button"
                    disabled={testingBackend === backend.id}
                    onclick={() => testBackend(backend.id)}
                  >
                    {t('field-storage-test')}
                  </button>
                </div>
              {/each}
            {/if}
          </div>
        </div>
      {/if}
    </div>
  </div>
</section>

<style>
  .settings {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .settings-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 16px 24px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .settings-header h1 {
    margin: 0;
    font-size: 19px;
    font-weight: 700;
  }

  .subtitle {
    margin: 4px 0 0;
    font-size: 12.5px;
    color: var(--text-secondary);
  }

  .header-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .settings-body {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .tabs {
    width: 210px;
    flex-shrink: 0;
    padding: 16px 12px;
    border-right: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .tab {
    padding: 8px 12px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    text-align: left;
    cursor: pointer;
    font-weight: 500;
  }

  .tab:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .tab.active {
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 600;
  }

  .panel {
    flex: 1;
    overflow-y: auto;
    padding: 20px 28px 36px;
    max-width: 720px;
  }

  .field-group {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .field-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }

  .field-stack {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .toggle-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    cursor: pointer;
  }

  .toggle-row input[type='checkbox'] {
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

  .num-input {
    width: 110px;
    text-align: right;
  }

  .detected-list {
    max-height: 240px;
    overflow-y: auto;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    display: flex;
    flex-direction: column;
  }

  .detected-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .detected-row:last-child {
    border-bottom: 0;
  }

  .detected-icon,
  .detected-badge {
    width: 24px;
    height: 24px;
    border-radius: 5px;
    flex-shrink: 0;
  }

  .detected-icon {
    object-fit: cover;
  }

  .detected-badge {
    display: grid;
    place-items: center;
    background: var(--accent-soft);
    color: var(--accent-hover);
    font-size: 11px;
    font-weight: 700;
  }

  .detected-meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .detected-name {
    font-size: 13px;
    font-weight: 500;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .detected-dir {
    font-size: 11px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mono {
    font-family: ui-monospace, 'Cascadia Mono', monospace;
    font-size: 13px;
  }

  .divider {
    border: 0;
    border-top: 1px solid var(--border-subtle);
    margin: 4px 0;
  }

  h3 {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .list-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 12px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
  }

  .add-row {
    display: flex;
    gap: 8px;
    align-items: center;
  }

  .add-row .input {
    flex: 1;
    min-width: 0;
  }

  .muted {
    color: var(--text-muted);
  }

  .update-card {
    padding: 14px 16px;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .update-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .update-banner {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--accent-soft);
  }

  .update-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .blocker-note {
    margin: 0;
    font-size: 12px;
    color: var(--gold);
  }
</style>
