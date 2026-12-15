<script lang="ts">
  // Spool Phase 2 window: Library (LIB-01..06, LIB-09), Player & Trims (EDT-01),
  // Copy (SHR-01), Settings, First-Run Wizard (UX-06), i18n (UX-08), Themes (UX-09),
  // and Keyboard Accessibility (UX-13); laid out as one desktop window (UX-17):
  // title bar, sidebar, grid and inspector.
  import { setLucideProps } from '@lucide/svelte/context';
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import FirstRunWizard from './components/FirstRunWizard.svelte';
  import Inspector from './components/Inspector.svelte';
  import LibraryView from './components/LibraryView.svelte';
  import PlayerView from './components/PlayerView.svelte';
  import SettingsView from './components/SettingsView.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import TitleBar from './components/TitleBar.svelte';
  import Toast from './components/Toast.svelte';
  import UpdateModal from './components/UpdateModal.svelte';
  import { t } from './i18n.svelte';
  import { countGames, countTags, createdAtMs, filterAndSort, itemKind } from './lib/filter';
  import { watchSystemTheme } from './theme.svelte';
  import type {
    Config,
    ConfigState,
    DaemonInfo,
    FilterKind,
    GameArtworkInfo,
    Item,
    QueueSummary,
    SortOption,
    ToastMessage,
    UpdateCheckResult,
  } from './types';

  type View = 'library' | 'settings';

  // Every icon in the app: 16px, thin strokes.
  setLucideProps({ size: 16, strokeWidth: 1.5 });

  let items = $state<Item[]>([]);
  let gameArtwork = $state<Record<string, GameArtworkInfo>>({});
  let error = $state<string | null>(null);
  let open = $state<Item | null>(null);
  let view = $state<View>('library');
  // The item shown in the inspector; the newest one when none was picked.
  let selectedId = $state<string | null>(null);
  // Every selected item (LIB-13); batch actions apply when there are several.
  let selection = $state<string[]>([]);
  let inspectorOpen = $state(true);
  let syncSummary = $state<QueueSummary | null>(null);

  // Filters & sorting (LIB-05).
  let kind = $state<FilterKind>('all');
  let favoritesOnly = $state(false);
  let selectedGame = $state<string | null>(null);
  let selectedTag = $state<string | null>(null);
  let search = $state('');
  let debouncedSearch = $state('');
  let sort = $state<SortOption>('newest');
  let searchInput = $state<HTMLInputElement>();

  $effect(() => {
    const q = search;
    if (q === '') {
      debouncedSearch = '';
      return;
    }
    const id = setTimeout(() => {
      debouncedSearch = q;
    }, 150);
    return () => clearTimeout(id);
  });

  // Config, wizard (UX-06), updates (UX-12) & daemon IPC status.
  let configState = $state<ConfigState | null>(null);
  let showWizard = $state(false);
  let daemon = $state<DaemonInfo | null>(null);
  let busyAction = $state<string | null>(null);
  let updateInfo = $state<UpdateCheckResult | null>(null);
  let checkingUpdate = $state(false);
  let showUpdateModal = $state(false);

  // Toast notifications.
  let toasts = $state<ToastMessage[]>([]);
  let nextToastId = 1;

  function pushToast(text: string, tone: 'info' | 'success' | 'error' = 'info') {
    const id = nextToastId++;
    toasts = [...toasts, { id, text, tone }];
    setTimeout(() => {
      toasts = toasts.filter((item) => item.id !== id);
    }, 3600);
  }

  function dismissToast(id: number) {
    toasts = toasts.filter((item) => item.id !== id);
  }

  const clipCount = $derived(items.filter((i) => itemKind(i) === 'clip').length);
  const screenshotCount = $derived(items.filter((i) => itemKind(i) === 'screenshot').length);
  const favoriteCount = $derived(items.filter((i) => i.favorite).length);
  const games = $derived(countGames(items));
  const tags = $derived(countTags(items));
  const allTags = $derived(tags.map((tag) => tag.name));
  const filteredItems = $derived(
    filterAndSort(items, {
      kind,
      favoritesOnly,
      game: selectedGame,
      tag: selectedTag,
      search: debouncedSearch,
      sort,
    }),
  );
  // Where the open item sits in the visible library, for Prev / Next in the player (EDT-12).
  const openIndex = $derived(open ? filteredItems.findIndex((i) => i.id === open?.id) : -1);
  const selected = $derived(
    filteredItems.find((i) => i.id === selectedId) ??
      filteredItems.reduce<Item | null>(
        (newest, i) => (!newest || createdAtMs(i) > createdAtMs(newest) ? i : newest),
        null,
      ),
  );

  let lastClipsLoadedAt = 0;
  let lastArtworkKey = '';

  async function loadClips() {
    lastClipsLoadedAt = Date.now();
    try {
      items = await invoke<Item[]>('clips');
      error = null;
      void loadGameArtwork(items);
      if (open) {
        const refreshed = items.find((i) => i.id === open?.id);
        if (refreshed) open = refreshed;
      }
    } catch (e) {
      error = String(e);
    }
  }

  async function loadGameArtwork(list: Item[]) {
    const byName = new Map<string, number | null>();
    for (const item of list) {
      const name = item.game.name;
      if (!byName.has(name) || (byName.get(name) === null && item.game.steam_app_id != null)) {
        byName.set(name, item.game.steam_app_id ?? null);
      }
    }
    if (byName.size === 0) return;
    const key = [...byName.entries()]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([name, id]) => `${name}:${id ?? ''}`)
      .join('|');
    if (key === lastArtworkKey) return;
    lastArtworkKey = key;
    try {
      const query = [...byName.entries()].map(([name, steam_app_id]) => ({ name, steam_app_id }));
      gameArtwork = await invoke<Record<string, GameArtworkInfo>>('game_artwork', { games: query });
    } catch {
      lastArtworkKey = '';
      // Non-fatal: UI falls back to initials badges.
    }
  }

  async function loadConfig() {
    try {
      const state = await invoke<ConfigState>('get_config');
      configState = state;
      if (state.first_run) {
        showWizard = true;
      }
    } catch (e) {
      pushToast(t('settings-error', { error: String(e) }), 'error');
    }
  }

  async function pollDaemon() {
    try {
      daemon = await invoke<DaemonInfo | null>('daemon_status');
    } catch {
      daemon = null;
    }
  }

  async function loadSyncSummary() {
    try {
      syncSummary = await invoke<QueueSummary>('sync_status');
    } catch {
      syncSummary = null;
    }
  }

  async function checkForUpdates(manual = true) {
    checkingUpdate = true;
    try {
      const result = await invoke<UpdateCheckResult>('check_update');
      updateInfo = result;
      if (manual) {
        if (result.available) {
          pushToast(t('update-available', { version: result.available.version }), 'info');
        } else {
          pushToast(t('update-up-to-date', { version: result.current_version }), 'success');
        }
      }
    } catch (e) {
      if (manual) {
        pushToast(t('update-check-error', { error: String(e) }), 'error');
      }
    } finally {
      checkingUpdate = false;
    }
  }

  async function handleToggleFavorite(item: Item) {
    try {
      const updated = await invoke<Item>('toggle_favorite', { path: item.path });
      replaceItem(updated);
    } catch (e) {
      pushToast(t('favorite-error', { error: String(e) }), 'error');
    }
  }

  async function handleSetTags(item: Item, next: string[]) {
    try {
      replaceItem(await invoke<Item>('set_tags', { path: item.path, tags: next }));
    } catch (e) {
      pushToast(t('tags-error', { error: String(e) }), 'error');
    }
  }

  // Batch actions (LIB-13): one call per item, as the single-item commands;
  // the first error stops favorites and tags, a delete goes on with the
  // others; what was done stays done.
  async function handleBatchFavorite(targets: Item[], favorite: boolean) {
    try {
      for (const item of targets.filter((i) => i.favorite !== favorite)) {
        replaceItem(await invoke<Item>('toggle_favorite', { path: item.path }));
      }
    } catch (e) {
      pushToast(t('favorite-error', { error: String(e) }), 'error');
    }
  }

  async function handleBatchTag(targets: Item[], tag: string) {
    const lower = tag.toLowerCase();
    try {
      for (const item of targets.filter((i) => !i.tags.some((existing) => existing.toLowerCase() === lower))) {
        replaceItem(await invoke<Item>('set_tags', { path: item.path, tags: [...item.tags, tag] }));
      }
    } catch (e) {
      pushToast(t('tags-error', { error: String(e) }), 'error');
    }
  }

  async function handleBatchDelete(targets: Item[]) {
    if (targets.length === 1) return handleDeleteItem(targets[0]);
    const deleted = new Set<string>();
    let failure: string | null = null;
    for (const item of targets) {
      try {
        await invoke('delete_clip', { path: item.path });
        deleted.add(item.id);
      } catch (e) {
        failure = String(e);
      }
    }
    items = items.filter((existing) => !deleted.has(existing.id));
    selection = selection.filter((id) => !deleted.has(id));
    if (deleted.size > 0) pushToast(t('library-deleted', { count: deleted.size }), 'success');
    if (failure !== null) {
      pushToast(t('library-delete-failed', { count: targets.length - deleted.size, error: failure }), 'error');
    }
  }

  async function handleDeleteItem(item: Item) {
    try {
      await invoke('delete_clip', { path: item.path });
      items = items.filter((existing) => existing.id !== item.id);
      selection = selection.filter((id) => id !== item.id);
      if (open?.id === item.id) open = null;
      pushToast(t('clip-deleted'), 'success');
    } catch (e) {
      pushToast(t('clip-delete-error', { error: String(e) }), 'error');
    }
  }

  function replaceItem(updated: Item) {
    items = items.map((existing) => (existing.id === updated.id ? updated : existing));
    if (open?.id === updated.id) open = updated;
  }

  async function handleDaemonAction(action: 'save_clip' | 'save_screenshot' | 'start_recording' | 'stop_recording') {
    busyAction = action;
    try {
      await invoke<string>('daemon_action', { action });
      const msgKey =
        action === 'save_clip'
          ? 'daemon-clip-saved'
          : action === 'save_screenshot'
            ? 'daemon-screenshot-saved'
            : action === 'start_recording'
              ? 'daemon-recording-started'
              : 'daemon-recording-stopped';
      pushToast(t(msgKey), 'success');
      await Promise.all([pollDaemon(), loadClips()]);
    } catch (e) {
      pushToast(t('daemon-action-error', { error: String(e) }), 'error');
    } finally {
      busyAction = null;
    }
  }

  async function handleStartDaemon() {
    busyAction = 'start_daemon';
    try {
      await invoke('start_daemon');
      await pollDaemon();
      pushToast(t('daemon-started'), 'success');
    } catch (e) {
      pushToast(t('daemon-start-error', { error: String(e) }), 'error');
    } finally {
      busyAction = null;
    }
  }

  function clearFilters() {
    kind = 'all';
    favoritesOnly = false;
    selectedGame = null;
    selectedTag = null;
    search = '';
  }

  function handleGlobalKey(e: KeyboardEvent) {
    if (open || view !== 'library' || showWizard) return;
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
    if (e.key === '/') {
      e.preventDefault();
      searchInput?.focus();
    }
  }

  onMount(() => {
    const stopTheme = watchSystemTheme();
    void loadClips();
    void loadConfig();
    void pollDaemon();
    void loadSyncSummary();
    // Retry quickly on startup while auto-launched spoold finishes initializing.
    const t1 = setTimeout(() => {
      if (!daemon) void pollDaemon();
    }, 800);
    const t2 = setTimeout(() => {
      if (!daemon) void pollDaemon();
    }, 2000);

    const FOCUS_RELOAD_COOLDOWN_MS = 15_000;
    const onFocus = () => {
      if (Date.now() - lastClipsLoadedAt >= FOCUS_RELOAD_COOLDOWN_MS) {
        void loadClips();
      }
      void pollDaemon();
      void loadSyncSummary();
    };
    addEventListener('focus', onFocus);
    const timer = setInterval(() => {
      if (!document.hidden) void pollDaemon();
    }, 5000);
    return () => {
      stopTheme();
      clearTimeout(t1);
      clearTimeout(t2);
      removeEventListener('focus', onFocus);
      clearInterval(timer);
    };
  });
</script>

<svelte:window onkeydown={handleGlobalKey} />

<div class="app-shell">
  <TitleBar
    config={configState?.config ?? null}
    {daemon}
    {busyAction}
    {search}
    bind:searchInput
    onSearchChange={(v) => {
      search = v;
      if (!open) view = 'library';
    }}
    onDaemonAction={handleDaemonAction}
    onStartDaemon={handleStartDaemon}
  />

  <div class="app-body">
    {#if open}
      <PlayerView
        item={open}
        onBack={() => (open = null)}
        onItemUpdated={replaceItem}
        onItemDeleted={handleDeleteItem}
        onTrimCreated={async (trim) => {
          await loadClips();
          open = trim;
        }}
        onToast={pushToast}
        onPrev={openIndex > 0 ? () => (open = filteredItems[openIndex - 1]) : null}
        onNext={openIndex >= 0 && openIndex < filteredItems.length - 1
          ? () => (open = filteredItems[openIndex + 1])
          : null}
      />
    {:else}
      <Sidebar
        {view}
        {kind}
        {favoritesOnly}
        {selectedGame}
        {selectedTag}
        totalCount={items.length}
        {clipCount}
        {screenshotCount}
        {favoriteCount}
        {games}
        {gameArtwork}
        {tags}
        {daemon}
        backendCount={configState?.config.storage.backends.length ?? 0}
        {syncSummary}
        availableUpdateVersion={updateInfo?.available?.version ?? null}
        onSelectLibrary={(nextKind, nextFav) => {
          view = 'library';
          kind = nextKind;
          favoritesOnly = nextFav;
          selectedGame = null;
          selectedTag = null;
        }}
        onSelectGame={(game) => {
          view = 'library';
          selectedGame = game;
        }}
        onSelectTag={(tag) => {
          view = 'library';
          selectedTag = tag;
        }}
        onOpenSettings={() => (view = 'settings')}
      />

      <main class="main-area">
        {#if view === 'settings'}
          <SettingsView
            {configState}
            {updateInfo}
            {checkingUpdate}
            onSaved={(config: Config) => {
              if (configState) configState = { ...configState, config, first_run: false };
              setTimeout(() => void pollDaemon(), 1200);
            }}
            onCheckUpdate={() => checkForUpdates(true)}
            onInstallUpdate={() => {
              if (updateInfo?.available && !updateInfo.blocker) {
                showUpdateModal = true;
              }
            }}
            onOpenWizard={() => {
              if (configState) showWizard = true;
            }}
            onToast={pushToast}
          />
        {:else}
          <LibraryView
            items={filteredItems}
            totalItems={items.length}
            {error}
            {search}
            {sort}
            {kind}
            {favoritesOnly}
            {selectedGame}
            selectedGameArtwork={selectedGame ? (gameArtwork[selectedGame] ?? null) : null}
            {selectedTag}
            selectedId={selected?.id ?? null}
            {inspectorOpen}
            onSortChange={(v) => (sort = v)}
            onClearFilters={clearFilters}
            onRefresh={loadClips}
            {selection}
            {allTags}
            onSelectionChange={(ids, focusId) => {
              selection = ids;
              selectedId = focusId;
            }}
            onOpenItem={(item) => (open = item)}
            onBatchFavorite={handleBatchFavorite}
            onBatchTag={handleBatchTag}
            onBatchDelete={handleBatchDelete}
            onToast={pushToast}
            onToggleFavorite={handleToggleFavorite}
            onSelectTag={(tag) => (selectedTag = tag)}
            onShowInspector={() => (inspectorOpen = true)}
          />
          {#if inspectorOpen}
            <Inspector
              item={selected}
              onOpen={(item) => (open = item)}
              onToggleFavorite={handleToggleFavorite}
              onDelete={handleDeleteItem}
              {allTags}
              onTagsChange={handleSetTags}
              onCollapse={() => (inspectorOpen = false)}
              onToast={pushToast}
            />
          {/if}
        {/if}
      </main>
    {/if}
  </div>
</div>

{#if showWizard && configState}
  <FirstRunWizard
    initialConfig={configState.config}
    onComplete={(config) => {
      if (configState) configState = { ...configState, config, first_run: false };
      showWizard = false;
    }}
    onClose={() => (showWizard = false)}
    onToast={pushToast}
  />
{/if}

{#if showUpdateModal && updateInfo?.available}
  <UpdateModal
    update={updateInfo.available}
    onClose={() => (showUpdateModal = false)}
    onToast={pushToast}
  />
{/if}

<Toast {toasts} onDismiss={dismissToast} />

<style>
  .app-shell {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100vh;
    overflow: hidden;
    background: var(--bg-canvas);
  }

  .app-body {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .main-area {
    flex: 1;
    min-width: 0;
    height: 100%;
    display: flex;
  }
</style>
