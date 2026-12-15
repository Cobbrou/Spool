<script lang="ts">
  // The window's own title bar (UX-17): the window has no native decorations.
  // Every non-interactive element carries data-tauri-drag-region, since Tauri
  // only drags from the element under the pointer.
  import Camera from '@lucide/svelte/icons/camera';
  import Circle from '@lucide/svelte/icons/circle';
  import Clapperboard from '@lucide/svelte/icons/clapperboard';
  import Copy from '@lucide/svelte/icons/copy';
  import Minus from '@lucide/svelte/icons/minus';
  import Search from '@lucide/svelte/icons/search';
  import Square from '@lucide/svelte/icons/square';
  import X from '@lucide/svelte/icons/x';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { onMount } from 'svelte';
  // The file, not a data: URL, which the CSP refuses.
  import logo from '../../../../assets/logo/spool-ring-write-head-64px.png?no-inline';
  import { t } from '../i18n.svelte';
  import type { Config, DaemonInfo } from '../types';

  type DaemonAction = 'save_clip' | 'save_screenshot' | 'start_recording' | 'stop_recording';

  let {
    config,
    daemon,
    busyAction,
    search,
    searchInput = $bindable<HTMLInputElement | undefined>(undefined),
    onSearchChange,
    onDaemonAction,
    onStartDaemon,
  }: {
    config: Config | null;
    daemon: DaemonInfo | null;
    busyAction: string | null;
    search: string;
    searchInput?: HTMLInputElement;
    onSearchChange: (value: string) => void;
    onDaemonAction: (action: DaemonAction) => void;
    onStartDaemon: () => void;
  } = $props();

  const appWindow = getCurrentWindow();
  let maximized = $state(false);

  const status = $derived(
    !daemon
      ? t('daemon-offline')
      : daemon.recording
        ? t('daemon-recording')
        : daemon.game
          ? t('daemon-playing', { game: daemon.game })
          : t('daemon-online'),
  );

  onMount(() => {
    const sync = async () => {
      maximized = await appWindow.isMaximized();
    };
    void sync();
    const unlisten = appWindow.onResized(() => void sync());
    return () => {
      void unlisten.then((stop) => stop());
    };
  });
</script>

<header class="titlebar" data-tauri-drag-region>
  <div class="left" data-tauri-drag-region>
    <div class="brand" data-tauri-drag-region>
      <img class="logo" src={logo} alt="" width="20" height="20" data-tauri-drag-region />
      <span class="brand-name" data-tauri-drag-region>Spool</span>
    </div>

    <div class="telemetry" data-tauri-drag-region>
      <span class="readout" title={status} data-tauri-drag-region>
        <span
          class="dot"
          class:live={Boolean(daemon) && !daemon?.recording}
          class:recording={Boolean(daemon?.recording)}
          aria-hidden="true"
        ></span>
        <span class="sr-only">{status}</span>
        {#if daemon}
          <span data-tauri-drag-region>{t('titlebar-buffer')}</span>
          <span class="mono" data-tauri-drag-region>{daemon.buffer_secs}s</span>
          {#if config}
            <span class="sep" aria-hidden="true" data-tauri-drag-region>·</span>
            <span class="mono" data-tauri-drag-region>{config.video.height}p {config.video.fps}</span>
          {/if}
        {:else}
          <span data-tauri-drag-region>{status}</span>
        {/if}
      </span>

      {#if daemon}
        {#if config?.hotkeys.save_clip}
          <kbd class="mono" title={t('field-hotkey-clip')} data-tauri-drag-region>{config.hotkeys.save_clip}</kbd>
        {/if}
        <button
          class="btn btn-ghost btn-icon"
          disabled={busyAction !== null}
          onclick={() => onDaemonAction('save_clip')}
          aria-label={t('daemon-action-clip')}
          title={t('daemon-action-clip')}
        >
          <Clapperboard />
        </button>
        <button
          class="btn btn-ghost btn-icon"
          disabled={busyAction !== null}
          onclick={() => onDaemonAction('save_screenshot')}
          aria-label={t('daemon-action-screenshot')}
          title={t('daemon-action-screenshot')}
        >
          <Camera />
        </button>
        <button
          class="btn btn-ghost btn-icon"
          class:recording={daemon.recording}
          disabled={busyAction !== null}
          aria-pressed={daemon.recording}
          onclick={() => onDaemonAction(daemon.recording ? 'stop_recording' : 'start_recording')}
          aria-label={daemon.recording ? t('daemon-action-record-stop') : t('daemon-action-record-start')}
          title={daemon.recording ? t('daemon-action-record-stop') : t('daemon-action-record-start')}
        >
          {#if daemon.recording}
            <Square size={14} />
          {:else}
            <Circle />
          {/if}
        </button>
      {:else}
        <button class="btn btn-sm" disabled={busyAction !== null} onclick={onStartDaemon}>
          {t('daemon-action-start')}
        </button>
      {/if}
    </div>
  </div>

  <div class="search" role="search">
    <Search class="search-icon" aria-hidden="true" />
    <input
      bind:this={searchInput}
      class="input search-input"
      type="search"
      value={search}
      placeholder={t('library-search-placeholder')}
      aria-label={t('library-search-placeholder')}
      oninput={(e) => onSearchChange(e.currentTarget.value)}
    />
    {#if search}
      <button
        class="clear"
        onclick={() => onSearchChange('')}
        aria-label={t('library-search-clear')}
        title={t('library-search-clear')}
      >
        <X size={14} />
      </button>
    {/if}
  </div>

  <div class="right" data-tauri-drag-region>
    <div class="window-controls">
      <button
        class="win-btn"
        onclick={() => void appWindow.minimize()}
        aria-label={t('titlebar-minimize')}
        title={t('titlebar-minimize')}
      >
        <Minus />
      </button>
      <button
        class="win-btn"
        onclick={() => void appWindow.toggleMaximize()}
        aria-label={maximized ? t('titlebar-restore') : t('titlebar-maximize')}
        title={maximized ? t('titlebar-restore') : t('titlebar-maximize')}
      >
        {#if maximized}
          <Copy size={14} />
        {:else}
          <Square size={14} />
        {/if}
      </button>
      <button
        class="win-btn close"
        onclick={() => void appWindow.close()}
        aria-label={t('titlebar-close')}
        title={t('titlebar-close')}
      >
        <X />
      </button>
    </div>
  </div>
</header>

<style>
  .titlebar {
    height: 40px;
    flex-shrink: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
    align-items: center;
    gap: 12px;
    padding-left: 12px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border-subtle);
    user-select: none;
  }

  .left {
    display: flex;
    align-items: center;
    gap: 14px;
    min-width: 0;
    height: 100%;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .logo {
    width: 20px;
    height: 20px;
    border-radius: var(--radius-sm);
    padding: 2px;
    /* The logo is white and red: on a dark tile in both themes. */
    background: var(--bg-media);
  }

  .brand-name {
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  .telemetry {
    display: flex;
    align-items: center;
    gap: 2px;
    height: 28px;
    padding: 0 2px 0 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    background: var(--bg-canvas);
    white-space: nowrap;
    flex-shrink: 0;
  }

  .readout {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin-right: 6px;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .readout .mono {
    color: var(--text-primary);
  }

  .sep {
    color: var(--text-muted);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-muted);
    flex-shrink: 0;
  }

  .dot.live {
    background: var(--status-live);
    box-shadow: 0 0 0 3px var(--status-live-soft);
  }

  .dot.recording {
    background: var(--status-danger);
    box-shadow: 0 0 0 3px var(--status-danger-soft);
  }

  kbd {
    margin-right: 4px;
    padding: 1px 6px;
    border: 1px solid var(--border-subtle);
    border-bottom-width: 2px;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    color: var(--text-secondary);
    font-size: 11px;
  }

  .telemetry .btn-icon {
    padding: 4px;
    border-radius: var(--radius-pill);
  }

  .telemetry .btn-icon.recording {
    color: var(--status-danger);
  }

  .telemetry .btn-sm {
    border-radius: var(--radius-pill);
    padding: 2px 10px;
  }

  .search {
    position: relative;
    width: 340px;
    display: flex;
    align-items: center;
  }

  .search :global(.search-icon) {
    position: absolute;
    left: 9px;
    color: var(--text-muted);
    pointer-events: none;
  }

  .search-input {
    width: 100%;
    height: 28px;
    padding: 0 28px 0 32px;
    background: var(--bg-canvas);
  }

  .search-input::-webkit-search-cancel-button {
    display: none;
  }

  .clear {
    position: absolute;
    right: 4px;
    display: grid;
    place-items: center;
    padding: 3px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .clear:hover {
    color: var(--text-primary);
    background: var(--bg-elevated-hover);
  }

  .right {
    height: 100%;
    display: flex;
    justify-content: flex-end;
  }

  .window-controls {
    display: flex;
    height: 100%;
  }

  .win-btn {
    width: 46px;
    height: 100%;
    display: grid;
    place-items: center;
    border: 0;
    background: transparent;
    color: var(--text-secondary);
    cursor: default;
    transition: background 100ms ease, color 100ms ease;
  }

  .win-btn:hover {
    background: var(--bg-elevated-hover);
    color: var(--text-primary);
  }

  .win-btn.close:hover {
    background: var(--status-danger);
    color: var(--text-primary);
  }

  .win-btn:focus-visible {
    box-shadow: inset 0 0 0 2px var(--accent);
  }
</style>
