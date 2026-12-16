<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right';
  import Cloud from '@lucide/svelte/icons/cloud';
  import Film from '@lucide/svelte/icons/film';
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import Image from '@lucide/svelte/icons/image';
  import LayoutGrid from '@lucide/svelte/icons/layout-grid';
  import Settings from '@lucide/svelte/icons/settings';
  import Star from '@lucide/svelte/icons/star';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { currentLang, t } from '../i18n.svelte';
  import { cn } from '../lib/cn';
  import type { FacetCount } from '../lib/filter';
  import { formatBytes } from '../lib/library';
  import type { DaemonInfo, FilterKind, GameArtworkInfo, QueueSummary } from '../types';
  import ProximityList from './ui/ProximityList.svelte';

  type View = 'library' | 'settings';

  let {
    view,
    kind,
    favoritesOnly,
    selectedGame,
    selectedTag,
    totalCount,
    clipCount,
    screenshotCount,
    favoriteCount,
    games,
    gameArtwork = {},
    tags,
    daemon,
    backendCount,
    syncSummary,
    availableUpdateVersion,
    onSelectLibrary,
    onSelectGame,
    onSelectTag,
    onOpenSettings,
  }: {
    view: View;
    kind: FilterKind;
    favoritesOnly: boolean;
    selectedGame: string | null;
    selectedTag: string | null;
    totalCount: number;
    clipCount: number;
    screenshotCount: number;
    favoriteCount: number;
    games: FacetCount[];
    gameArtwork?: Record<string, GameArtworkInfo>;
    tags: FacetCount[];
    daemon: DaemonInfo | null;
    backendCount: number;
    syncSummary: QueueSummary | null;
    availableUpdateVersion: string | null;
    onSelectLibrary: (kind: FilterKind, favoritesOnly: boolean) => void;
    onSelectGame: (game: string | null) => void;
    onSelectTag: (tag: string | null) => void;
    onOpenSettings: () => void;
  } = $props();

  const noFacet = $derived(view === 'library' && !selectedGame && !selectedTag);
  const isAll = $derived(noFacet && kind === 'all' && !favoritesOnly);
  const isClips = $derived(noFacet && kind === 'clip' && !favoritesOnly);
  const isScreenshots = $derived(noFacet && kind === 'screenshot' && !favoritesOnly);
  const isFavorites = $derived(noFacet && favoritesOnly);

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
  const pending = $derived((syncSummary?.queued ?? 0) + (syncSummary?.uploading ?? 0));
  // Disk usage per game (LIB-13), and in all.
  const gamesBytes = $derived(games.reduce((sum, game) => sum + (game.bytes ?? 0), 0));

  const navItemBase =
    'relative z-10 flex min-h-8 w-full cursor-pointer items-center justify-between gap-2 rounded-md px-2.5 py-1.5 text-left text-sm select-none transition-colors duration-150 ease-fluid';
</script>

<aside
  class="flex h-full w-56 shrink-0 flex-col border-r border-subtle bg-surface select-none"
  aria-label={t('nav-library')}
>
  <nav class="flex flex-1 flex-col gap-4 overflow-y-auto px-2 py-2.5">
    <div class="flex flex-col gap-1">
      <span class="label-caps px-2.5 py-1">{t('nav-library')}</span>
      <ProximityList>
        <button
          type="button"
          data-proximity-item
          class={cn(
            navItemBase,
            isAll ? 'bg-elevated font-medium text-foreground shadow-surface' : 'text-secondary hover:text-foreground',
          )}
          aria-current={isAll}
          onclick={() => onSelectLibrary('all', false)}
        >
          {#if isAll}
            <span class="absolute left-0 top-1.5 bottom-1.5 w-0.5 rounded-r-full bg-accent" aria-hidden="true"></span>
          {/if}
          <span class="inline-flex min-w-0 items-center gap-2">
            <LayoutGrid size={15} class={isAll ? 'shrink-0 text-accent' : 'shrink-0'} aria-hidden="true" />
            <span class="truncate">{t('nav-all')}</span>
          </span>
          <span class="shrink-0 font-mono text-2xs tabular-nums text-secondary">{totalCount}</span>
        </button>

        <button
          type="button"
          data-proximity-item
          class={cn(
            navItemBase,
            isClips ? 'bg-elevated font-medium text-foreground shadow-surface' : 'text-secondary hover:text-foreground',
          )}
          aria-current={isClips}
          onclick={() => onSelectLibrary('clip', false)}
        >
          {#if isClips}
            <span class="absolute left-0 top-1.5 bottom-1.5 w-0.5 rounded-r-full bg-accent" aria-hidden="true"></span>
          {/if}
          <span class="inline-flex min-w-0 items-center gap-2">
            <Film size={15} class={isClips ? 'shrink-0 text-accent' : 'shrink-0'} aria-hidden="true" />
            <span class="truncate">{t('nav-clips')}</span>
          </span>
          <span class="shrink-0 font-mono text-2xs tabular-nums text-secondary">{clipCount}</span>
        </button>

        <button
          type="button"
          data-proximity-item
          class={cn(
            navItemBase,
            isScreenshots
              ? 'bg-elevated font-medium text-foreground shadow-surface'
              : 'text-secondary hover:text-foreground',
          )}
          aria-current={isScreenshots}
          onclick={() => onSelectLibrary('screenshot', false)}
        >
          {#if isScreenshots}
            <span class="absolute left-0 top-1.5 bottom-1.5 w-0.5 rounded-r-full bg-accent" aria-hidden="true"></span>
          {/if}
          <span class="inline-flex min-w-0 items-center gap-2">
            <Image size={15} class={isScreenshots ? 'shrink-0 text-accent' : 'shrink-0'} aria-hidden="true" />
            <span class="truncate">{t('nav-screenshots')}</span>
          </span>
          <span class="shrink-0 font-mono text-2xs tabular-nums text-secondary">{screenshotCount}</span>
        </button>

        <button
          type="button"
          data-proximity-item
          class={cn(
            navItemBase,
            isFavorites
              ? 'bg-elevated font-medium text-foreground shadow-surface'
              : 'text-secondary hover:text-foreground',
          )}
          aria-current={isFavorites}
          onclick={() => onSelectLibrary('all', true)}
        >
          {#if isFavorites}
            <span class="absolute left-0 top-1.5 bottom-1.5 w-0.5 rounded-r-full bg-accent" aria-hidden="true"></span>
          {/if}
          <span class="inline-flex min-w-0 items-center gap-2">
            <Star size={15} class={isFavorites ? 'shrink-0 text-accent' : 'shrink-0'} aria-hidden="true" />
            <span class="truncate">{t('nav-favorites')}</span>
          </span>
          <span class="shrink-0 font-mono text-2xs tabular-nums text-secondary">{favoriteCount}</span>
        </button>
      </ProximityList>
    </div>

    {#if games.length > 0}
      <div class="flex flex-col gap-1">
        <span class="label-caps flex items-center justify-between gap-2 px-2.5 py-1">
          <span>{t('nav-games')}</span>
          {#if gamesBytes > 0}
            <span class="font-mono font-normal normal-case tracking-normal tabular-nums text-secondary" title={t('nav-games-size')}>
              {formatBytes(gamesBytes, currentLang())}
            </span>
          {/if}
        </span>
        <ProximityList>
          {#each games as game (game.name)}
            {@const art = gameArtwork[game.name]}
            {@const active = view === 'library' && selectedGame?.toLowerCase() === game.name.toLowerCase()}
            <button
              type="button"
              data-proximity-item
              class={cn(
                navItemBase,
                active ? 'bg-elevated font-medium text-foreground shadow-surface' : 'text-secondary hover:text-foreground',
              )}
              aria-current={active}
              onclick={() => onSelectGame(active ? null : game.name)}
            >
              {#if active}
                <span class="absolute left-0 top-1.5 bottom-1.5 w-0.5 rounded-r-full bg-accent" aria-hidden="true"></span>
              {/if}
              <span class="inline-flex min-w-0 items-center gap-2">
                {#if art?.icon}
                  <img
                    class="size-4 shrink-0 rounded-xs object-cover ring-1 ring-subtle"
                    src={convertFileSrc(art.icon)}
                    alt=""
                    loading="lazy"
                  />
                {:else}
                  <span
                    class="inline-grid size-4 shrink-0 place-items-center rounded-xs border border-subtle bg-elevated font-mono text-2xs font-bold text-secondary"
                    aria-hidden="true"
                  >
                    {game.name.slice(0, 1).toUpperCase()}
                  </span>
                {/if}
                <span class="truncate">{game.name}</span>
              </span>
              <span class="flex shrink-0 flex-col items-end font-mono leading-tight tabular-nums">
                <span class="text-2xs text-secondary">{game.count}</span>
                {#if game.bytes}
                  <span class="text-2xs text-muted">{formatBytes(game.bytes, currentLang())}</span>
                {/if}
              </span>
            </button>
          {/each}
        </ProximityList>
      </div>
    {/if}

    {#if tags.length > 0}
      <div class="flex flex-col gap-1">
        <span class="label-caps px-2.5 py-1">{t('nav-tags')}</span>
        <div class="flex flex-wrap gap-1 px-1.5">
          {#each tags as tag (tag.name)}
            {@const active = view === 'library' && selectedTag?.toLowerCase() === tag.name.toLowerCase()}
            <button
              type="button"
              class={cn(
                'inline-flex cursor-pointer items-center gap-1 rounded-full border px-2 py-0.5 text-xs transition-colors duration-150 ease-fluid',
                active
                  ? 'border-accent bg-accent-soft text-foreground'
                  : 'border-subtle bg-transparent text-secondary hover:border-strong hover:bg-elevated-hover hover:text-foreground',
              )}
              aria-pressed={active}
              onclick={() => onSelectTag(active ? null : tag.name)}
            >
              <span>#{tag.name}</span>
              <span class="font-mono text-2xs tabular-nums text-muted">{tag.count}</span>
            </button>
          {/each}
        </div>
      </div>
    {/if}
  </nav>

  <footer class="flex flex-col gap-2 border-t border-subtle p-2">
    {#if availableUpdateVersion}
      <button
        type="button"
        class="group flex w-full cursor-pointer items-center justify-between rounded-md border border-accent-border bg-accent-soft px-2.5 py-1.5 text-xs font-semibold text-foreground transition-colors duration-150 ease-fluid hover:border-accent hover:bg-accent hover:text-accent-foreground"
        onclick={onOpenSettings}
      >
        <span>{t('update-badge', { version: availableUpdateVersion })}</span>
        <ArrowRight
          size={14}
          class="transition-transform duration-150 ease-fluid group-hover:translate-x-0.5"
          aria-hidden="true"
        />
      </button>
    {/if}

    <div class="flex flex-col gap-1 rounded-md border border-subtle bg-canvas px-2.5 py-2 text-xs">
      <div class="flex items-center gap-2 text-foreground">
        <span
          class={cn(
            'mx-0.5 size-1.5 shrink-0 rounded-full',
            isRecording && 'bg-danger animate-pulse',
            isLive && 'bg-live',
            !isLive && !isRecording && 'bg-muted',
          )}
          aria-hidden="true"
        ></span>
        <span class="truncate">{status}</span>
      </div>
      {#if backendCount === 0}
        <div class="flex items-center gap-2 text-secondary">
          <HardDrive size={13} class="shrink-0" aria-hidden="true" />
          <span class="truncate">{t('sidebar-storage-local')}</span>
        </div>
      {:else if syncSummary}
        <div class="flex items-center gap-2 text-secondary">
          <Cloud size={13} class="shrink-0" aria-hidden="true" />
          <span class="truncate">{t('sidebar-sync-synced', { count: syncSummary.synced })}</span>
        </div>
        {#if pending > 0}
          <div class="pl-5 text-secondary">{t('sidebar-sync-pending', { count: pending })}</div>
        {/if}
        {#if syncSummary.failed > 0}
          <div class="pl-5 text-danger">{t('sidebar-sync-failed', { count: syncSummary.failed })}</div>
        {/if}
      {/if}
    </div>

    <button
      type="button"
      class={cn(
        navItemBase,
        view === 'settings'
          ? 'bg-elevated font-medium text-foreground shadow-surface'
          : 'text-secondary hover:bg-elevated-hover hover:text-foreground',
      )}
      aria-current={view === 'settings'}
      onclick={onOpenSettings}
    >
      {#if view === 'settings'}
        <span class="absolute left-0 top-1.5 bottom-1.5 w-0.5 rounded-r-full bg-accent" aria-hidden="true"></span>
      {/if}
      <span class="inline-flex min-w-0 items-center gap-2">
        <Settings size={15} class={view === 'settings' ? 'shrink-0 text-accent' : 'shrink-0'} aria-hidden="true" />
        <span>{t('nav-settings')}</span>
      </span>
    </button>
  </footer>
</aside>
