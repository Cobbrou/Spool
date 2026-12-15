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
  import type { FacetCount } from '../lib/filter';
  import { formatBytes } from '../lib/library';
  import type { DaemonInfo, FilterKind, GameArtworkInfo, QueueSummary } from '../types';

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
  const pending = $derived((syncSummary?.queued ?? 0) + (syncSummary?.uploading ?? 0));
  // Disk usage per game (LIB-13), and in all.
  const gamesBytes = $derived(games.reduce((sum, game) => sum + (game.bytes ?? 0), 0));
</script>

<aside class="sidebar" aria-label={t('nav-library')}>
  <nav class="nav-scroll">
    <div class="nav-group">
      <span class="group-label label-caps">{t('nav-library')}</span>
      <button class="nav-item" class:active={isAll} aria-current={isAll} onclick={() => onSelectLibrary('all', false)}>
        <span class="nav-label"><LayoutGrid aria-hidden="true" />{t('nav-all')}</span>
        <span class="count mono">{totalCount}</span>
      </button>
      <button class="nav-item" class:active={isClips} aria-current={isClips} onclick={() => onSelectLibrary('clip', false)}>
        <span class="nav-label"><Film aria-hidden="true" />{t('nav-clips')}</span>
        <span class="count mono">{clipCount}</span>
      </button>
      <button
        class="nav-item"
        class:active={isScreenshots}
        aria-current={isScreenshots}
        onclick={() => onSelectLibrary('screenshot', false)}
      >
        <span class="nav-label"><Image aria-hidden="true" />{t('nav-screenshots')}</span>
        <span class="count mono">{screenshotCount}</span>
      </button>
      <button
        class="nav-item"
        class:active={isFavorites}
        aria-current={isFavorites}
        onclick={() => onSelectLibrary('all', true)}
      >
        <span class="nav-label"><Star aria-hidden="true" />{t('nav-favorites')}</span>
        <span class="count mono">{favoriteCount}</span>
      </button>
    </div>

    {#if games.length > 0}
      <div class="nav-group">
        <span class="group-label label-caps games-label">
          <span>{t('nav-games')}</span>
          {#if gamesBytes > 0}
            <span class="games-total mono" title={t('nav-games-size')}>{formatBytes(gamesBytes, currentLang())}</span>
          {/if}
        </span>
        {#each games as game (game.name)}
          {@const art = gameArtwork[game.name]}
          {@const active = view === 'library' && selectedGame?.toLowerCase() === game.name.toLowerCase()}
          <button
            class="nav-item"
            class:active
            aria-current={active}
            onclick={() => onSelectGame(active ? null : game.name)}
          >
            <span class="nav-label">
              {#if art?.icon}
                <img class="game-icon" src={convertFileSrc(art.icon)} alt="" loading="lazy" />
              {:else}
                <span class="game-monogram" aria-hidden="true">{game.name.slice(0, 2).toUpperCase()}</span>
              {/if}
              <span>{game.name}</span>
            </span>
            <span class="game-stats mono">
              <span class="count">{game.count}</span>
              {#if game.bytes}
                <span class="size">{formatBytes(game.bytes, currentLang())}</span>
              {/if}
            </span>
          </button>
        {/each}
      </div>
    {/if}

    {#if tags.length > 0}
      <div class="nav-group">
        <span class="group-label label-caps">{t('nav-tags')}</span>
        <div class="tag-cloud">
          {#each tags as tag (tag.name)}
            {@const active = view === 'library' && selectedTag?.toLowerCase() === tag.name.toLowerCase()}
            <button class="tag-pill" class:active aria-pressed={active} onclick={() => onSelectTag(active ? null : tag.name)}>
              #{tag.name} <span class="tag-count mono">{tag.count}</span>
            </button>
          {/each}
        </div>
      </div>
    {/if}
  </nav>

  <footer class="sidebar-footer">
    {#if availableUpdateVersion}
      <button class="update-pill" onclick={onOpenSettings}>
        <span>{t('update-badge', { version: availableUpdateVersion })}</span>
        <ArrowRight size={14} aria-hidden="true" />
      </button>
    {/if}

    <div class="status-block">
      <div class="status-line">
        <span
          class="dot"
          class:live={Boolean(daemon) && !daemon?.recording}
          class:recording={Boolean(daemon?.recording)}
          aria-hidden="true"
        ></span>
        <span>{status}</span>
      </div>
      {#if backendCount === 0}
        <div class="status-line secondary">
          <HardDrive size={14} aria-hidden="true" />
          <span>{t('sidebar-storage-local')}</span>
        </div>
      {:else if syncSummary}
        <div class="status-line secondary">
          <Cloud size={14} aria-hidden="true" />
          <span>{t('sidebar-sync-synced', { count: syncSummary.synced })}</span>
        </div>
        {#if pending > 0}
          <div class="status-line secondary indent">{t('sidebar-sync-pending', { count: pending })}</div>
        {/if}
        {#if syncSummary.failed > 0}
          <div class="status-line danger indent">{t('sidebar-sync-failed', { count: syncSummary.failed })}</div>
        {/if}
      {/if}
    </div>

    <button
      class="nav-item"
      class:active={view === 'settings'}
      aria-current={view === 'settings'}
      onclick={onOpenSettings}
    >
      <span class="nav-label"><Settings aria-hidden="true" />{t('nav-settings')}</span>
    </button>
  </footer>
</aside>

<style>
  .sidebar {
    width: 220px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-surface);
    border-right: 1px solid var(--border-subtle);
    height: 100%;
    user-select: none;
  }

  .nav-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 10px 8px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .nav-group {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .group-label {
    padding: 4px 8px 6px;
  }

  .games-label {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }

  .games-total {
    text-transform: none;
    letter-spacing: 0;
  }

  .game-stats {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    flex-shrink: 0;
    line-height: 1.25;
  }

  .game-stats .size {
    font-size: 10px;
    color: var(--text-secondary);
  }

  .nav-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    width: 100%;
    min-height: 30px;
    padding: 5px 8px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    text-align: left;
    cursor: pointer;
    transition: background 110ms ease, color 110ms ease;
  }

  .nav-item:hover {
    background: var(--bg-elevated-hover);
    color: var(--text-primary);
  }

  .nav-item.active {
    background: var(--bg-elevated);
    color: var(--text-primary);
    box-shadow: inset 2px 0 0 var(--accent);
  }

  .nav-label {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .nav-label :global(svg) {
    flex-shrink: 0;
  }

  .nav-item.active .nav-label :global(svg) {
    color: var(--accent);
  }

  .game-icon,
  .game-monogram {
    width: 16px;
    height: 16px;
    border-radius: 3px;
    flex-shrink: 0;
  }

  .game-icon {
    object-fit: cover;
  }

  .game-monogram {
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    font-size: 8px;
    font-weight: 700;
    display: inline-grid;
    place-items: center;
  }

  .count {
    font-size: 11px;
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .tag-cloud {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    padding: 2px 6px;
  }

  .tag-pill {
    border: 1px solid var(--border-subtle);
    background: transparent;
    color: var(--text-secondary);
    border-radius: var(--radius-pill);
    padding: 2px 8px;
    font-size: 12px;
    cursor: pointer;
    transition: background 110ms ease, border-color 110ms ease, color 110ms ease;
  }

  .tag-pill:hover {
    background: var(--bg-elevated-hover);
    color: var(--text-primary);
  }

  .tag-pill.active {
    border-color: var(--accent);
    color: var(--text-primary);
  }

  .tag-count {
    font-size: 11px;
    color: var(--text-secondary);
  }

  .sidebar-footer {
    border-top: 1px solid var(--border-subtle);
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .status-block {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 4px 8px;
    font-size: 12px;
  }

  .status-line {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text-primary);
  }

  .status-line.secondary {
    color: var(--text-secondary);
  }

  .status-line.danger {
    color: var(--status-danger);
  }

  /* Aligned with the text after a 14px icon. */
  .status-line.indent {
    padding-left: 22px;
  }

  .status-line :global(svg) {
    flex-shrink: 0;
  }

  .dot {
    width: 7px;
    height: 7px;
    margin: 0 3.5px;
    border-radius: 50%;
    background: var(--text-muted);
    flex-shrink: 0;
  }

  .dot.live {
    background: var(--status-live);
  }

  .dot.recording {
    background: var(--status-danger);
  }

  .update-pill {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--accent);
    background: var(--accent-soft);
    color: var(--text-primary);
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
  }

  .update-pill:hover {
    background: var(--accent);
    color: var(--accent-text);
  }
</style>
