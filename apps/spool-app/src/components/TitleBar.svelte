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
  import { cn } from '../lib/cn';
  import type { Config, DaemonInfo } from '../types';
  import Button from './ui/Button.svelte';
  import Kbd from './ui/Kbd.svelte';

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

  const isLive = $derived(Boolean(daemon) && !daemon?.recording);
  const isRecording = $derived(Boolean(daemon?.recording));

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

<header
  class="grid h-10 shrink-0 grid-cols-3 items-center gap-3 border-b border-subtle bg-surface pl-3 select-none"
  data-tauri-drag-region
>
  <div class="flex h-full min-w-0 items-center gap-3.5" data-tauri-drag-region>
    <div class="flex shrink-0 items-center gap-2" data-tauri-drag-region>
      <img
        class="size-5 rounded-xs bg-media p-0.5 ring-1 ring-subtle"
        src={logo}
        alt=""
        width="20"
        height="20"
        data-tauri-drag-region
      />
      <span class="font-semibold tracking-tight text-foreground" data-tauri-drag-region>Spool</span>
    </div>

    <div
      class="flex h-7 shrink-0 items-center gap-0.5 whitespace-nowrap rounded-full border border-subtle bg-canvas py-0.5 pr-1 pl-2.5"
      data-tauri-drag-region
    >
      <span class="mr-1.5 inline-flex items-center gap-1.5 text-xs text-secondary" title={status} data-tauri-drag-region>
        <span
          class={cn(
            'size-1.5 shrink-0 rounded-full transition-colors duration-150',
            isRecording && 'bg-danger ring-3 ring-danger-soft animate-pulse',
            isLive && 'bg-live ring-3 ring-live-soft',
            !isLive && !isRecording && 'bg-muted',
          )}
          aria-hidden="true"
        ></span>
        <span class="sr-only">{status}</span>
        {#if daemon}
          <span data-tauri-drag-region>{t('titlebar-buffer')}</span>
          <span class="font-medium tabular-nums text-foreground" data-tauri-drag-region>{daemon.buffer_secs}s</span>
          {#if config}
            <span class="text-muted" aria-hidden="true" data-tauri-drag-region>·</span>
            <span class="font-medium tabular-nums text-foreground" data-tauri-drag-region>
              {config.video.height}p {config.video.fps}
            </span>
          {/if}
        {:else}
          <span data-tauri-drag-region>{status}</span>
        {/if}
      </span>

      {#if daemon}
        {#if config?.hotkeys.save_clip}
          <Kbd class="mr-1" title={t('field-hotkey-clip')} dragRegion>{config.hotkeys.save_clip}</Kbd>
        {/if}
        <Button
          variant="ghost"
          size="icon-sm"
          disabled={busyAction !== null}
          onclick={() => onDaemonAction('save_clip')}
          aria-label={t('daemon-action-clip')}
          title={t('daemon-action-clip')}
        >
          <Clapperboard size={14} />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          disabled={busyAction !== null}
          onclick={() => onDaemonAction('save_screenshot')}
          aria-label={t('daemon-action-screenshot')}
          title={t('daemon-action-screenshot')}
        >
          <Camera size={14} />
        </Button>
        <Button
          variant={daemon.recording ? 'danger' : 'ghost'}
          size="icon-sm"
          disabled={busyAction !== null}
          aria-pressed={daemon.recording}
          onclick={() => onDaemonAction(daemon.recording ? 'stop_recording' : 'start_recording')}
          aria-label={daemon.recording ? t('daemon-action-record-stop') : t('daemon-action-record-start')}
          title={daemon.recording ? t('daemon-action-record-stop') : t('daemon-action-record-start')}
        >
          {#if daemon.recording}
            <Square size={12} />
          {:else}
            <Circle size={14} />
          {/if}
        </Button>
      {:else}
        <Button variant="default" size="xs" disabled={busyAction !== null} onclick={onStartDaemon}>
          {t('daemon-action-start')}
        </Button>
      {/if}
    </div>
  </div>

  <div class="relative mx-auto flex w-80 max-w-full items-center" role="search">
    <Search class="pointer-events-none absolute left-2.5 text-muted" size={14} aria-hidden="true" />
    <input
      bind:this={searchInput}
      class="h-7 w-full rounded-md border border-subtle bg-canvas pr-8 pl-8 text-xs text-foreground placeholder:text-muted transition-colors duration-150 ease-fluid hover:border-strong"
      type="search"
      value={search}
      placeholder={t('library-search-placeholder')}
      aria-label={t('library-search-placeholder')}
      oninput={(e) => onSearchChange(e.currentTarget.value)}
    />
    {#if search}
      <button
        type="button"
        class="absolute right-1 grid size-5 cursor-pointer place-items-center rounded-xs text-secondary transition-colors duration-150 hover:bg-elevated-hover hover:text-foreground"
        onclick={() => onSearchChange('')}
        aria-label={t('library-search-clear')}
        title={t('library-search-clear')}
      >
        <X size={13} />
      </button>
    {:else}
      <span class="pointer-events-none absolute right-2" aria-hidden="true">
        <Kbd>/</Kbd>
      </span>
    {/if}
  </div>

  <div class="flex h-full justify-end" data-tauri-drag-region>
    <div class="flex h-full">
      <button
        type="button"
        class="grid h-full w-11 cursor-default place-items-center text-secondary transition-colors duration-100 hover:bg-elevated-hover hover:text-foreground"
        onclick={() => void appWindow.minimize()}
        aria-label={t('titlebar-minimize')}
        title={t('titlebar-minimize')}
      >
        <Minus size={14} />
      </button>
      <button
        type="button"
        class="grid h-full w-11 cursor-default place-items-center text-secondary transition-colors duration-100 hover:bg-elevated-hover hover:text-foreground"
        onclick={() => void appWindow.toggleMaximize()}
        aria-label={maximized ? t('titlebar-restore') : t('titlebar-maximize')}
        title={maximized ? t('titlebar-restore') : t('titlebar-maximize')}
      >
        {#if maximized}
          <Copy size={13} />
        {:else}
          <Square size={13} />
        {/if}
      </button>
      <button
        type="button"
        class="grid h-full w-11 cursor-default place-items-center text-secondary transition-colors duration-100 hover:bg-danger hover:text-on-media"
        onclick={() => void appWindow.close()}
        aria-label={t('titlebar-close')}
        title={t('titlebar-close')}
      >
        <X size={15} />
      </button>
    </div>
  </div>
</header>

<style>
  input[type='search']::-webkit-search-cancel-button {
    display: none;
  }
</style>
