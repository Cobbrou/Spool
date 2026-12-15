<script lang="ts">
  // The library (LIB-01..06, LIB-09) and its power views (LIB-13): a grid or a
  // compact list, grouped by day when sorted by date, with multi-selection
  // (click, Ctrl+click, Shift+click, Ctrl+A, Escape), batch actions, a context
  // menu (right click, the Menu key or Shift+F10) and arrow-key navigation
  // between the items (EDT-12): Enter opens, Ctrl+arrows move without
  // selecting and Ctrl+Space adds to the selection.
  import Check from '@lucide/svelte/icons/check';
  import Clapperboard from '@lucide/svelte/icons/clapperboard';
  import Copy from '@lucide/svelte/icons/copy';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import LayoutGrid from '@lucide/svelte/icons/layout-grid';
  import List from '@lucide/svelte/icons/list';
  import PanelRightOpen from '@lucide/svelte/icons/panel-right-open';
  import Play from '@lucide/svelte/icons/play';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Star from '@lucide/svelte/icons/star';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { tick, untrack } from 'svelte';
  import { clock } from '../format';
  import { currentLang, t } from '../i18n.svelte';
  import { copyItem, openItemFolder } from '../lib/actions';
  import { createdAtMs } from '../lib/filter';
  import { type Direction, dayStart, formatBytes, groupByDay, moveInGrid, rangeIds } from '../lib/library';
  import type { FilterKind, GameArtworkInfo, Item, SortOption } from '../types';
  import ContextMenu, { type MenuEntry } from './ContextMenu.svelte';
  import Dropdown from './Dropdown.svelte';
  import TagInput from './TagInput.svelte';

  type Layout = 'grid' | 'list';
  type Toast = (text: string, tone?: 'info' | 'success' | 'error') => void;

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
    selection,
    allTags,
    inspectorOpen,
    onSortChange,
    onClearFilters,
    onRefresh,
    onSelectionChange,
    onOpenItem,
    onToggleFavorite,
    onSelectTag,
    onShowInspector,
    onBatchFavorite,
    onBatchTag,
    onBatchDelete,
    onToast,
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
    /// The item shown in the inspector, outlined in the grid, and the one
    /// that keyboard focus starts from.
    selectedId: string | null;
    /// Every selected item's ID; batch actions apply when there are several.
    selection: string[];
    /// Every tag of the library, most used first, for suggestions.
    allTags: string[];
    inspectorOpen: boolean;
    onSortChange: (value: SortOption) => void;
    onClearFilters: () => void;
    onRefresh: () => void;
    /// The new selection and the item to show in the inspector.
    onSelectionChange: (ids: string[], focusId: string | null) => void;
    onOpenItem: (item: Item) => void;
    onToggleFavorite: (item: Item) => void;
    onSelectTag: (tag: string) => void;
    onShowInspector: () => void;
    onBatchFavorite: (items: Item[], favorite: boolean) => Promise<void>;
    onBatchTag: (items: Item[], tag: string) => Promise<void>;
    /// Deletes the items, one or several, already confirmed.
    onBatchDelete: (items: Item[]) => Promise<void>;
    onToast: Toast;
  } = $props();

  const PAGE_SIZE = 120;
  const HOVER_DELAY_MS = 300;
  const LAYOUT_KEY = 'spool.library.layout';

  let hovered = $state<string | null>(null);
  let hoverTimer: ReturnType<typeof setTimeout> | null = null;
  let visibleCount = $state(PAGE_SIZE);
  let sentinel = $state<HTMLDivElement | undefined>(undefined);
  let layout = $state<Layout>(localStorage.getItem(LAYOUT_KEY) === 'list' ? 'list' : 'grid');
  let itemsBox = $state<HTMLDivElement | undefined>(undefined);
  // Where Shift+click and Shift+arrows extend the selection from.
  let anchorId: string | null = null;
  let confirmBatchDelete = $state(false);
  let batchBusy = $state(false);
  let menu = $state<{ x: number; y: number; item: Item; origin: HTMLElement | null } | null>(null);
  let menuConfirm = $state(false);

  $effect(() => {
    localStorage.setItem(LAYOUT_KEY, layout);
  });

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

  // Reset rendered batch size when filters/sort change (not when toggling a
  // favorite, deleting a clip, or refreshing the list on window focus).
  $effect(() => {
    void [search, sort, kind, favoritesOnly, selectedGame, selectedTag];
    visibleCount = PAGE_SIZE;
  });

  // Items new filters hide leave the selection: none comes back selected.
  $effect(() => {
    void [search, kind, favoritesOnly, selectedGame, selectedTag];
    untrack(() => {
      if (selection.length > 1) onSelectionChange(selectedId ? [selectedId] : [], selectedId);
    });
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

  const selectedSet = $derived(new Set(selection));
  // Batch actions only reach the selected items that the filters show.
  const selectedItems = $derived(items.filter((i) => selectedSet.has(i.id)));
  const multi = $derived(selectedItems.length > 1);
  const allFavorite = $derived(selectedItems.every((i) => i.favorite));

  $effect(() => {
    void selectedItems.length;
    confirmBatchDelete = false;
  });

  // Day headers when sorted by date; one unnamed section otherwise. Only the
  // first `visibleCount` items are rendered.
  type Section = { day: number | null; total: number; items: Item[] };
  const sections = $derived.by((): Section[] => {
    const groups =
      sort === 'newest' || sort === 'oldest'
        ? groupByDay(items).map((g) => ({ day: g.day as number | null, items: g.items }))
        : [{ day: null, items }];
    const out: Section[] = [];
    let left = visibleCount;
    for (const group of groups) {
      if (left <= 0) break;
      out.push({ day: group.day, total: group.items.length, items: group.items.slice(0, left) });
      left -= group.items.length;
    }
    return out;
  });
  const renderedIds = $derived(sections.flatMap((s) => s.items.map((i) => i.id)));
  // The one item in the tab order (roving tabindex): the inspector's item, or
  // the first one when it is not rendered.
  const tabStopId = $derived(selectedId && renderedIds.includes(selectedId) ? selectedId : (renderedIds[0] ?? null));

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
  const dayFormatter = $derived(new Intl.DateTimeFormat(currentLang(), { dateStyle: 'full' }));
  const formatDate = (at: string) => dateFormatter.format(new Date(at));

  function dayLabel(day: number): string {
    const today = dayStart(Date.now());
    if (day === today) return t('library-day-today');
    // Not today - 24 h: a day can last 23 or 25 hours.
    if (day === dayStart(today - 1)) return t('library-day-yesterday');
    return dayFormatter.format(new Date(day));
  }

  function select(item: Item, e: { shiftKey: boolean; ctrlKey: boolean; metaKey: boolean }) {
    if (e.shiftKey) {
      onSelectionChange(rangeIds(items, anchorId ?? selectedId, item.id), item.id);
      return;
    }
    if (e.ctrlKey || e.metaKey) {
      const base = selection.length > 0 ? selection : selectedId ? [selectedId] : [];
      const next = base.includes(item.id) ? base.filter((id) => id !== item.id) : [...base, item.id];
      anchorId = item.id;
      onSelectionChange(next, item.id);
      return;
    }
    anchorId = item.id;
    onSelectionChange([item.id], item.id);
  }

  function navButtons(): HTMLElement[] {
    return Array.from(itemsBox?.querySelectorAll<HTMLElement>('[data-nav]') ?? []);
  }

  function itemOf(el: Element | null): Item | undefined {
    const id = (el as HTMLElement | null)?.dataset.nav;
    return id ? items.find((i) => i.id === id) : undefined;
  }

  function onItemsKeydown(e: KeyboardEvent) {
    const target = e.target as HTMLElement;
    if (!target.dataset.nav) return;
    const current = itemOf(target);
    if (!current) return;
    const arrows: Record<string, Direction> = {
      ArrowLeft: 'left',
      ArrowRight: 'right',
      ArrowUp: 'up',
      ArrowDown: 'down',
    };
    const buttons = navButtons();
    const from = buttons.indexOf(target);
    let to: number | null = null;
    if (e.key in arrows) {
      to = moveInGrid(
        buttons.map((b) => b.getBoundingClientRect()),
        from,
        arrows[e.key],
      );
    } else if (e.key === 'Home') {
      to = 0;
    } else if (e.key === 'End') {
      to = buttons.length - 1;
    } else if (e.key === 'Enter') {
      e.preventDefault();
      onOpenItem(current);
      return;
    } else if (e.key === ' ' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      select(current, { shiftKey: false, ctrlKey: true, metaKey: false });
      return;
    } else if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) {
      e.preventDefault();
      const r = target.getBoundingClientRect();
      openMenu(current, r.left + 12, r.top + 12, target);
      return;
    } else {
      return;
    }
    e.preventDefault();
    const next = buttons[to];
    const nextItem = itemOf(next);
    if (!next || !nextItem) return;
    next.focus();
    next.scrollIntoView({ block: 'nearest' });
    // Ctrl moves the focus alone, to pick items with Ctrl+Space.
    if (!e.ctrlKey && !e.metaKey) select(nextItem, { shiftKey: e.shiftKey, ctrlKey: false, metaKey: false });
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if (menu) return;
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || (e.target as HTMLElement | null)?.isContentEditable) return;
    // Not from a dialog over the library (the first-run wizard).
    if ((e.target as HTMLElement | null)?.closest('[role="dialog"]')) return;
    if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 'a') {
      e.preventDefault();
      onSelectionChange(
        items.map((i) => i.id),
        selectedId,
      );
    } else if (e.key === 'Escape' && selection.length > 1) {
      onSelectionChange(selectedId ? [selectedId] : [], selectedId);
    }
  }

  function openMenu(item: Item, x: number, y: number, origin: HTMLElement | null) {
    // Right-clicking outside the selection selects that item alone.
    if (!selectedSet.has(item.id)) {
      anchorId = item.id;
      onSelectionChange([item.id], item.id);
    }
    menuConfirm = false;
    menu = { x, y, item, origin };
  }

  async function closeMenu() {
    const origin = menu?.origin ?? null;
    menu = null;
    menuConfirm = false;
    await tick();
    origin?.focus();
  }

  const menuEntries = $derived.by((): MenuEntry[] => {
    if (!menu) return [];
    const item = menu.item;
    const targets = selectedSet.has(item.id) && multi ? selectedItems : [item];
    const confirmDelete = (): boolean => {
      if (!menuConfirm) {
        menuConfirm = true;
        return true;
      }
      void onBatchDelete(targets);
      return false;
    };
    if (targets.length > 1) {
      const everyFavorite = targets.every((i) => i.favorite);
      return [
        {
          label: everyFavorite ? t('library-favorite-remove') : t('library-favorite-add'),
          icon: Star,
          run: () => void onBatchFavorite(targets, !everyFavorite),
        },
        {
          label: menuConfirm
            ? t('library-delete-selected-confirm', { count: targets.length })
            : t('library-delete-selected', { count: targets.length }),
          icon: Trash2,
          danger: true,
          run: confirmDelete,
        },
      ];
    }
    return [
      { label: t('inspector-open'), icon: Play, run: () => onOpenItem(item) },
      {
        label: item.favorite ? t('library-favorite-remove') : t('library-favorite-add'),
        icon: Star,
        run: () => onToggleFavorite(item),
      },
      { label: t('copy'), icon: Copy, run: () => void copyItem(item, onToast) },
      { label: t('player-open-folder'), icon: FolderOpen, run: () => void openItemFolder(item, onToast) },
      {
        label: menuConfirm ? t('clip-delete-confirm') : t('clip-delete'),
        icon: Trash2,
        danger: true,
        run: confirmDelete,
      },
    ];
  });

  async function batchDelete() {
    if (!confirmBatchDelete) {
      confirmBatchDelete = true;
      return;
    }
    batchBusy = true;
    try {
      await onBatchDelete(selectedItems);
    } finally {
      batchBusy = false;
      confirmBatchDelete = false;
    }
  }

  async function batch(run: () => Promise<void>) {
    batchBusy = true;
    try {
      await run();
    } finally {
      batchBusy = false;
    }
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

{#snippet media(item: Item, preview: boolean)}
  {@const screenshot = item.kind === 'screenshot'}
  {#if preview && hovered === item.id && !screenshot}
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
  {:else if item.thumbnail || screenshot}
    <img
      src={convertFileSrc(item.thumbnail ?? item.path)}
      alt=""
      loading="lazy"
      onerror={(e) => {
        (e.currentTarget as HTMLImageElement).style.visibility = 'hidden';
      }}
    />
  {:else}
    <span class="blank"></span>
  {/if}
{/snippet}

{#snippet favButton(item: Item)}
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
{/snippet}

{#snippet tagList(item: Item, max: number)}
  {#if item.tags && item.tags.length > 0}
    <div class="card-tags">
      {#each item.tags.slice(0, max) as tag (tag)}
        <button class="mini-tag" onclick={() => onSelectTag(tag)}>#{tag}</button>
      {/each}
      {#if item.tags.length > max}
        <span class="mini-tag-more mono">+{item.tags.length - max}</span>
      {/if}
    </div>
  {/if}
{/snippet}

{#snippet card(item: Item)}
  {@const inSelection = selectedSet.has(item.id)}
  {@const selected = item.id === selectedId || inSelection}
  {@const screenshot = item.kind === 'screenshot'}
  <article
    class="card"
    class:selected
    role="listitem"
    onmouseenter={() => !screenshot && startHover(item.id)}
    onmouseleave={() => stopHover(item.id)}
    oncontextmenu={(e) => {
      e.preventDefault();
      openMenu(item, e.clientX, e.clientY, e.currentTarget.querySelector<HTMLElement>('[data-nav]'));
    }}
  >
    <div class="media-wrap">
      <!-- Click selects (shown in the inspector), double-click opens the player. -->
      <button
        class="media-trigger"
        data-nav={item.id}
        tabindex={item.id === tabStopId ? 0 : -1}
        aria-current={item.id === selectedId}
        aria-pressed={multi ? inSelection : undefined}
        onclick={(e) => select(item, e)}
        ondblclick={() => onOpenItem(item)}
        aria-label={`${item.title ?? item.game.name} · ${formatDate(item.created_at)}`}
      >
        {@render media(item, true)}
        {#if screenshot}
          <span class="badge badge-right">{t('library-screenshot')}</span>
        {:else}
          <span class="badge badge-right mono">{clock(item.duration_ms)}</span>
          {#if item.video?.height}
            <span class="badge badge-left mono">{item.video.height}p{item.video.fps ? ` ${item.video.fps}` : ''}</span>
          {/if}
        {/if}
        {#if multi && inSelection}
          <span class="check" aria-hidden="true"><Check size={14} /></span>
        {/if}
      </button>
      {@render favButton(item)}
    </div>

    <div class="card-body">
      <!-- The same as the picture above, out of the tab order. -->
      <button
        class="card-title-btn"
        tabindex="-1"
        onclick={(e) => select(item, e)}
        ondblclick={() => onOpenItem(item)}
      >
        <span class="game-name">{item.title ?? item.game.name}</span>
        <span class="meta-date mono">{formatDate(item.created_at)}</span>
      </button>
      {@render tagList(item, 3)}
    </div>
  </article>
{/snippet}

{#snippet row(item: Item)}
  {@const inSelection = selectedSet.has(item.id)}
  {@const selected = item.id === selectedId || inSelection}
  {@const screenshot = item.kind === 'screenshot'}
  <article
    class="row"
    class:selected
    role="listitem"
    oncontextmenu={(e) => {
      e.preventDefault();
      openMenu(item, e.clientX, e.clientY, e.currentTarget.querySelector<HTMLElement>('[data-nav]'));
    }}
  >
    <button
      class="row-main"
      data-nav={item.id}
      tabindex={item.id === tabStopId ? 0 : -1}
      aria-current={item.id === selectedId}
      aria-pressed={multi ? inSelection : undefined}
      onclick={(e) => select(item, e)}
      ondblclick={() => onOpenItem(item)}
      aria-label={`${item.title ?? item.game.name} · ${formatDate(item.created_at)}`}
    >
      <span class="row-thumb">
        {@render media(item, false)}
        {#if multi && inSelection}
          <span class="check" aria-hidden="true"><Check size={12} /></span>
        {/if}
      </span>
      <span class="row-title">
        <span class="game-name">{item.title ?? item.game.name}</span>
        {#if item.title}
          <span class="row-sub">{item.game.name}</span>
        {/if}
      </span>
      <span class="row-cell mono">{formatDate(item.created_at)}</span>
      <span class="row-cell mono">{screenshot ? t('library-screenshot') : clock(item.duration_ms)}</span>
      <span class="row-cell mono">{item.video?.height ? `${item.video.height}p${item.video.fps && !screenshot ? ` ${item.video.fps}` : ''}` : ''}</span>
      <span class="row-cell mono">{item.size_bytes ? formatBytes(item.size_bytes, currentLang()) : ''}</span>
    </button>
    {@render tagList(item, 2)}
    {@render favButton(item)}
  </article>
{/snippet}

<section class="library" aria-label={t('nav-library')}>
  <header class="toolbar">
    <div class="toolbar-left">
      {#if multi}
        <span class="result-count mono" aria-live="polite">{t('library-selected', { count: selectedItems.length })}</span>
        <button
          class="btn btn-sm"
          disabled={batchBusy}
          onclick={() => batch(() => onBatchFavorite(selectedItems, !allFavorite))}
        >
          <Star size={14} fill={allFavorite ? 'currentColor' : 'none'} aria-hidden="true" />
          {allFavorite ? t('library-favorite-remove') : t('library-favorite-add')}
        </button>
        <div class="batch-tag">
          <TagInput
            suggestions={allTags}
            placeholder={t('tags-placeholder')}
            ariaLabel={t('library-tag-selected')}
            onAdd={(tag) => batch(() => onBatchTag(selectedItems, tag))}
          />
        </div>
        <button
          class="btn btn-sm"
          class:btn-danger={confirmBatchDelete}
          disabled={batchBusy}
          onclick={batchDelete}
          onblur={() => (confirmBatchDelete = false)}
        >
          <Trash2 size={14} aria-hidden="true" />
          {confirmBatchDelete
            ? t('library-delete-selected-confirm', { count: selectedItems.length })
            : t('library-delete-selected', { count: selectedItems.length })}
        </button>
        <button
          class="btn btn-ghost btn-icon"
          onclick={() => onSelectionChange(selectedId ? [selectedId] : [], selectedId)}
          aria-label={t('library-select-clear')}
          title={t('library-select-clear')}
        >
          <X />
        </button>
      {:else}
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
      {/if}
    </div>

    <div class="toolbar-right">
      <Dropdown value={sort} options={sortOptions} onchange={onSortChange} ariaLabel={t('library-sort-label')} />
      <div class="segmented" role="group" aria-label={t('library-layout')}>
        <button
          class="btn btn-ghost btn-icon"
          class:on={layout === 'grid'}
          aria-pressed={layout === 'grid'}
          onclick={() => (layout = 'grid')}
          title={t('library-layout-grid')}
          aria-label={t('library-layout-grid')}
        >
          <LayoutGrid />
        </button>
        <button
          class="btn btn-ghost btn-icon"
          class:on={layout === 'list'}
          aria-pressed={layout === 'list'}
          onclick={() => (layout = 'list')}
          title={t('library-layout-list')}
          aria-label={t('library-layout-list')}
        >
          <List />
        </button>
      </div>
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
      <!-- svelte-ignore a11y_no_static_element_interactions: arrow keys bubble up from the items' buttons -->
      <div class="items" bind:this={itemsBox} onkeydown={onItemsKeydown}>
        {#each sections as section (section.day ?? 'all')}
          {#if section.day !== null}
            <h3 class="day-heading">
              <span>{dayLabel(section.day)}</span>
              <span class="day-count mono">{t('library-count', { count: section.total })}</span>
            </h3>
          {/if}
          <div class={layout === 'grid' ? 'grid' : 'rows'} role="list">
            {#each section.items as item (item.id)}
              {#if layout === 'grid'}
                {@render card(item)}
              {:else}
                {@render row(item)}
              {/if}
            {/each}
          </div>
        {/each}
      </div>
      {#if visibleCount < items.length}
        <div class="load-sentinel" bind:this={sentinel} aria-hidden="true"></div>
      {/if}
    {/if}
  </div>
</section>

{#if menu}
  <ContextMenu
    x={menu.x}
    y={menu.y}
    entries={menuEntries}
    ariaLabel={t('library-menu', { name: menu.item.title ?? menu.item.game.name })}
    onClose={closeMenu}
  />
{/if}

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

  .segmented {
    display: flex;
    gap: 2px;
    padding: 2px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
  }

  .segmented .btn.on {
    background: var(--bg-elevated-hover);
    color: var(--text-primary);
  }

  .batch-tag {
    width: 180px;
  }

  .day-heading {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin: 20px 0 10px;
    font-size: 13px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .items > .day-heading:first-child {
    margin-top: 0;
  }

  .day-count {
    font-size: 11px;
    font-weight: 400;
    color: var(--text-secondary);
  }

  .check {
    position: absolute;
    top: 6px;
    left: 6px;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: var(--radius-sm);
    background: var(--accent);
    color: var(--accent-text);
  }

  .rows {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    overflow: hidden;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-right: 8px;
    background: var(--bg-elevated);
    border-bottom: 1px solid var(--border-subtle);
    content-visibility: auto;
    contain-intrinsic-size: auto 54px;
  }

  .row:last-child {
    border-bottom: 0;
  }

  .row:hover {
    background: var(--bg-elevated-hover);
  }

  .row.selected {
    background: var(--accent-soft);
    box-shadow: inset 2px 0 0 var(--accent);
  }

  .row-main {
    flex: 1;
    min-width: 0;
    display: grid;
    grid-template-columns: 80px minmax(0, 1fr) 150px 64px 72px 72px;
    align-items: center;
    gap: 12px;
    padding: 4px 0 4px 4px;
    border: 0;
    background: transparent;
    color: var(--text-primary);
    text-align: left;
    cursor: pointer;
  }

  .row-main:focus-visible {
    outline: none;
    box-shadow: inset 0 0 0 2px var(--accent);
  }

  .row-thumb {
    position: relative;
    width: 80px;
    aspect-ratio: 16 / 9;
    border-radius: var(--radius-sm);
    overflow: hidden;
    background: var(--bg-media);
  }

  .row-thumb img,
  .row-thumb .blank {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .row-thumb .check {
    top: 3px;
    left: 3px;
    width: 16px;
    height: 16px;
  }

  .row-title {
    display: flex;
    flex-direction: column;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .row-sub {
    font-size: 11px;
    color: var(--text-secondary);
  }

  .row-cell {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .row .fav-btn {
    position: static;
    opacity: 0;
    background: transparent;
    color: var(--text-secondary);
  }

  .row:hover .fav-btn,
  .row .fav-btn.is-fav,
  .row .fav-btn:focus-visible {
    opacity: 1;
  }

  .row .fav-btn.is-fav {
    color: var(--accent);
  }
</style>
