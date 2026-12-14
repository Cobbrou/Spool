<script lang="ts">
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { clock } from '../format';
  import { currentLang, t } from '../i18n.svelte';
  import type { FilterKind, GameArtworkInfo, Item, SortOption } from '../types';

  let {
    items,
    totalItems,
    error,
    search,
    sort,
    kind,
    favoritesOnly,
    selectedGame,
    selectedGameArtwork = null,
    selectedTag,
    searchInput = $bindable<HTMLInputElement | undefined>(undefined),
    onSearchChange,
    onSortChange,
    onClearFilters,
    onRefresh,
    onOpenItem,
    onToggleFavorite,
    onDeleteItem,
    onSelectTag,
  }: {
    items: Item[];
    totalItems: number;
    error: string | null;
    search: string;
    sort: SortOption;
    kind: FilterKind;
    favoritesOnly: boolean;
    selectedGame: string | null;
    selectedGameArtwork?: GameArtworkInfo | null;
    selectedTag: string | null;
    searchInput?: HTMLInputElement;
    onSearchChange: (value: string) => void;
    onSortChange: (value: SortOption) => void;
    onClearFilters: () => void;
    onRefresh: () => void;
    onOpenItem: (item: Item) => void;
    onToggleFavorite: (item: Item) => void;
    onDeleteItem: (item: Item) => Promise<void>;
    onSelectTag: (tag: string) => void;
  } = $props();

  const PAGE_SIZE = 120;

  let hovered = $state<string | null>(null);
  let confirmingDeleteId = $state<string | null>(null);
  let visibleCount = $state(PAGE_SIZE);
  let sentinel = $state<HTMLDivElement | undefined>(undefined);

  const visibleItems = $derived(items.slice(0, visibleCount));

  // Reset rendered batch size when filters/sort change so switching views is instant.
  $effect(() => {
    // Track filter inputs.
    void items;
    visibleCount = PAGE_SIZE;
  });

  // Load more cards smoothly as the user scrolls near the bottom (5,000+ clips).
  $effect(() => {
    const el = sentinel;
    if (!el || visibleCount >= items.length) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          visibleCount = Math.min(items.length, visibleCount + PAGE_SIZE);
        }
      },
      { rootMargin: '600px' },
    );
    observer.observe(el);
    return () => observer.disconnect();
  });

  const hasFilters = $derived(
    search.trim().length > 0 || kind !== 'all' || favoritesOnly || selectedGame !== null || selectedTag !== null,
  );

  const dateFormatter = $derived(
    new Intl.DateTimeFormat(currentLang(), { dateStyle: 'medium', timeStyle: 'short' }),
  );
  const formatDate = (at: string) => dateFormatter.format(new Date(at));
</script>

<section class="library" aria-label={t('nav-library')}>
  <header class="toolbar">
    <div class="search-wrap">
      <svg class="search-icon" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">
        <circle cx="11" cy="11" r="7" />
        <path d="m20 20-3.5-3.5" stroke-linecap="round" />
      </svg>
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
          class="clear-btn"
          onclick={() => onSearchChange('')}
          aria-label={t('library-search-clear')}
          title={t('library-search-clear')}
        >
          ×
        </button>
      {/if}
    </div>

    <div class="toolbar-right">
      <span class="result-count">{t('library-count', { count: items.length })}</span>
      <label class="sort-wrap">
        <span class="sr-only">{t('library-sort-label')}</span>
        <select
          class="select"
          value={sort}
          aria-label={t('library-sort-label')}
          onchange={(e) => onSortChange(e.currentTarget.value as SortOption)}
        >
          <option value="newest">{t('library-sort-newest')}</option>
          <option value="oldest">{t('library-sort-oldest')}</option>
          <option value="longest">{t('library-sort-longest')}</option>
          <option value="shortest">{t('library-sort-shortest')}</option>
          <option value="game">{t('library-sort-game')}</option>
        </select>
      </label>
      <button class="btn btn-ghost btn-sm" onclick={onRefresh} title={t('library-refresh')} aria-label={t('library-refresh')}>
        ↻
      </button>
    </div>
  </header>

  {#if hasFilters}
    <div class="active-filters">
      {#if kind !== 'all'}
        <span class="chip">{kind === 'clip' ? t('nav-clips') : t('nav-screenshots')}</span>
      {/if}
      {#if favoritesOnly}
        <span class="chip chip-gold">★ {t('nav-favorites')}</span>
      {/if}
      {#if selectedGame}
        <span class="chip">{selectedGame}</span>
      {/if}
      {#if selectedTag}
        <span class="chip">#{selectedTag}</span>
      {/if}
      <button class="btn btn-sm btn-ghost" onclick={onClearFilters}>{t('library-filter-clear')}</button>
    </div>
  {/if}

  <div class="content">
    {#if selectedGame && (selectedGameArtwork?.header || selectedGameArtwork?.cover)}
      <div class="game-banner">
        {#if selectedGameArtwork.header}
          <img class="game-banner-bg" src={convertFileSrc(selectedGameArtwork.header)} alt="" />
        {/if}
        <div class="game-banner-inner">
          {#if selectedGameArtwork.cover}
            <img class="game-cover" src={convertFileSrc(selectedGameArtwork.cover)} alt={selectedGame} />
          {/if}
          <div class="game-banner-meta">
            <h2>{selectedGame}</h2>
            <span class="game-banner-count">{t('library-count', { count: items.length })}</span>
          </div>
        </div>
      </div>
    {/if}
    {#if error}
      <div class="state-box" role="alert">
        <p class="state-title">{t('library-error', { error })}</p>
      </div>
    {:else if totalItems === 0}
      <div class="state-box">
        <div class="state-icon" aria-hidden="true">🎬</div>
        <p class="state-title">{t('library-empty')}</p>
        <p class="state-hint">{t('library-empty-hint')}</p>
      </div>
    {:else if items.length === 0}
      <div class="state-box">
        <p class="state-title">{t('library-no-results')}</p>
        <button class="btn btn-primary" onclick={onClearFilters}>{t('library-filter-clear')}</button>
      </div>
    {:else}
      <div class="grid" role="list">
        {#each visibleItems as item (item.id)}
          <article
            class="card"
            role="listitem"
            onmouseenter={() => (hovered = item.id)}
            onmouseleave={() => (hovered = null)}
          >
            <div class="media-wrap">
              <button class="media-trigger" onclick={() => onOpenItem(item)} aria-label={`${item.game.name} · ${formatDate(item.created_at)}`}>
                {#if hovered === item.id && item.kind !== 'screenshot'}
                  <!-- Hover preview (LIB-03): the clip itself, muted. -->
                  <video
                    src={convertFileSrc(item.path)}
                    poster={item.thumbnail ? convertFileSrc(item.thumbnail) : undefined}
                    muted
                    autoplay
                    loop
                  ></video>
                {:else if item.kind === 'screenshot'}
                  <img src={convertFileSrc(item.path)} alt="" loading="lazy" />
                {:else if item.thumbnail}
                  <img src={convertFileSrc(item.thumbnail)} alt="" loading="lazy" />
                {:else}
                  <span class="blank"></span>
                {/if}
                <span class="badge-duration">
                  {item.kind === 'screenshot' ? t('library-screenshot') : clock(item.duration_ms)}
                </span>
                {#if item.video?.height && item.kind !== 'screenshot'}
                  <span class="badge-quality">{item.video.height}p{item.video.fps ? ` ${item.video.fps}` : ''}</span>
                {/if}
              </button>

              <button
                class="fav-btn"
                class:is-fav={item.favorite}
                onclick={(e) => {
                  e.stopPropagation();
                  onToggleFavorite(item);
                }}
                aria-label={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
                title={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
              >
                {item.favorite ? '★' : '☆'}
              </button>

              <button
                class="del-btn"
                class:confirming={confirmingDeleteId === item.id}
                onclick={(e) => {
                  e.stopPropagation();
                  if (confirmingDeleteId === item.id) {
                    confirmingDeleteId = null;
                    void onDeleteItem(item);
                  } else {
                    confirmingDeleteId = item.id;
                  }
                }}
                onblur={() => {
                  if (confirmingDeleteId === item.id) confirmingDeleteId = null;
                }}
                aria-label={confirmingDeleteId === item.id ? t('clip-delete-confirm') : t('clip-delete')}
                title={confirmingDeleteId === item.id ? t('clip-delete-confirm') : t('clip-delete')}
              >
                {confirmingDeleteId === item.id ? t('clip-delete-confirm') : '🗑'}
              </button>
            </div>

            <div class="card-body">
              <button class="card-title-btn" onclick={() => onOpenItem(item)}>
                <span class="game-name">{item.game.name}</span>
                <span class="meta-date">{formatDate(item.created_at)}</span>
              </button>
              {#if item.tags && item.tags.length > 0}
                <div class="card-tags">
                  {#each item.tags.slice(0, 3) as tag (tag)}
                    <button class="mini-tag" onclick={() => onSelectTag(tag)}>#{tag}</button>
                  {/each}
                  {#if item.tags.length > 3}
                    <span class="mini-tag-more">+{item.tags.length - 3}</span>
                  {/if}
                </div>
              {/if}
            </div>
          </article>
        {/each}
      </div>
      {#if visibleCount < items.length}
        <div class="load-sentinel" bind:this={sentinel} aria-hidden="true"></div>
      {/if}
    {/if}
  </div>
</section>

<style>
  .library {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 20px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-app);
  }

  .search-wrap {
    position: relative;
    flex: 1;
    max-width: 420px;
    display: flex;
    align-items: center;
  }

  .search-icon {
    position: absolute;
    left: 11px;
    color: var(--text-muted);
    pointer-events: none;
  }

  .search-input {
    width: 100%;
    padding-left: 34px;
    padding-right: 30px;
  }

  .clear-btn {
    position: absolute;
    right: 6px;
    border: 0;
    background: transparent;
    color: var(--text-muted);
    font-size: 16px;
    cursor: pointer;
    padding: 2px 6px;
    border-radius: 4px;
  }

  .clear-btn:hover {
    color: var(--text-primary);
    background: var(--bg-surface-hover);
  }

  .toolbar-right {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .result-count {
    font-size: 12.5px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .active-filters {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    padding: 8px 20px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-surface);
  }

  .chip {
    padding: 3px 10px;
    border-radius: var(--radius-pill);
    background: var(--accent-soft);
    color: var(--accent);
    font-size: 12px;
    font-weight: 600;
  }

  .chip-gold {
    background: var(--gold-soft);
    color: var(--gold);
  }

  .content {
    flex: 1;
    overflow-y: auto;
    padding: 18px 20px 28px;
  }

  .game-banner {
    position: relative;
    overflow: hidden;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    margin-bottom: 18px;
    min-height: 112px;
    display: flex;
    align-items: center;
  }

  .game-banner-bg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0.28;
    filter: blur(2px);
    pointer-events: none;
  }

  .game-banner-inner {
    position: relative;
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 14px 18px;
  }

  .game-cover {
    width: 58px;
    height: 86px;
    object-fit: cover;
    border-radius: var(--radius-sm);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.35);
    flex-shrink: 0;
  }

  .game-banner-meta h2 {
    margin: 0 0 4px;
    font-size: 20px;
    font-weight: 700;
  }

  .game-banner-count {
    font-size: 13px;
    color: var(--text-secondary);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 16px;
  }

  .card {
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-md);
    overflow: hidden;
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-sm);
    transition: transform 140ms ease, border-color 140ms ease, box-shadow 140ms ease;
    /* Smooth scrolling with 5,000+ clips (Phase 2 exit criterion). */
    content-visibility: auto;
    contain-intrinsic-size: auto 230px;
  }

  .card:hover {
    transform: translateY(-2px);
    border-color: var(--border-strong);
    box-shadow: var(--shadow-md);
  }

  .media-wrap {
    position: relative;
    width: 100%;
    aspect-ratio: 16 / 9;
    background: var(--bg-media);
  }

  .media-trigger {
    display: block;
    width: 100%;
    height: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    cursor: pointer;
    position: relative;
  }

  .media-trigger img,
  .media-trigger video,
  .blank {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .badge-duration {
    position: absolute;
    right: 8px;
    bottom: 8px;
    padding: 2px 7px;
    border-radius: 5px;
    background: rgba(8, 10, 14, 0.82);
    color: #f8fafc;
    font-size: 11.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    backdrop-filter: blur(4px);
  }

  .badge-quality {
    position: absolute;
    left: 8px;
    bottom: 8px;
    padding: 2px 6px;
    border-radius: 5px;
    background: rgba(8, 10, 14, 0.72);
    color: #cbd5e1;
    font-size: 10.5px;
    font-weight: 600;
    backdrop-filter: blur(4px);
  }

  .fav-btn {
    position: absolute;
    top: 8px;
    right: 8px;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    border: 0;
    background: rgba(8, 10, 14, 0.68);
    color: #e2e8f0;
    font-size: 15px;
    line-height: 1;
    display: grid;
    place-items: center;
    cursor: pointer;
    opacity: 0;
    transition: opacity 120ms ease, background 120ms ease, color 120ms ease;
    backdrop-filter: blur(4px);
  }

  .card:hover .fav-btn,
  .fav-btn.is-fav,
  .fav-btn:focus-visible {
    opacity: 1;
  }

  .fav-btn.is-fav {
    color: var(--gold);
  }

  .fav-btn:hover {
    background: rgba(8, 10, 14, 0.9);
  }

  .del-btn {
    position: absolute;
    top: 8px;
    left: 8px;
    min-width: 28px;
    height: 28px;
    padding: 0 7px;
    border-radius: 999px;
    border: 0;
    background: rgba(8, 10, 14, 0.68);
    color: #e2e8f0;
    font-size: 13px;
    line-height: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    opacity: 0;
    transition: opacity 120ms ease, background 120ms ease, color 120ms ease;
    backdrop-filter: blur(4px);
  }

  .card:hover .del-btn,
  .del-btn.confirming,
  .del-btn:focus-visible {
    opacity: 1;
  }

  .del-btn:hover,
  .del-btn.confirming {
    background: var(--danger);
    color: #fff;
    font-size: 11.5px;
    font-weight: 600;
  }

  .card-body {
    padding: 10px 12px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .card-title-btn {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 0;
    border: 0;
    background: transparent;
    text-align: left;
    cursor: pointer;
  }

  .game-name {
    font-weight: 600;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta-date {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .card-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .mini-tag {
    border: 0;
    padding: 2px 7px;
    border-radius: var(--radius-pill);
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    font-size: 11px;
    cursor: pointer;
  }

  .mini-tag:hover {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .mini-tag-more {
    font-size: 11px;
    color: var(--text-muted);
    padding: 2px 4px;
  }

  .state-box {
    max-width: 440px;
    margin: 72px auto;
    text-align: center;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
  }

  .state-icon {
    font-size: 36px;
    opacity: 0.7;
  }

  .state-title {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .state-hint {
    margin: 0;
    color: var(--text-secondary);
    font-size: 13px;
  }
</style>
