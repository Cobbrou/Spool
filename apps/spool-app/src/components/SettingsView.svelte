<script module lang="ts">
  import type { AudioDevices as CachedAudioDevices, ProbedDisplay as CachedProbedDisplay } from '../types';

  type CachedDetectedGame = {
    name: string;
    dir: string;
    artwork: string | null;
    custom_artwork: boolean;
  };

  const PROBE_CACHE_TTL_MS = 60_000;
  let cachedDisplays: CachedProbedDisplay[] | null = null;
  let cachedDetectedGames: CachedDetectedGame[] | null = null;
  let cachedAudioDevices: CachedAudioDevices | null = null;
  let probeCachedAt = 0;
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import { convertFileSrc, invoke } from '@tauri-apps/api/core';
  import { getVersion } from '@tauri-apps/api/app';
  import Dropdown from './Dropdown.svelte';
  import GamepadRecorder from './GamepadRecorder.svelte';
  import HotkeyRecorder from './HotkeyRecorder.svelte';
  import StorageBackends from './StorageBackends.svelte';
  import Button from './ui/Button.svelte';
  import ProximityList from './ui/ProximityList.svelte';
  import { getLocaleMode, setLocaleMode, t, type LocaleMode } from '../i18n.svelte';
  import { cn } from '../lib/cn';
  import { getThemeMode, setThemeMode } from '../theme.svelte';
  import type {
    AudioDevices,
    Config,
    ConfigState,
    InstallBlocker,
    ProbeReport,
    ProbedDisplay,
    QueueSummary,
    UpdateCheckResult,
  } from '../types';

  type Tab = 'general' | 'capture' | 'audio' | 'hotkeys' | 'games' | 'storage';

  const RESOLUTIONS = [
    { label: '1280 × 720 (720p)', value: '1280x720' },
    { label: '1920 × 1080 (1080p)', value: '1920x1080' },
    { label: '2560 × 1440 (1440p)', value: '2560x1440' },
    { label: '3840 × 2160 (4K)', value: '3840x2160' },
  ];
  const FPS = [30, 60, 120, 144, 240].map((v) => ({ value: v, label: `${v} FPS` }));
  const RATE_CONTROLS = (['vbr', 'cbr', 'cqp'] as const).map((v) => ({ value: v, label: v.toUpperCase() }));
  const LOG_LEVELS = (['error', 'warn', 'info', 'debug', 'trace'] as const).map((v) => ({
    value: v,
    label: v[0].toUpperCase() + v.slice(1),
  }));
  const AUDIO_BITRATES = [96, 128, 160, 192, 256].map((v) => ({ value: v, label: `${v} kb/s` }));

  const overlayPositionOptions = $derived([
    { value: 'top-right' as const, label: t('overlay-pos-top-right') },
    { value: 'top-left' as const, label: t('overlay-pos-top-left') },
    { value: 'bottom-right' as const, label: t('overlay-pos-bottom-right') },
    { value: 'bottom-left' as const, label: t('overlay-pos-bottom-left') },
  ]);
  const idlePauseOptions = $derived([
    { value: 0, label: t('field-buffer-idle-off') },
    { value: 60, label: '1 min' },
    { value: 300, label: '5 min' },
    { value: 600, label: '10 min' },
    { value: 900, label: '15 min' },
    { value: 1800, label: '30 min' },
  ]);
  const afterSecsOptions = $derived([
    { value: 0, label: t('field-buffer-after-off') },
    { value: 5, label: '+5 s' },
    { value: 10, label: '+10 s' },
    { value: 15, label: '+15 s' },
    { value: 30, label: '+30 s' },
    { value: 60, label: '+60 s' },
  ]);

  let {
    configState,
    updateInfo,
    checkingUpdate,
    onSaved,
    onCheckUpdate,
    onInstallUpdate,
    onOpenWizard,
    onToast,
  }: {
    configState: ConfigState | null;
    updateInfo: UpdateCheckResult | null;
    checkingUpdate: boolean;
    onSaved: (config: Config) => void;
    onCheckUpdate: () => void;
    onInstallUpdate: () => void;
    onOpenWizard: () => void;
    onToast: (text: string, tone?: 'info' | 'success' | 'error') => void;
  } = $props();

  interface DetectedGame {
    name: string;
    dir: string;
    steam_app_id: number | null;
    icon: string | null;
  }

  let displays = $state<ProbedDisplay[]>(cachedDisplays ?? []);
  let audioDevices = $state<AudioDevices>(cachedAudioDevices ?? { outputs: [], inputs: [] });
  let detectedGames = $state<DetectedGame[]>(cachedDetectedGames ?? []);
  let detectedFilter = $state('');
  let syncSummary = $state<QueueSummary | null>(null);
  let webhookSet = $state(false);
  let webhookUrl = $state('');
  // Spool's own version, shown whether or not updates were checked.
  let appVersion = $state<string | null>(null);

  const filteredDetectedGames = $derived.by(() => {
    const q = detectedFilter.trim().toLowerCase();
    if (!q) return detectedGames;
    return detectedGames.filter((g) => g.name.toLowerCase().includes(q) || g.dir.toLowerCase().includes(q));
  });

  onMount(async () => {
    getVersion().then((v) => (appVersion = v), () => {});
    const cacheFresh =
      cachedDisplays !== null &&
      cachedDetectedGames !== null &&
      cachedAudioDevices !== null &&
      Date.now() - probeCachedAt < PROBE_CACHE_TTL_MS;

    const [probeRes, gamesRes, audioRes, syncRes, webhookRes] = await Promise.allSettled([
      cacheFresh ? Promise.resolve<ProbeReport | null>(null) : invoke<ProbeReport>('probe_capabilities'),
      cacheFresh ? Promise.resolve<DetectedGame[] | null>(null) : invoke<DetectedGame[]>('detected_games'),
      cacheFresh ? Promise.resolve<AudioDevices | null>(null) : invoke<AudioDevices>('list_audio_devices'),
      invoke<QueueSummary>('sync_status'),
      invoke<boolean>('discord_webhook_set'),
    ]);

    if (!cacheFresh) {
      if (probeRes.status === 'fulfilled' && probeRes.value) {
        displays = probeRes.value.adapters.flatMap((a) => a.displays);
        cachedDisplays = displays;
      }
      if (gamesRes.status === 'fulfilled' && gamesRes.value) {
        detectedGames = gamesRes.value;
        cachedDetectedGames = detectedGames;
      }
      if (audioRes.status === 'fulfilled' && audioRes.value) {
        audioDevices = audioRes.value;
        cachedAudioDevices = audioDevices;
      }
      if (cachedDisplays !== null && cachedDetectedGames !== null && cachedAudioDevices !== null) {
        probeCachedAt = Date.now();
      }
    }
    if (syncRes.status === 'fulfilled') {
      syncSummary = syncRes.value;
    }
    if (webhookRes.status === 'fulfilled') {
      webhookSet = webhookRes.value;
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
  const channelOptions = $derived([
    { value: 'stable' as const, label: t('update-channel-stable') },
    { value: 'beta' as const, label: t('update-channel-beta') },
  ]);
  const qualityOptions = $derived(
    (['low', 'medium', 'high', 'ultra', 'custom'] as const).map((v) => ({ value: v, label: t(`field-quality-${v}`) })),
  );
  const codecOptions = $derived(
    (['h264', 'hevc', 'av1'] as const).map((v) => ({ value: v, label: t(`field-codec-${v}`) })),
  );
  const compressionCodecOptions = $derived(
    (['hevc', 'av1'] as const).map((v) => ({ value: v, label: t(`field-codec-${v}`) })),
  );
  const compressionQualityOptions = $derived(
    (['low', 'medium', 'high', 'ultra'] as const).map((v) => ({ value: v, label: t(`field-quality-${v}`) })),
  );

  const bufferModeOptions = $derived([
    { value: 'ram' as const, label: t('field-buffer-mode-ram') },
    { value: 'disk' as const, label: t('field-buffer-mode-disk') },
  ]);
  const backendOptions = $derived(
    (['auto', 'wgc', 'dxgi'] as const).map((v) => ({ value: v, label: t(`field-backend-${v}`) })),
  );
  // '' is Windows' own choice; null in the config.
  const monitorOptions = $derived([
    { value: '', label: t('field-monitor-primary') },
    ...displays.map((d) => ({
      value: d.name,
      label:
        `${d.name} (${d.width} × ${d.height}${d.refresh_hz ? ` @ ${d.refresh_hz} Hz` : ''})` +
        (d.main ? ` · ${t('field-monitor-main')}` : ''),
    })),
  ]);
  const deviceOptions = (devices: AudioDevices['outputs']) => [
    { value: '', label: t('field-audio-device-default') },
    ...devices.map((d) => ({
      value: d.id,
      label: d.is_default ? `${d.name} · ${t('field-device-default')}` : d.name,
    })),
  ];

  let tab = $state<Tab>('general');
  let draft = $state<Config | null>(null);
  let saving = $state(false);
  let newShortKeys = $state('');
  let newShortSecs = $state(15);
  let newGameExe = $state('');
  let newGameName = $state('');
  let newExclude = $state('');
  let pendingAddedStorageIds: string[] = [];

  const resolutionOptions = $derived.by(() => {
    if (!draft) return RESOLUTIONS;
    const key = `${draft.video.width}x${draft.video.height}`;
    if (RESOLUTIONS.some((r) => r.value === key)) return RESOLUTIONS;
    return [...RESOLUTIONS, { value: key, label: `${draft.video.width} × ${draft.video.height}` }];
  });

  const fpsOptions = $derived.by(() => {
    if (!draft) return FPS;
    if (FPS.some((f) => f.value === draft!.video.fps)) return FPS;
    return [...FPS, { value: draft.video.fps, label: `${draft.video.fps} FPS` }];
  });

  function cleanupUnsavedStorageSecrets() {
    for (const id of pendingAddedStorageIds) {
      invoke('storage_logout', { backendId: id }).catch(() => {});
    }
    pendingAddedStorageIds = [];
  }

  $effect(() => () => {
    cleanupUnsavedStorageSecrets();
  });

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
    const raw = Number(newShortSecs);
    const secs = Math.max(1, Math.min(draft.buffer.length_secs, Number.isFinite(raw) && raw >= 1 ? Math.round(raw) : 15));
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
    cleanupUnsavedStorageSecrets();
    if (configState) {
      draft = structuredClone($state.snapshot(configState.config));
    }
  }

  async function save(options?: { silent?: boolean }): Promise<boolean> {
    if (!draft) return false;
    saving = true;
    try {
      const payload = structuredClone($state.snapshot(draft));
      // Guard cleared numeric inputs so NaN/null never reaches Rust serde.
      if (!Number.isFinite(payload.video.qp) || payload.video.qp < 1) {
        payload.video.qp = configState?.config.video.qp ?? 23;
      }
      if (!Number.isFinite(payload.video.bitrate_kbps) || payload.video.bitrate_kbps < 100) {
        payload.video.bitrate_kbps = configState?.config.video.bitrate_kbps ?? 15000;
      }
      // Normalize empty optional folder strings to null.
      if (payload.storage.folder !== null && payload.storage.folder.trim() === '') {
        payload.storage.folder = null;
      }
      if (payload.buffer.disk_dir !== null && payload.buffer.disk_dir.trim() === '') {
        payload.buffer.disk_dir = null;
      }
      if (payload.buffer.mode === 'ram' && payload.buffer.length_secs > 600) {
        payload.buffer.length_secs = 600;
      }
      if (payload.discord.application_id !== null) {
        const trimmed = payload.discord.application_id.trim();
        payload.discord.application_id = trimmed === '' ? null : trimmed;
      }
      await invoke('save_config', { config: payload });
      // Removed storage: its credentials leave the OS keychain too (PRV-03).
      const kept = new Set(payload.storage.backends.map((b) => b.id));
      for (const backend of configState?.config.storage.backends ?? []) {
        if (!kept.has(backend.id)) invoke('storage_logout', { backendId: backend.id }).catch(() => {});
      }
      for (const id of pendingAddedStorageIds) {
        if (!kept.has(id)) invoke('storage_logout', { backendId: id }).catch(() => {});
      }
      pendingAddedStorageIds = [];
      onSaved(payload);
      if (!options?.silent) {
        onToast(t('settings-saved'), 'success');
      }
      return true;
    } catch (e) {
      onToast(t('settings-save-error', { error: String(e) }), 'error');
      return false;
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

<section class="flex h-full min-w-0 flex-1 flex-col bg-canvas" aria-label={t('settings-title')}>
  <header class="flex shrink-0 items-center justify-between gap-4 border-b border-subtle bg-surface px-6 py-3.5">
    <div class="flex flex-col gap-0.5">
      <h1 class="m-0 text-lg font-semibold tracking-tight text-foreground">{t('settings-title')}</h1>
      <p class="m-0 text-xs text-secondary">{t('settings-subtitle')}</p>
    </div>
    <div class="flex items-center gap-2">
      {#if configState}
        <Button variant="ghost" size="sm" onclick={openConfigFolder}>{t('settings-open-config-folder')}</Button>
      {/if}
      {#if dirty}
        <Button variant="default" size="sm" onclick={discard} disabled={saving}>{t('settings-reset')}</Button>
      {/if}
      <Button variant="primary" size="sm" onclick={() => save()} disabled={!dirty || saving}>
        {saving ? t('settings-saving') : t('settings-save')}
      </Button>
    </div>
  </header>

  <div class="flex min-h-0 flex-1">
    <div
      class="w-52 shrink-0 border-r border-subtle bg-surface px-2.5 py-3 select-none"
      role="tablist"
      aria-label={t('settings-title')}
    >
      <ProximityList>
        {#each [
          { id: 'general' as const, label: t('settings-tab-general') },
          { id: 'capture' as const, label: t('settings-tab-capture') },
          { id: 'audio' as const, label: t('settings-tab-audio') },
          { id: 'hotkeys' as const, label: t('settings-tab-hotkeys') },
          { id: 'games' as const, label: t('settings-tab-games') },
          { id: 'storage' as const, label: t('settings-tab-storage') },
        ] as item (item.id)}
          <button
            type="button"
            data-proximity-item
            class={cn(
              'relative z-10 flex min-h-8 w-full cursor-pointer items-center rounded-md px-2.5 py-1.5 text-left text-sm transition-colors duration-150 ease-fluid',
              tab === item.id
                ? 'bg-elevated font-medium text-foreground shadow-surface'
                : 'text-secondary hover:text-foreground',
            )}
            role="tab"
            aria-selected={tab === item.id}
            onclick={() => (tab = item.id)}
          >
            {#if tab === item.id}
              <span class="absolute left-0 top-1.5 bottom-1.5 w-0.5 rounded-r-full bg-accent" aria-hidden="true"></span>
            {/if}
            <span>{item.label}</span>
          </button>
        {/each}
      </ProximityList>
    </div>

    <div class="max-w-3xl flex-1 overflow-y-auto px-7 pt-5 pb-10" role="tabpanel">
      {#if !draft}
        <p class="muted">{t('settings-loading')}</p>
      {:else if tab === 'general'}
        <div class="field-group">
          <div class="field-row">
            <label for="pref-theme">{t('theme-label')}</label>
            <Dropdown id="pref-theme" value={getThemeMode()} options={themeOptions} onchange={setThemeMode} />
          </div>

          <div class="field-row">
            <label for="pref-lang">{t('language-label')}</label>
            <Dropdown
              id="pref-lang"
              value={getLocaleMode()}
              options={languageOptions}
              onchange={(mode: LocaleMode) => setLocaleMode(mode)}
            />
          </div>

          <div class="field-row">
            <div>
              <span>{t('nav-setup-wizard')}</span>
              <p class="hint">{t('settings-wizard-hint')}</p>
            </div>
            <button class="btn btn-sm" onclick={onOpenWizard}>{t('nav-setup-wizard')}</button>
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
            <input type="checkbox" bind:checked={draft.feedback.overlay} />
            <div>
              <span>{t('field-feedback-overlay')}</span>
              <p class="hint">{t('field-feedback-overlay-hint')}</p>
            </div>
          </label>

          {#if draft.feedback.overlay}
            <div class="field-row">
              <label for="feedback-overlay-pos">{t('field-feedback-overlay-position')}</label>
              <Dropdown
                id="feedback-overlay-pos"
                bind:value={draft.feedback.overlay_position}
                options={overlayPositionOptions}
              />
            </div>
          {/if}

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

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.api.enabled} />
            <div>
              <span>{t('field-api-enabled')}</span>
              <p class="hint">{t('field-api-enabled-hint')}</p>
            </div>
          </label>

          {#if draft.api.enabled}
            <div class="field-row">
              <label for="api-port">{t('field-api-port')}</label>
              <input
                id="api-port"
                class="input num-input"
                type="number"
                min="1024"
                max="65535"
                step="1"
                bind:value={draft.api.port}
              />
            </div>
            <p class="hint mono">http://127.0.0.1:{draft.api.port}/v1/status</p>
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

          <div class="field-row">
            <label for="update-channel">{t('field-update-channel')}</label>
            <Dropdown id="update-channel" bind:value={draft.updates.channel} options={channelOptions} />
          </div>

          <div class="update-card">
            <div class="update-top">
              <div>
                <h3>{t('update-section-title')}</h3>
                {#if appVersion}
                  <p class="hint">{t('update-current-version', { version: appVersion })}</p>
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
            <Dropdown id="logs-level" bind:value={draft.logs.level} options={LOG_LEVELS} />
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
            <Dropdown
              id="video-res"
              mono
              value={currentResolutionKey()}
              options={resolutionOptions}
              onchange={setResolution}
            />
          </div>

          <div class="field-row">
            <label for="video-fps">{t('field-video-fps')}</label>
            <Dropdown id="video-fps" mono bind:value={draft.video.fps} options={fpsOptions} />
          </div>

          <div class="field-row">
            <label for="video-codec">{t('field-video-codec')}</label>
            <Dropdown id="video-codec" bind:value={draft.video.codec} options={codecOptions} />
          </div>
          <p class="hint">{t('field-video-codec-hint')}</p>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.video.hdr} />
            <div>
              <span>{t('field-video-hdr')}</span>
              <p class="hint">{t('field-video-hdr-hint')}</p>
            </div>
          </label>

          <div class="field-row">
            <label for="video-quality">{t('field-video-quality')}</label>
            <Dropdown id="video-quality" bind:value={draft.video.quality} options={qualityOptions} />
          </div>

          <div class="field-row">
            <label for="video-rc">{t('field-video-rate-control')}</label>
            <Dropdown id="video-rc" mono bind:value={draft.video.rate_control} options={RATE_CONTROLS} />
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
            <Dropdown
              id="capture-monitor"
              value={draft.capture.monitor ?? ''}
              options={monitorOptions}
              onchange={(name) => {
                if (draft) draft.capture.monitor = name || null;
              }}
            />
          </div>

          <div class="field-row">
            <label for="capture-backend">{t('field-capture-backend')}</label>
            <Dropdown id="capture-backend" bind:value={draft.capture.backend} options={backendOptions} />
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
            <label for="buf-mode">{t('field-buffer-mode')}</label>
            <Dropdown
              id="buf-mode"
              value={draft.buffer.mode}
              options={bufferModeOptions}
              onchange={(mode) => {
                if (!draft) return;
                draft.buffer.mode = mode;
                if (mode === 'ram' && draft.buffer.length_secs > 600) {
                  draft.buffer.length_secs = 600;
                }
              }}
            />
          </div>
          <p class="hint">{t('field-buffer-mode-hint')}</p>

          <div class="field-row">
            <label for="buf-len">{t('field-buffer-length')}</label>
            <input
              id="buf-len"
              class="input num-input"
              type="number"
              min="15"
              max={draft.buffer.mode === 'disk' ? 7200 : 600}
              bind:value={draft.buffer.length_secs}
            />
          </div>

          {#if draft.buffer.mode === 'disk'}
            <div class="field-row">
              <label for="buf-disk-mb">{t('field-buffer-max-disk')}</label>
              <input
                id="buf-disk-mb"
                class="input num-input"
                type="number"
                min="256"
                max="65536"
                step="256"
                bind:value={draft.buffer.max_disk_mb}
              />
            </div>

            <div class="field-row">
              <label for="buf-seg-secs">{t('field-buffer-segment-secs')}</label>
              <input
                id="buf-seg-secs"
                class="input num-input"
                type="number"
                min="5"
                max="120"
                bind:value={draft.buffer.segment_secs}
              />
            </div>

            <div class="field-row">
              <label for="buf-disk-dir">{t('field-buffer-disk-dir')}</label>
              <input
                id="buf-disk-dir"
                class="input"
                type="text"
                placeholder={t('field-buffer-disk-dir-placeholder')}
                value={draft.buffer.disk_dir ?? ''}
                oninput={(e) => {
                  if (draft) draft.buffer.disk_dir = e.currentTarget.value || null;
                }}
              />
            </div>
          {:else}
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
          {/if}

          <div class="field-row">
            <label for="buf-after">{t('field-buffer-after')}</label>
            <Dropdown
              id="buf-after"
              mono
              bind:value={draft.buffer.after_secs}
              options={afterSecsOptions}
            />
          </div>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.buffer.only_while_gaming} />
            <div>
              <span>{t('field-buffer-only-gaming')}</span>
              <p class="hint">{t('field-buffer-only-gaming-hint')}</p>
            </div>
          </label>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.buffer.pause_on_lock} />
            <span>{t('field-buffer-pause-lock')}</span>
          </label>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.buffer.pause_when_minimized} />
            <span>{t('field-buffer-pause-minimized')}</span>
          </label>

          <div class="field-row">
            <label for="buf-idle">{t('field-buffer-pause-idle')}</label>
            <Dropdown
              id="buf-idle"
              mono
              value={draft.buffer.pause_after_idle_secs ?? 0}
              options={idlePauseOptions}
              onchange={(v) => {
                if (draft) draft.buffer.pause_after_idle_secs = v > 0 ? v : null;
              }}
            />
          </div>

          <hr class="divider" />

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.audio.system} />
            <span>{t('field-audio-system')}</span>
          </label>

          {#if draft.audio.system}
            <div class="field-row">
              <label for="audio-sys-mode">{t('field-audio-system-mode')}</label>
              <Dropdown
                id="audio-sys-mode"
                value={draft.audio.system_mode ?? 'all'}
                options={[
                  { label: t('field-audio-mode-all'), value: 'all' },
                  { label: t('field-audio-mode-game'), value: 'game_only' },
                  { label: t('field-audio-mode-exclude'), value: 'exclude_app' },
                ]}
                onchange={(mode) => {
                  if (draft) draft.audio.system_mode = mode as 'all' | 'game_only' | 'exclude_app';
                }}
              />
            </div>
            {#if draft.audio.system_mode === 'exclude_app'}
              <div class="field-row">
                <label for="audio-exclude-app">{t('field-audio-exclude-app')}</label>
                <input
                  id="audio-exclude-app"
                  class="input mono"
                  type="text"
                  value={draft.audio.exclude_app ?? ''}
                  placeholder="Discord.exe"
                  oninput={(e) => {
                    if (draft) draft.audio.exclude_app = e.currentTarget.value.trim() || null;
                  }}
                />
              </div>
            {/if}
            {#if (draft.audio.system_mode ?? 'all') === 'all'}
              <div class="field-row">
                <label for="audio-out-dev">{t('field-audio-output-device')}</label>
                <Dropdown
                  id="audio-out-dev"
                  value={draft.audio.system_device ?? ''}
                  options={deviceOptions(audioDevices.outputs)}
                  onchange={(id) => {
                    if (draft) draft.audio.system_device = id || null;
                  }}
                />
              </div>
            {/if}
            <div class="field-row">
              <label for="audio-sys-vol">{t('field-audio-system-volume')}</label>
              <div class="volume-control">
                <input
                  id="audio-sys-vol"
                  type="range"
                  min="0"
                  max="200"
                  step="5"
                  value={Math.round((draft.audio.system_volume ?? 1) * 100)}
                  oninput={(e) => {
                    if (draft) draft.audio.system_volume = Number(e.currentTarget.value) / 100;
                  }}
                />
                <span class="mono volume-value">{Math.round((draft.audio.system_volume ?? 1) * 100)}%</span>
              </div>
            </div>
          {/if}

          <div class="field-row">
            <div>
              <label for="audio-voice-app">{t('field-audio-voice-app')}</label>
              <p class="hint">{t('field-audio-voice-app-hint')}</p>
            </div>
            <input
              id="audio-voice-app"
              class="input mono"
              type="text"
              value={draft.audio.voice_app ?? ''}
              placeholder="Discord.exe"
              oninput={(e) => {
                if (draft) draft.audio.voice_app = e.currentTarget.value.trim() || null;
              }}
            />
          </div>
          {#if draft.audio.voice_app}
            <div class="field-row">
              <label for="audio-voice-vol">{t('field-audio-voice-volume')}</label>
              <div class="volume-control">
                <input
                  id="audio-voice-vol"
                  type="range"
                  min="0"
                  max="200"
                  step="5"
                  value={Math.round((draft.audio.voice_volume ?? 1) * 100)}
                  oninput={(e) => {
                    if (draft) draft.audio.voice_volume = Number(e.currentTarget.value) / 100;
                  }}
                />
                <span class="mono volume-value">{Math.round((draft.audio.voice_volume ?? 1) * 100)}%</span>
              </div>
            </div>
          {/if}

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.audio.microphone} />
            <span>{t('field-audio-mic')}</span>
          </label>

          {#if draft.audio.microphone}
            <div class="field-row">
              <label for="audio-in-dev">{t('field-audio-input-device')}</label>
              <Dropdown
                id="audio-in-dev"
                value={draft.audio.microphone_device ?? ''}
                options={deviceOptions(audioDevices.inputs)}
                onchange={(id) => {
                  if (draft) draft.audio.microphone_device = id || null;
                }}
              />
            </div>
            <div class="field-row">
              <label for="audio-mic-vol">{t('field-audio-mic-volume')}</label>
              <div class="volume-control">
                <input
                  id="audio-mic-vol"
                  type="range"
                  min="0"
                  max="200"
                  step="5"
                  value={Math.round((draft.audio.microphone_volume ?? 1) * 100)}
                  oninput={(e) => {
                    if (draft) draft.audio.microphone_volume = Number(e.currentTarget.value) / 100;
                  }}
                />
                <span class="mono volume-value">{Math.round((draft.audio.microphone_volume ?? 1) * 100)}%</span>
              </div>
            </div>
          {/if}

          <div class="field-row">
            <label for="audio-br">{t('field-audio-bitrate')}</label>
            <Dropdown id="audio-br" mono bind:value={draft.audio.bitrate_kbps} options={AUDIO_BITRATES} />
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
          <div class="field-row">
            <label for="hk-mic">{t('field-hotkey-mic-mute')}</label>
            <div class="inline-controls">
              {#if draft.hotkeys.mic_mute}
                <button class="btn btn-sm btn-ghost" onclick={() => (draft.hotkeys.mic_mute = '')}>{t('field-remove')}</button>
              {/if}
              <HotkeyRecorder id="hk-mic" bind:value={draft.hotkeys.mic_mute} placeholder={t('field-hotkey-none')} />
            </div>
          </div>
          <div class="field-row">
            <label for="hk-mark">{t('field-hotkey-mark')}</label>
            <div class="inline-controls">
              {#if draft.hotkeys.mark}
                <button class="btn btn-sm btn-ghost" onclick={() => (draft.hotkeys.mark = '')}>{t('field-remove')}</button>
              {/if}
              <HotkeyRecorder id="hk-mark" bind:value={draft.hotkeys.mark} placeholder={t('field-hotkey-none')} />
            </div>
          </div>

          <hr class="divider" />

          <h3>{t('field-hotkey-short-clips')}</h3>
          {#each draft.hotkeys.short_clips as sc, i (i)}
            <div class="list-row">
              <span class="mono">{sc.keys}</span>
              <span class="muted mono">{sc.secs}s</span>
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

          <hr class="divider" />

          <div>
            <h3>{t('field-gamepad-title')}</h3>
            <p class="hint">{t('field-gamepad-hint')}</p>
          </div>
          <div class="field-row">
            <label for="gp-clip">{t('field-hotkey-clip')}</label>
            <div class="inline-controls">
              {#if draft.hotkeys.gamepad_save_clip}
                <button class="btn btn-sm btn-ghost" onclick={() => (draft.hotkeys.gamepad_save_clip = '')}>{t('field-remove')}</button>
              {/if}
              <GamepadRecorder id="gp-clip" bind:value={draft.hotkeys.gamepad_save_clip} placeholder={t('field-hotkey-none')} />
            </div>
          </div>
          <div class="field-row">
            <label for="gp-ss">{t('field-hotkey-screenshot')}</label>
            <div class="inline-controls">
              {#if draft.hotkeys.gamepad_screenshot}
                <button class="btn btn-sm btn-ghost" onclick={() => (draft.hotkeys.gamepad_screenshot = '')}>{t('field-remove')}</button>
              {/if}
              <GamepadRecorder id="gp-ss" bind:value={draft.hotkeys.gamepad_screenshot} placeholder={t('field-hotkey-none')} />
            </div>
          </div>
          <div class="field-row">
            <label for="gp-rec">{t('field-hotkey-record')}</label>
            <div class="inline-controls">
              {#if draft.hotkeys.gamepad_record}
                <button class="btn btn-sm btn-ghost" onclick={() => (draft.hotkeys.gamepad_record = '')}>{t('field-remove')}</button>
              {/if}
              <GamepadRecorder id="gp-rec" bind:value={draft.hotkeys.gamepad_record} placeholder={t('field-hotkey-none')} />
            </div>
          </div>
          <div class="field-row">
            <label for="gp-mic">{t('field-hotkey-mic-mute')}</label>
            <div class="inline-controls">
              {#if draft.hotkeys.gamepad_mic_mute}
                <button class="btn btn-sm btn-ghost" onclick={() => (draft.hotkeys.gamepad_mic_mute = '')}>{t('field-remove')}</button>
              {/if}
              <GamepadRecorder id="gp-mic" bind:value={draft.hotkeys.gamepad_mic_mute} placeholder={t('field-hotkey-none')} />
            </div>
          </div>
          <div class="field-row">
            <label for="gp-mark">{t('field-hotkey-mark')}</label>
            <div class="inline-controls">
              {#if draft.hotkeys.gamepad_mark}
                <button class="btn btn-sm btn-ghost" onclick={() => (draft.hotkeys.gamepad_mark = '')}>{t('field-remove')}</button>
              {/if}
              <GamepadRecorder id="gp-mark" bind:value={draft.hotkeys.gamepad_mark} placeholder={t('field-hotkey-none')} />
            </div>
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
              {#each filteredDetectedGames as game, idx (`${game.name}:${game.dir}:${idx}`)}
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
            <span class="label-caps">{t('field-compression-title')}</span>
            <p class="hint">{t('field-compression-hint')}</p>
          </div>

          <label class="toggle-row">
            <input type="checkbox" bind:checked={draft.compression.enabled} />
            <span>{t('field-compression-enabled')}</span>
          </label>

          {#if draft.compression.enabled}
            <div class="field-row">
              <label for="comp-codec">{t('field-compression-codec')}</label>
              <Dropdown id="comp-codec" bind:value={draft.compression.codec} options={compressionCodecOptions} />
            </div>

            <div class="field-row">
              <label for="comp-quality">{t('field-compression-quality')}</label>
              <Dropdown id="comp-quality" bind:value={draft.compression.quality} options={compressionQualityOptions} />
            </div>

            <div class="field-row">
              <div>
                <label for="comp-hours">{t('field-compression-after-hours')}</label>
                <p class="hint">{t('field-compression-after-hours-hint')}</p>
              </div>
              <input
                id="comp-hours"
                class="input num-input"
                type="number"
                min="0"
                value={draft.compression.after_hours}
                oninput={(e) => {
                  if (!draft) return;
                  const v = Number(e.currentTarget.value);
                  draft.compression.after_hours = Number.isFinite(v) && v >= 0 ? Math.round(v) : 0;
                }}
              />
            </div>

            <label class="toggle-row">
              <input type="checkbox" bind:checked={draft.compression.pause_while_gaming} />
              <span>{t('field-compression-pause-gaming')}</span>
            </label>

            <label class="toggle-row">
              <input type="checkbox" bind:checked={draft.compression.skip_favorites} />
              <span>{t('field-compression-skip-favorites')}</span>
            </label>
          {/if}

          <hr class="divider" />

          <div class="field-stack">
            <span class="label-caps">{t('field-sync-title')}</span>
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
                  <button class="btn btn-sm" type="button" onclick={retryFailedSync}>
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

          <StorageBackends
            bind:storage={draft.storage}
            {onToast}
            onAddedId={async (id) => {
              pendingAddedStorageIds = [...pendingAddedStorageIds, id];
              return save({ silent: true });
            }}
          />
        </div>
      {/if}
    </div>
  </div>
</section>

<style>
  .field-group {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .field-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 8px 12px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
  }

  .inline-controls {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .field-stack {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .toggle-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 8px 12px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    cursor: pointer;
    transition: border-color 140ms var(--ease-fluid), background-color 140ms var(--ease-fluid);
  }

  .toggle-row:hover {
    border-color: var(--border-strong);
    background: var(--bg-elevated);
  }

  .toggle-row input[type='checkbox'] {
    margin-top: 2px;
    width: 15px;
    height: 15px;
    accent-color: var(--accent);
    cursor: pointer;
  }

  .hint {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .num-input {
    width: 110px;
    text-align: right;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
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
    transition: background-color 120ms var(--ease-fluid);
  }

  .detected-row:hover {
    background: var(--bg-elevated);
  }

  .detected-row:last-child {
    border-bottom: 0;
  }

  .detected-icon,
  .detected-badge {
    width: 24px;
    height: 24px;
    border-radius: var(--radius-xs);
    flex-shrink: 0;
  }

  .detected-icon {
    object-fit: cover;
  }

  .detected-badge {
    display: grid;
    place-items: center;
    background: var(--accent-soft);
    border: 1px solid var(--accent-border);
    color: var(--accent);
    font-family: var(--font-mono);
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

  .divider {
    border: 0;
    border-top: 1px solid var(--border-subtle);
    margin: 4px 0;
  }

  h3 {
    margin: 6px 0 0;
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--text-secondary);
  }

  .list-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 12px;
    border-radius: var(--radius-md);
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
    color: var(--text-secondary);
  }

  .update-card {
    padding: 14px 16px;
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-surface);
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
    border: 1px solid var(--accent-border);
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
    color: var(--text-primary);
  }

  .volume-control {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 210px;
  }

  .volume-control input[type='range'] {
    flex: 1;
    accent-color: var(--accent);
    cursor: pointer;
  }

  .volume-value {
    width: 44px;
    text-align: right;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    font-size: 12px;
    color: var(--text-secondary);
  }
</style>
