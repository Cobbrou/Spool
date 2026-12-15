<script lang="ts">
  import Clapperboard from '@lucide/svelte/icons/clapperboard';
  import PanelRightOpen from '@lucide/svelte/icons/panel-right-open';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Star from '@lucide/svelte/icons/star';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { clock } from '../format';
  import { currentLang, t } from '../i18n.svelte';
  import type { FilterKind, GameArtworkInfo, Item, SortOption } from '../types';
  import Dropdown from './Dropdown.svelte';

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
    selectedId,
    inspectorOpen,
    onSortChange,
    onClearFilters,
    onRefresh,
    onSelectItem,
    onOpenItem,
    onToggleFavorite,
    onSelectTag,
    onShowInspector,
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
    /// The item shown in the inspector, outlined in the grid.
    selectedId: string | null;
    inspectorOpen: boolean;
    onSortChange: (value: SortOption) => void;
    onClearFilters: () => void;
    onRefresh: () => void;
    onSelectItem: (item: Item) => void;
    onOpenItem: (item: Item) => void;
    onToggleFavorite: (item: Item) => void;
    onSelectTag: (tag: string) => void;
    onShowInspector: () => void;
  } = $props();

  const PAGE_SIZE = 120;
  const HOVER_DELAY_MS = 300;

  let hovered = $state<string | null>(null);
  let hoverTimer: ReturnType<typeof setTimeout> | null = null;
  let visibleCount = $state(PAGE_SIZE);
  let sentinel = $state<HTMLDivElement | undefined>(undefined);

  function startHover(id: string) {
    if (hoverTimer !== null) clearTimeout(hoverTimer);
    hoverTimer = setTimeout(() => {
      hovered = id;
      hoverTimer = null;
    }, HOVER_DELAY_MS);
  }

  function stopHover(id: string) {
    if (hoverTimer !== null) {
      clearTimeout(hoverTimer);
      hoverTimer = null;
    }
    if (hovered === id) hovered = null;
  }

  $effect(() => () => {
    if (hoverTimer !== null) {
      clearTimeout(hoverTimer);
      hoverTimer = null;
    }
  });

  const visibleItems = $derived(items.slice(0, visibleCount));

  // Reset rendered batch size when filters/sort change (not when toggling a
  // favorite, deleting a clip, or refreshing the list on window focus).
  $effect(() => {
    void [search, sort, kind, favoritesOnly, selectedGame, selectedTag];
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

  const sortOptions = $derived<{ value: SortOption; label: string }[]>([
    { value: 'newest', label: t('library-sort-newest') },
    { value: 'oldest', label: t('library-sort-oldest') },
    { value: 'longest', label: t('library-sort-longest') },
    { value: 'shortest', label: t('library-sort-shortest') },
    { value: 'game', label: t('library-sort-game') },
  ]);

  const dateFormatter = $derived(
    new Intl.DateTimeFormat(currentLang(), { dateStyle: 'medium', timeStyle: 'short' }),
  );
  const formatDate = (at: string) => dateFormatter.format(new Date(at));
</script>

<section class="library" aria-label={t('nav-library')}>
  <header class="toolbar">
    <div class="toolbar-left">
      <span class="result-count mono">{t('library-count', { count: items.length })}</span>
      {#if hasFilters}
        {#if kind !== 'all'}
          <span class="chip">{kind === 'clip' ? t('nav-clips') : t('nav-screenshots')}</span>
        {/if}
        {#if favoritesOnly}
          <span class="chip"><Star size={12} aria-hidden="true" />{t('nav-favorites')}</span>
        {/if}
        {#if selectedGame}
          <span class="chip">{selectedGame}</span>
        {/if}
        {#if selectedTag}
          <span class="chip">#{selectedTag}</span>
        {/if}
        {#if search.trim()}
          <span class="chip">“{search.trim()}”</span>
        {/if}
        <button class="btn btn-sm btn-ghost" onclick={onClearFilters}>{t('library-filter-clear')}</button>
      {/if}
    </div>

    <div class="toolbar-right">
      <Dropdown value={sort} options={sortOptions} onchange={onSortChange} ariaLabel={t('library-sort-label')} />
      <button
        class="btn btn-ghost btn-icon"
        onclick={onRefresh}
        title={t('library-refresh')}
        aria-label={t('library-refresh')}
      >
        <RefreshCw />
      </button>
      {#if !inspectorOpen}
        <button
          class="btn btn-ghost btn-icon"
          onclick={onShowInspector}
          title={t('inspector-show')}
          aria-label={t('inspector-show')}
        >
          <PanelRightOpen />
        </button>
      {/if}
    </div>
  </header>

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
            <span class="game-banner-count mono">{t('library-count', { count: items.length })}</span>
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
        <Clapperboard size={32} class="state-icon" aria-hidden="true" />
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
          {@const selected = item.id === selectedId}
          {@const screenshot = item.kind === 'screenshot'}
          <article
            class="card"
            class:selected
            role="listitem"
            onmouseenter={() => !screenshot && startHover(item.id)}
            onmouseleave={() => stopHover(item.id)}
          >
            <div class="media-wrap">
              <!-- Click selects (shown in the inspector), double-click opens the player. -->
              <button
                class="media-trigger"
                aria-current={selected}
                onclick={() => onSelectItem(item)}
                ondblclick={() => onOpenItem(item)}
                aria-label={`${item.title ?? item.game.name} · ${formatDate(item.created_at)}`}
              >
                {#if hovered === item.id && !screenshot}
                  <!-- Hover preview (LIB-03): the clip itself, muted. -->
                  <video
                    src={convertFileSrc(item.path)}
                    poster={item.thumbnail ? convertFileSrc(item.thumbnail) : undefined}
                    muted
                    autoplay
                    loop
                    onerror={() => {
                      if (hovered === item.id) hovered = null;
                    }}
                  ></video>
                {:else if item.thumbnail}
                  <img
                    src={convertFileSrc(item.thumbnail)}
                    alt=""
                    loading="lazy"
                    onerror={(e) => {
                      (e.currentTarget as HTMLImageElement).style.visibility = 'hidden';
                    }}
                  />
                {:else if screenshot}
                  <img
                    src={convertFileSrc(item.path)}
                    alt=""
                    loading="lazy"
                    onerror={(e) => {
                      (e.currentTarget as HTMLImageElement).style.visibility = 'hidden';
                    }}
                  />
                {:else}
                  <span class="blank"></span>
                {/if}
                {#if screenshot}
                  <span class="badge badge-right">{t('library-screenshot')}</span>
                {:else}
                  <span class="badge badge-right mono">{clock(item.duration_ms)}</span>
                  {#if item.video?.height}
                    <span class="badge badge-left mono">{item.video.height}p{item.video.fps ? ` ${item.video.fps}` : ''}</span>
                  {/if}
                {/if}
              </button>

              <button
                class="fav-btn"
                class:is-fav={item.favorite}
                aria-pressed={item.favorite}
                onclick={() => onToggleFavorite(item)}
                aria-label={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
                title={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
              >
                <Star size={14} fill={item.favorite ? 'currentColor' : 'none'} />
              </button>
            </div>

            <div class="card-body">
              <!-- The same as the picture above, out of the tab order. -->
              <button
                class="card-title-btn"
                tabindex="-1"
                onclick={() => onSelectItem(item)}
                ondblclick={() => onOpenItem(item)}
              >
                <span class="game-name">{item.title ?? item.game.name}</span>
                <span class="meta-date mono">{formatDate(item.created_at)}</span>
              </button>
              {#if item.tags && item.tags.length > 0}
                <div class="card-tags">
                  {#each item.tags.slice(0, 3) as tag (tag)}
                    <button class="mini-tag" onclick={() => onSelectTag(tag)}>#{tag}</button>
                  {/each}
                  {#if item.tags.length > 3}
                    <span class="mini-tag-more mono">+{item.tags.length - 3}</span>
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
    min-height: 44px;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 4px 12px 4px 16px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .toolbar-left {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    flex-wrap: wrap;
  }

  .toolbar-right {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .result-count {
    margin-right: 6px;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 8px;
    border-radius: var(--radius-pill);
    border: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: 12px;
  }

  .chip :global(svg) {
    color: var(--accent);
  }

  .content {
    flex: 1;
    overflow-y: auto;
    padding: 16px;
  }

  .game-banner {
    position: relative;
    overflow: hidden;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
    margin-bottom: 16px;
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
    flex-shrink: 0;
  }

  .game-banner-meta h2 {
    margin: 0 0 4px;
    font-size: 18px;
    font-weight: 600;
  }

  .game-banner-count {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 12px;
  }

  .card {
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-md);
    overflow: hidden;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    transition: border-color 120ms ease, box-shadow 120ms ease;
    /* Smooth scrolling with 5,000+ clips (Phase 2 exit criterion). */
    content-visibility: auto;
    contain-intrinsic-size: auto 230px;
  }

  .card:hover {
    border-color: var(--border-strong);
  }

  .card.selected {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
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

  .media-trigger:focus-visible {
    box-shadow: inset 0 0 0 2px var(--accent);
  }

  .media-trigger img,
  .media-trigger video,
  .blank {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .badge {
    position: absolute;
    bottom: 6px;
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    background: var(--media-scrim);
    color: var(--text-on-media);
    font-size: 11px;
  }

  .badge-right {
    right: 6px;
  }

  .badge-left {
    left: 6px;
  }

  .fav-btn {
    position: absolute;
    top: 6px;
    right: 6px;
    width: 26px;
    height: 26px;
    border-radius: var(--radius-sm);
    border: 0;
    background: var(--media-scrim);
    color: var(--text-on-media);
    display: grid;
    place-items: center;
    cursor: pointer;
    opacity: 0;
    transition: opacity 120ms ease;
  }

  .card:hover .fav-btn,
  .fav-btn.is-fav,
  .fav-btn:focus-visible {
    opacity: 1;
  }

  .fav-btn.is-fav {
    color: var(--accent);
  }

  .card-body {
    padding: 8px 10px 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .card-title-btn {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 2px 8px;
    padding: 0;
    border: 0;
    background: transparent;
    text-align: left;
    cursor: pointer;
  }

  .game-name {
    font-weight: 500;
    color: var(--text-primary);
  }

  .meta-date {
    font-size: 11px;
    color: var(--text-secondary);
  }

  .card-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .mini-tag {
    border: 1px solid var(--border-subtle);
    padding: 1px 6px;
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text-secondary);
    font-size: 11px;
    cursor: pointer;
  }

  .mini-tag:hover {
    border-color: var(--accent);
    color: var(--text-primary);
  }

  .mini-tag-more {
    font-size: 11px;
    color: var(--text-secondary);
    padding: 1px 4px;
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

  .state-box :global(.state-icon) {
    color: var(--text-secondary);
  }

  .state-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .state-hint {
    margin: 0;
    color: var(--text-secondary);
  }
</style>
