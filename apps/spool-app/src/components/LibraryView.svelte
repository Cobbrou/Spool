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
  import { cn } from '../lib/cn';
  import { type Direction, dayStart, formatBytes, groupByDay, moveInGrid, rangeIds } from '../lib/library';
  import type { FilterKind, GameArtworkInfo, Item, SortOption } from '../types';
  import ContextMenu, { type MenuEntry } from './ContextMenu.svelte';
  import Dropdown from './Dropdown.svelte';
  import TagInput from './TagInput.svelte';
  import Badge from './ui/Badge.svelte';
  import Button from './ui/Button.svelte';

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
    selectedId: string | null;
    selection: string[];
    allTags: string[];
    inspectorOpen: boolean;
    onSortChange: (value: SortOption) => void;
    onClearFilters: () => void;
    onRefresh: () => void;
    onSelectionChange: (ids: string[], focusId: string | null) => void;
    onOpenItem: (item: Item) => void;
    onToggleFavorite: (item: Item) => void;
    onSelectTag: (tag: string) => void;
    onShowInspector: () => void;
    onBatchFavorite: (items: Item[], favorite: boolean) => Promise<void>;
    onBatchTag: (items: Item[], tag: string) => Promise<void>;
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

  $effect(() => {
    void [search, sort, kind, favoritesOnly, selectedGame, selectedTag];
    visibleCount = PAGE_SIZE;
  });

  $effect(() => {
    void [search, kind, favoritesOnly, selectedGame, selectedTag];
    untrack(() => {
      if (selection.length > 1) onSelectionChange(selectedId ? [selectedId] : [], selectedId);
    });
  });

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
  const selectedItems = $derived(items.filter((i) => selectedSet.has(i.id)));
  const multi = $derived(selectedItems.length > 1);
  const allFavorite = $derived(selectedItems.every((i) => i.favorite));

  $effect(() => {
    void selectedItems.length;
    confirmBatchDelete = false;
  });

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
    if (!e.ctrlKey && !e.metaKey) select(nextItem, { shiftKey: e.shiftKey, ctrlKey: false, metaKey: false });
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if (menu) return;
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || (e.target as HTMLElement | null)?.isContentEditable) return;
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
    <video
      class="block size-full object-cover"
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
      class="block size-full object-cover transition-transform duration-200 ease-fluid group-hover:scale-102"
      src={convertFileSrc(item.thumbnail ?? item.path)}
      alt=""
      loading="lazy"
      onerror={(e) => {
        (e.currentTarget as HTMLImageElement).style.visibility = 'hidden';
      }}
    />
  {:else}
    <span class="block size-full bg-media"></span>
  {/if}
{/snippet}

{#snippet favButton(item: Item, overlay: boolean)}
  <button
    type="button"
    class={cn(
      'grid size-7 cursor-pointer place-items-center rounded-md transition-all duration-150 ease-fluid',
      overlay
        ? 'absolute top-2 right-2 bg-media-scrim text-on-media backdrop-blur-xs hover:bg-media'
        : 'shrink-0 text-secondary hover:bg-elevated-hover hover:text-foreground',
      item.favorite ? 'text-accent opacity-100' : overlay ? 'opacity-0 group-hover:opacity-100 focus-visible:opacity-100' : '',
    )}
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
    <div class="flex flex-wrap items-center gap-1">
      {#each item.tags.slice(0, max) as tag (tag)}
        <button
          type="button"
          class="cursor-pointer rounded-full border border-subtle bg-elevated px-2 py-0.5 text-2xs text-secondary transition-colors duration-100 hover:border-strong hover:text-foreground"
          onclick={() => onSelectTag(tag)}
        >
          #{tag}
        </button>
      {/each}
      {#if item.tags.length > max}
        <span class="font-mono text-2xs tabular-nums text-muted">+{item.tags.length - max}</span>
      {/if}
    </div>
  {/if}
{/snippet}

{#snippet card(item: Item)}
  {@const inSelection = selectedSet.has(item.id)}
  {@const selected = item.id === selectedId || inSelection}
  {@const screenshot = item.kind === 'screenshot'}
  <article
    class={cn(
      'group flex flex-col overflow-hidden rounded-lg border bg-surface transition-all duration-150 ease-fluid',
      selected
        ? 'border-accent bg-elevated ring-1 ring-accent'
        : 'border-subtle hover:border-strong hover:bg-elevated',
    )}
    role="listitem"
    onmouseenter={() => !screenshot && startHover(item.id)}
    onmouseleave={() => stopHover(item.id)}
    oncontextmenu={(e) => {
      e.preventDefault();
      openMenu(item, e.clientX, e.clientY, e.currentTarget.querySelector<HTMLElement>('[data-nav]'));
    }}
  >
    <div class="relative aspect-video overflow-hidden bg-media">
      <button
        type="button"
        class="relative block size-full cursor-pointer border-0 bg-transparent p-0"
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
          <span class="pointer-events-none absolute right-2 bottom-2">
            <Badge variant="media">{t('library-screenshot')}</Badge>
          </span>
        {:else}
          <span class="pointer-events-none absolute right-2 bottom-2">
            <Badge variant="media" mono>{clock(item.duration_ms)}</Badge>
          </span>
          {#if item.video?.height}
            <span class="pointer-events-none absolute bottom-2 left-2">
              <Badge variant="media" mono>{item.video.height}p{item.video.fps ? ` ${item.video.fps}` : ''}</Badge>
            </span>
          {/if}
        {/if}
        {#if multi && inSelection}
          <span
            class="absolute top-2 left-2 grid size-5 place-items-center rounded-sm bg-accent text-accent-foreground"
            aria-hidden="true"
          >
            <Check size={13} />
          </span>
        {/if}
      </button>
      {@render favButton(item, true)}
    </div>

    <div class="flex flex-col gap-1.5 p-2.5">
      <button
        type="button"
        class="flex cursor-pointer flex-col gap-0.5 border-0 bg-transparent p-0 text-left"
        tabindex="-1"
        onclick={(e) => select(item, e)}
        ondblclick={() => onOpenItem(item)}
      >
        <span class="truncate text-sm font-medium text-foreground">{item.title ?? item.game.name}</span>
        <span class="font-mono text-2xs tabular-nums text-secondary">{formatDate(item.created_at)}</span>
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
    class={cn(
      'group flex items-center gap-2 rounded-md border px-2 py-1.5 transition-colors duration-150 ease-fluid',
      selected
        ? 'border-accent bg-elevated ring-1 ring-accent'
        : 'border-subtle bg-surface hover:border-strong hover:bg-elevated',
    )}
    role="listitem"
    oncontextmenu={(e) => {
      e.preventDefault();
      openMenu(item, e.clientX, e.clientY, e.currentTarget.querySelector<HTMLElement>('[data-nav]'));
    }}
  >
    <button
      type="button"
      class="row-grid min-w-0 flex-1 cursor-pointer items-center gap-3 border-0 bg-transparent p-0 text-left"
      data-nav={item.id}
      tabindex={item.id === tabStopId ? 0 : -1}
      aria-current={item.id === selectedId}
      aria-pressed={multi ? inSelection : undefined}
      onclick={(e) => select(item, e)}
      ondblclick={() => onOpenItem(item)}
      aria-label={`${item.title ?? item.game.name} · ${formatDate(item.created_at)}`}
    >
      <span class="relative aspect-video w-16 shrink-0 overflow-hidden rounded-xs bg-media">
        {@render media(item, false)}
        {#if multi && inSelection}
          <span
            class="absolute inset-0 grid place-items-center bg-accent-soft text-accent"
            aria-hidden="true"
          >
            <Check size={14} />
          </span>
        {/if}
      </span>
      <span class="flex min-w-0 flex-col">
        <span class="truncate text-sm font-medium text-foreground">{item.title ?? item.game.name}</span>
        {#if item.title}
          <span class="truncate text-xs text-secondary">{item.game.name}</span>
        {/if}
      </span>
      <span class="whitespace-nowrap font-mono text-xs tabular-nums text-secondary">{formatDate(item.created_at)}</span>
      <span class="whitespace-nowrap text-right font-mono text-xs tabular-nums text-foreground">
        {screenshot ? t('library-screenshot') : clock(item.duration_ms)}
      </span>
      <span class="whitespace-nowrap text-right font-mono text-xs tabular-nums text-secondary">
        {item.video?.height ? `${item.video.height}p${item.video.fps && !screenshot ? ` ${item.video.fps}` : ''}` : ''}
      </span>
      <span class="whitespace-nowrap text-right font-mono text-xs tabular-nums text-secondary">
        {item.size_bytes ? formatBytes(item.size_bytes, currentLang()) : ''}
      </span>
    </button>
    {@render tagList(item, 2)}
    {@render favButton(item, false)}
  </article>
{/snippet}

<section class="flex min-h-0 min-w-0 flex-1 flex-col bg-canvas" aria-label={t('nav-library')}>
  <header class="flex h-11 shrink-0 items-center justify-between gap-3 border-b border-subtle bg-surface px-3.5">
    <div class="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
      {#if multi}
        <span class="shrink-0 font-mono text-xs font-medium tabular-nums text-accent" aria-live="polite">
          {t('library-selected', { count: selectedItems.length })}
        </span>
        <Button
          variant="default"
          size="sm"
          disabled={batchBusy}
          onclick={() => batch(() => onBatchFavorite(selectedItems, !allFavorite))}
        >
          <Star size={13} fill={allFavorite ? 'currentColor' : 'none'} aria-hidden="true" />
          {allFavorite ? t('library-favorite-remove') : t('library-favorite-add')}
        </Button>
        <div class="w-44">
          <TagInput
            suggestions={allTags}
            placeholder={t('tags-placeholder')}
            ariaLabel={t('library-tag-selected')}
            onAdd={(tag) => batch(() => onBatchTag(selectedItems, tag))}
          />
        </div>
        <Button
          variant={confirmBatchDelete ? 'danger' : 'default'}
          size="sm"
          disabled={batchBusy}
          onclick={batchDelete}
          onblur={() => (confirmBatchDelete = false)}
        >
          <Trash2 size={13} aria-hidden="true" />
          {confirmBatchDelete
            ? t('library-delete-selected-confirm', { count: selectedItems.length })
            : t('library-delete-selected', { count: selectedItems.length })}
        </Button>
        <Button
          variant="ghost"
          size="icon"
          onclick={() => onSelectionChange(selectedId ? [selectedId] : [], selectedId)}
          aria-label={t('library-select-clear')}
          title={t('library-select-clear')}
        >
          <X size={15} />
        </Button>
      {:else}
        <span class="shrink-0 font-mono text-xs tabular-nums text-secondary">
          {t('library-count', { count: items.length })}
        </span>
        {#if hasFilters}
          {#if kind !== 'all'}
            <Badge>{kind === 'clip' ? t('nav-clips') : t('nav-screenshots')}</Badge>
          {/if}
          {#if favoritesOnly}
            <Badge variant="accent"><Star size={11} aria-hidden="true" />{t('nav-favorites')}</Badge>
          {/if}
          {#if selectedGame}
            <Badge>{selectedGame}</Badge>
          {/if}
          {#if selectedTag}
            <Badge variant="accent">#{selectedTag}</Badge>
          {/if}
          {#if search.trim()}
            <Badge>“{search.trim()}”</Badge>
          {/if}
          <Button variant="ghost" size="xs" onclick={onClearFilters}>{t('library-filter-clear')}</Button>
        {/if}
      {/if}
    </div>

    <div class="flex shrink-0 items-center gap-1.5">
      <Dropdown value={sort} options={sortOptions} onchange={onSortChange} ariaLabel={t('library-sort-label')} />
      <div
        class="inline-flex items-center rounded-md border border-subtle bg-canvas p-0.5"
        role="group"
        aria-label={t('library-layout')}
      >
        <button
          type="button"
          class={cn(
            'grid size-6 cursor-pointer place-items-center rounded-sm transition-colors duration-150',
            layout === 'grid' ? 'bg-elevated text-foreground shadow-surface' : 'text-secondary hover:text-foreground',
          )}
          aria-pressed={layout === 'grid'}
          onclick={() => (layout = 'grid')}
          title={t('library-layout-grid')}
          aria-label={t('library-layout-grid')}
        >
          <LayoutGrid size={14} />
        </button>
        <button
          type="button"
          class={cn(
            'grid size-6 cursor-pointer place-items-center rounded-sm transition-colors duration-150',
            layout === 'list' ? 'bg-elevated text-foreground shadow-surface' : 'text-secondary hover:text-foreground',
          )}
          aria-pressed={layout === 'list'}
          onclick={() => (layout = 'list')}
          title={t('library-layout-list')}
          aria-label={t('library-layout-list')}
        >
          <List size={14} />
        </button>
      </div>
      <Button
        variant="ghost"
        size="icon"
        onclick={onRefresh}
        title={t('library-refresh')}
        aria-label={t('library-refresh')}
      >
        <RefreshCw size={14} />
      </Button>
      {#if !inspectorOpen}
        <Button
          variant="ghost"
          size="icon"
          onclick={onShowInspector}
          title={t('inspector-show')}
          aria-label={t('inspector-show')}
        >
          <PanelRightOpen size={15} />
        </Button>
      {/if}
    </div>
  </header>

  <div class="flex-1 overflow-y-auto p-4">
    {#if selectedGame && (selectedGameArtwork?.header || selectedGameArtwork?.cover)}
      <div class="relative mb-5 overflow-hidden rounded-xl border border-subtle bg-surface">
        {#if selectedGameArtwork.header}
          <img
            class="pointer-events-none absolute inset-0 size-full object-cover opacity-25 blur-xs"
            src={convertFileSrc(selectedGameArtwork.header)}
            alt=""
          />
        {/if}
        <div class="relative flex items-center gap-4 p-4">
          {#if selectedGameArtwork.cover}
            <img
              class="h-20 w-14 shrink-0 rounded-md border border-strong object-cover shadow-popover"
              src={convertFileSrc(selectedGameArtwork.cover)}
              alt={selectedGame}
            />
          {/if}
          <div class="flex flex-col gap-1">
            <h2 class="m-0 text-lg font-semibold tracking-tight text-foreground">{selectedGame}</h2>
            <span class="font-mono text-xs tabular-nums text-secondary">
              {t('library-count', { count: items.length })}
            </span>
          </div>
        </div>
      </div>
    {/if}

    {#if error}
      <div class="mx-auto my-12 flex max-w-md flex-col items-center gap-2 rounded-xl border border-danger bg-danger-soft p-6 text-center" role="alert">
        <p class="m-0 text-sm font-medium text-danger">{t('library-error', { error })}</p>
      </div>
    {:else if totalItems === 0}
      <div class="mx-auto my-16 flex max-w-sm flex-col items-center gap-2.5 text-center">
        <div class="grid size-12 place-items-center rounded-xl border border-subtle bg-surface text-secondary shadow-surface">
          <Clapperboard size={24} aria-hidden="true" />
        </div>
        <p class="m-0 text-base font-medium text-foreground">{t('library-empty')}</p>
        <p class="m-0 text-sm text-secondary">{t('library-empty-hint')}</p>
      </div>
    {:else if items.length === 0}
      <div class="mx-auto my-16 flex max-w-sm flex-col items-center gap-3 text-center">
        <p class="m-0 text-base font-medium text-foreground">{t('library-no-results')}</p>
        <Button variant="primary" size="sm" onclick={onClearFilters}>{t('library-filter-clear')}</Button>
      </div>
    {:else}
      <!-- svelte-ignore a11y_no_static_element_interactions: arrow keys bubble up from the items' buttons -->
      <div class="flex flex-col gap-5" bind:this={itemsBox} onkeydown={onItemsKeydown}>
        {#each sections as section (section.day ?? 'all')}
          <div class="flex flex-col gap-2.5">
            {#if section.day !== null}
              <h3 class="m-0 flex items-baseline justify-between gap-2 border-b border-subtle pb-1.5 text-xs font-semibold text-foreground">
                <span class="capitalize">{dayLabel(section.day)}</span>
                <span class="font-mono text-2xs font-normal tabular-nums text-secondary">
                  {t('library-count', { count: section.total })}
                </span>
              </h3>
            {/if}
            <div class={layout === 'grid' ? 'cards-grid' : 'flex flex-col gap-1.5'} role="list">
              {#each section.items as item (item.id)}
                {#if layout === 'grid'}
                  {@render card(item)}
                {:else}
                  {@render row(item)}
                {/if}
              {/each}
            </div>
          </div>
        {/each}
      </div>
      {#if visibleCount < items.length}
        <div class="h-8" bind:this={sentinel} aria-hidden="true"></div>
      {/if}
    {/if}
  </div>
</section>

{#if menu}
  <ContextMenu
    x={menu.x}
    y={menu.y}
    entries={menuEntries}
    ariaLabel={menu.item.title ?? menu.item.game.name}
    onClose={closeMenu}
  />
{/if}

<style>
  .cards-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(228px, 1fr));
    gap: 12px;
  }

  .row-grid {
    display: grid;
    grid-template-columns: 64px minmax(0, 1fr) auto 64px 72px 68px;
  }
</style>
