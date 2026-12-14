<script lang="ts">
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { getLocaleMode, setLocaleMode, t, type LocaleMode } from '../i18n.svelte';
  import type { FacetCount } from '../lib/filter';
  import { getThemeMode, setThemeMode } from '../theme.svelte';
  import type { DaemonInfo, FilterKind, GameArtworkInfo, ThemeMode } from '../types';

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
    busyAction,
    availableUpdateVersion,
    onSelectLibrary,
    onSelectGame,
    onSelectTag,
    onOpenSettings,
    onOpenWizard,
    onDaemonAction,
    onStartDaemon,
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
    busyAction: string | null;
    availableUpdateVersion: string | null;
    onSelectLibrary: (kind: FilterKind, favoritesOnly: boolean) => void;
    onSelectGame: (game: string | null) => void;
    onSelectTag: (tag: string | null) => void;
    onOpenSettings: () => void;
    onOpenWizard: () => void;
    onDaemonAction: (action: 'save_clip' | 'save_screenshot' | 'start_recording' | 'stop_recording') => void;
    onStartDaemon: () => void;
  } = $props();

  const isAll = $derived(view === 'library' && kind === 'all' && !favoritesOnly && !selectedGame && !selectedTag);
  const isClips = $derived(view === 'library' && kind === 'clip' && !favoritesOnly && !selectedGame && !selectedTag);
  const isScreenshots = $derived(
    view === 'library' && kind === 'screenshot' && !favoritesOnly && !selectedGame && !selectedTag,
  );
  const isFavorites = $derived(view === 'library' && favoritesOnly && !selectedGame && !selectedTag);

  function cycleTheme() {
    const order: ThemeMode[] = ['system', 'dark', 'light'];
    const next = order[(order.indexOf(getThemeMode()) + 1) % order.length];
    setThemeMode(next);
  }

  function themeLabel(mode: ThemeMode): string {
    return mode === 'dark' ? t('theme-dark') : mode === 'light' ? t('theme-light') : t('theme-system');
  }

  function onLocaleChange(e: Event) {
    setLocaleMode((e.currentTarget as HTMLSelectElement).value as LocaleMode);
  }
</script>

<aside class="sidebar" aria-label={t('nav-library')}>
  <div class="brand">
    <span class="logo" aria-hidden="true">
      <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="2.1">
        <circle cx="12" cy="12" r="8.5" />
        <circle cx="12" cy="12" r="2.6" fill="currentColor" />
        <path d="M12 3.5v3M12 17.5v3M3.5 12h3M17.5 12h3" stroke-linecap="round" />
      </svg>
    </span>
    <span class="brand-name">Spool</span>
  </div>

  <!-- Live daemon status + quick capture controls -->
  <section class="daemon-card" aria-label={daemon ? t('daemon-online') : t('daemon-offline')}>
    <div class="daemon-row">
      <span
        class="status-dot"
        class:online={Boolean(daemon)}
        class:recording={Boolean(daemon?.recording)}
        aria-hidden="true"
      ></span>
      <div class="daemon-text">
        <span class="daemon-title">
          {#if daemon?.recording}
            {t('daemon-recording')}
          {:else if daemon}
            {t('daemon-online')}
          {:else}
            {t('daemon-offline')}
          {/if}
        </span>
        {#if daemon}
          <span class="daemon-sub">
            {#if daemon.game}
              {t('daemon-playing', { game: daemon.game })}
            {:else}
              {t('daemon-idle', { seconds: daemon.buffer_secs })}
            {/if}
          </span>
        {/if}
      </div>
    </div>

    {#if daemon}
      <div class="quick-actions">
        <button
          class="btn btn-sm btn-primary"
          disabled={busyAction !== null}
          onclick={() => onDaemonAction('save_clip')}
        >
          {t('daemon-action-clip')}
        </button>
        <button
          class="btn btn-sm"
          disabled={busyAction !== null}
          onclick={() => onDaemonAction('save_screenshot')}
          title={t('daemon-action-screenshot')}
        >
          {t('daemon-action-screenshot')}
        </button>
        <button
          class="btn btn-sm"
          class:btn-danger={daemon.recording}
          disabled={busyAction !== null}
          onclick={() => onDaemonAction(daemon.recording ? 'stop_recording' : 'start_recording')}
        >
          {daemon.recording ? t('daemon-action-record-stop') : t('daemon-action-record-start')}
        </button>
      </div>
    {:else}
      <div class="quick-actions">
        <button
          class="btn btn-sm btn-primary"
          disabled={busyAction !== null}
          onclick={onStartDaemon}
        >
          {t('daemon-action-start')}
        </button>
      </div>
    {/if}
  </section>

  <nav class="nav-scroll">
    <div class="nav-group">
      <span class="group-label">{t('nav-library')}</span>
      <button class="nav-item" class:active={isAll} onclick={() => onSelectLibrary('all', false)}>
        <span>{t('nav-all')}</span>
        <span class="count">{totalCount}</span>
      </button>
      <button class="nav-item" class:active={isClips} onclick={() => onSelectLibrary('clip', false)}>
        <span>{t('nav-clips')}</span>
        <span class="count">{clipCount}</span>
      </button>
      <button class="nav-item" class:active={isScreenshots} onclick={() => onSelectLibrary('screenshot', false)}>
        <span>{t('nav-screenshots')}</span>
        <span class="count">{screenshotCount}</span>
      </button>
      <button class="nav-item" class:active={isFavorites} onclick={() => onSelectLibrary('all', true)}>
        <span><span class="star-icon" aria-hidden="true">★</span> {t('nav-favorites')}</span>
        <span class="count">{favoriteCount}</span>
      </button>
    </div>

    {#if games.length > 0}
      <div class="nav-group">
        <span class="group-label">{t('nav-games')}</span>
        {#each games as game (game.name)}
          {@const art = gameArtwork[game.name]}
          <button
            class="nav-item"
            class:active={view === 'library' && selectedGame?.toLowerCase() === game.name.toLowerCase()}
            onclick={() => onSelectGame(selectedGame?.toLowerCase() === game.name.toLowerCase() ? null : game.name)}
          >
            <span class="game-label">
              {#if art?.icon}
                <img class="game-icon" src={convertFileSrc(art.icon)} alt="" loading="lazy" />
              {:else}
                <span class="game-monogram" aria-hidden="true">{game.name.slice(0, 2).toUpperCase()}</span>
              {/if}
              <span class="truncate">{game.name}</span>
            </span>
            <span class="count">{game.count}</span>
          </button>
        {/each}
      </div>
    {/if}

    {#if tags.length > 0}
      <div class="nav-group">
        <span class="group-label">{t('nav-tags')}</span>
        <div class="tag-cloud">
          {#each tags as tag (tag.name)}
            <button
              class="tag-pill"
              class:active={view === 'library' && selectedTag?.toLowerCase() === tag.name.toLowerCase()}
              onclick={() => onSelectTag(selectedTag?.toLowerCase() === tag.name.toLowerCase() ? null : tag.name)}
            >
              #{tag.name} <span class="tag-count">{tag.count}</span>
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
        <span aria-hidden="true">→</span>
      </button>
    {/if}
    <button class="nav-item" class:active={view === 'settings'} onclick={onOpenSettings}>
      <span>{t('nav-settings')}</span>
    </button>
    <button class="nav-item" onclick={onOpenWizard}>
      <span>{t('nav-setup-wizard')}</span>
    </button>
    <div class="prefs-row">
      <button class="btn btn-sm btn-ghost pref-btn" onclick={cycleTheme} title={t('theme-label')}>
        {t('theme-label')}: {themeLabel(getThemeMode())}
      </button>
      <select
        class="select lang-select"
        aria-label={t('language-label')}
        value={getLocaleMode()}
        onchange={onLocaleChange}
      >
        <option value="auto">{t('language-auto')}</option>
        <option value="en">{t('language-en')}</option>
        <option value="fr">{t('language-fr')}</option>
      </select>
    </div>
  </footer>
</aside>

<style>
  .sidebar {
    width: 256px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--border-subtle);
    height: 100%;
    user-select: none;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 16px 16px 12px;
  }

  .logo {
    width: 30px;
    height: 30px;
    border-radius: 8px;
    display: grid;
    place-items: center;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .brand-name {
    font-size: 17px;
    font-weight: 700;
    letter-spacing: -0.02em;
  }

  .daemon-card {
    margin: 0 12px 12px;
    padding: 10px 12px;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .daemon-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .status-dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--text-muted);
    flex-shrink: 0;
  }

  .status-dot.online {
    background: var(--success);
    box-shadow: 0 0 0 3px var(--success-soft);
  }

  .status-dot.recording {
    background: var(--danger);
    box-shadow: 0 0 0 3px var(--danger-soft);
  }

  .daemon-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .daemon-title {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .daemon-sub {
    font-size: 11.5px;
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .quick-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .quick-actions .btn {
    flex: 1 1 auto;
  }

  .nav-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 4px 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .nav-group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .group-label {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--text-muted);
    padding: 4px 10px 6px;
  }

  .nav-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    width: 100%;
    padding: 7px 10px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    text-align: left;
    cursor: pointer;
    transition: background 110ms ease, color 110ms ease;
  }

  .nav-item:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .nav-item.active {
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 600;
  }

  .truncate {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .game-label {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .game-icon {
    width: 18px;
    height: 18px;
    border-radius: 4px;
    object-fit: cover;
    flex-shrink: 0;
  }

  .game-monogram {
    width: 18px;
    height: 18px;
    border-radius: 4px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    font-size: 9px;
    font-weight: 700;
    display: inline-grid;
    place-items: center;
    flex-shrink: 0;
  }

  .count {
    font-size: 11.5px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }

  .nav-item.active .count {
    color: var(--accent);
  }

  .star-icon {
    color: var(--gold);
  }

  .tag-cloud {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    padding: 2px 8px;
  }

  .tag-pill {
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-secondary);
    border-radius: var(--radius-pill);
    padding: 3px 9px;
    font-size: 12px;
    cursor: pointer;
    transition: background 110ms ease, border-color 110ms ease, color 110ms ease;
  }

  .tag-pill:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
    border-color: var(--border-default);
  }

  .tag-pill.active {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--accent);
    font-weight: 600;
  }

  .tag-count {
    opacity: 0.7;
    font-size: 11px;
  }

  .sidebar-footer {
    border-top: 1px solid var(--border-subtle);
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .prefs-row {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 4px;
  }

  .pref-btn {
    flex: 1;
    justify-content: flex-start;
    font-size: 12px;
    color: var(--text-secondary);
    padding: 5px 8px;
  }

  .lang-select {
    font-size: 12px;
    padding: 4px 6px;
    max-width: 96px;
  }

  .update-pill {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 7px 10px;
    margin-bottom: 4px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
    font-size: 12.5px;
    font-weight: 600;
    cursor: pointer;
  }

  .update-pill:hover {
    background: var(--accent);
    color: var(--accent-text);
  }
</style>
