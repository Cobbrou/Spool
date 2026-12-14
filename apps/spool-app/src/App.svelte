<script lang="ts">
  // Spool Phase 2 window: Library (LIB-01..06, LIB-09), Player & Trims (EDT-01),
  // Copy (SHR-01), Settings, First-Run Wizard (UX-06), i18n (UX-08), Themes (UX-09),
  // and Keyboard Accessibility (UX-13).
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import FirstRunWizard from './components/FirstRunWizard.svelte';
  import LibraryView from './components/LibraryView.svelte';
  import PlayerView from './components/PlayerView.svelte';
  import SettingsView from './components/SettingsView.svelte';
  import Sidebar from './components/Sidebar.svelte';
  import Toast from './components/Toast.svelte';
  import UpdateModal from './components/UpdateModal.svelte';
  import { t } from './i18n.svelte';
  import { countGames, countTags, filterAndSort, itemKind } from './lib/filter';
  import { watchSystemTheme } from './theme.svelte';
  import type {
    Config,
    ConfigState,
    DaemonInfo,
    FilterKind,
    GameArtworkInfo,
    Item,
    SortOption,
    ToastMessage,
    UpdateCheckResult,
  } from './types';

  type View = 'library' | 'settings';

  let items = $state<Item[]>([]);
  let gameArtwork = $state<Record<string, GameArtworkInfo>>({});
  let error = $state<string | null>(null);
  let open = $state<Item | null>(null);
  let view = $state<View>('library');

  // Filters & sorting (LIB-05).
  let kind = $state<FilterKind>('all');
  let favoritesOnly = $state(false);
  let selectedGame = $state<string | null>(null);
  let selectedTag = $state<string | null>(null);
  let search = $state('');
  let sort = $state<SortOption>('newest');
  let searchInput = $state<HTMLInputElement>();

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
  const filteredItems = $derived(
    filterAndSort(items, {
      kind,
      favoritesOnly,
      game: selectedGame,
      tag: selectedTag,
      search,
      sort,
    }),
  );

  async function loadClips() {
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
    try {
      const query = [...byName.entries()].map(([name, steam_app_id]) => ({ name, steam_app_id }));
      gameArtwork = await invoke<Record<string, GameArtworkInfo>>('game_artwork', { games: query });
    } catch {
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

  async function handleDeleteItem(item: Item) {
    try {
      await invoke('delete_clip', { path: item.path });
      items = items.filter((existing) => existing.id !== item.id);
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
    // Retry quickly on startup while auto-launched spoold finishes initializing.
    const t1 = setTimeout(() => {
      if (!daemon) void pollDaemon();
    }, 800);
    const t2 = setTimeout(() => {
      if (!daemon) void pollDaemon();
    }, 2000);

    const onFocus = () => {
      void loadClips();
      void pollDaemon();
    };
    addEventListener('focus', onFocus);
    const timer = setInterval(pollDaemon, 5000);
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
      {busyAction}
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
      onOpenWizard={() => {
        if (configState) showWizard = true;
      }}
      onDaemonAction={handleDaemonAction}
      onStartDaemon={handleStartDaemon}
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
          bind:searchInput
          onSearchChange={(v) => (search = v)}
          onSortChange={(v) => (sort = v)}
          onClearFilters={clearFilters}
          onRefresh={loadClips}
          onOpenItem={(item) => (open = item)}
          onToggleFavorite={handleToggleFavorite}
          onDeleteItem={handleDeleteItem}
          onSelectTag={(tag) => (selectedTag = tag)}
        />
      {/if}
    </main>
  {/if}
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
    width: 100%;
    height: 100vh;
    overflow: hidden;
    background: var(--bg-app);
  }

  .main-area {
    flex: 1;
    min-width: 0;
    height: 100%;
    display: flex;
    flex-direction: column;
  }
</style>
