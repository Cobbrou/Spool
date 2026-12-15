<script lang="ts">
  import ArrowLeft from '@lucide/svelte/icons/arrow-left';
  import Link2 from '@lucide/svelte/icons/link-2';
  import Star from '@lucide/svelte/icons/star';
  import X from '@lucide/svelte/icons/x';
  import { convertFileSrc, invoke } from '@tauri-apps/api/core';
  import { clock } from '../format';
  import { currentLang, t, trackName } from '../i18n.svelte';
  import type { Item } from '../types';
  import Dropdown from './Dropdown.svelte';

  // Chromium's AudioTrackList, behind --enable-blink-features=AudioVideoTracks.
  type Tracks = { length: number; [i: number]: { enabled: boolean } };

  const SPEEDS = [0.25, 0.5, 1, 1.5, 2];
  // spool_export::Preset names (EDT-04).
  const EXPORT_PRESETS = ['discord', 'discord-nitro-basic', 'discord-nitro'];

  let {
    item,
    onBack,
    onItemUpdated,
    onItemDeleted,
    onTrimCreated,
    onToast,
  }: {
    item: Item;
    onBack: () => void;
    onItemUpdated: (updated: Item) => void;
    onItemDeleted: (item: Item) => Promise<void>;
    onTrimCreated: (trim: Item) => void;
    onToast: (text: string, tone?: 'info' | 'success' | 'error') => void;
  } = $props();

  let video = $state<HTMLVideoElement>();
  let speed = $state(1);
  let track = $state(0);
  let durationSec = $state(0);
  let currentSec = $state(0);
  let trimStart = $state(0);
  let trimEnd = $state(0);
  let trimming = $state(false);
  let exportPreset = $state(EXPORT_PRESETS[0]);
  let exporting = $state(false);
  let posting = $state(false);
  let copied = $state(false);
  let sharingLink = $state(false);
  let mediaError = $state(false);
  let confirmDelete = $state(false);
  let deleting = $state(false);
  let newTag = $state('');
  let savingTags = $state(false);
  let title = $state('');
  let notes = $state('');
  let savingDetails = $state(false);
  let deleteTimer: ReturnType<typeof setTimeout> | null = null;

  const speedOptions = SPEEDS.map((s) => ({ value: s, label: `${s}×` }));
  const trackOptions = $derived(item.audio_tracks.map((audio, i) => ({ value: i, label: trackName(audio.label) })));
  const exportOptions = $derived(EXPORT_PRESETS.map((preset) => ({ value: preset, label: t(`export-preset-${preset}`) })));

  // Reset player state only when switching to a different clip (not on favorite/tag/focus refresh).
  let loadedId: string | null = null;
  $effect(() => {
    const id = item.id;
    if (id === loadedId) return;
    loadedId = id;
    if (deleteTimer) {
      clearTimeout(deleteTimer);
      deleteTimer = null;
    }
    const secs = item.duration_ms / 1000;
    speed = 1;
    track = 0;
    durationSec = secs;
    currentSec = 0;
    trimStart = 0;
    trimEnd = secs;
    copied = false;
    mediaError = false;
    confirmDelete = false;
    newTag = '';
    title = item.title ?? '';
    notes = item.notes ?? '';
  });

  $effect(() => () => {
    if (deleteTimer) {
      clearTimeout(deleteTimer);
      deleteTimer = null;
    }
  });

  const maxSec = $derived(Math.max(durationSec, item.duration_ms / 1000, 0.1));
  const startPct = $derived(Math.min(100, Math.max(0, (trimStart / maxSec) * 100)));
  const endPct = $derived(Math.min(100, Math.max(startPct, (trimEnd / maxSec) * 100)));
  const playheadPct = $derived(Math.min(100, Math.max(0, (currentSec / maxSec) * 100)));
  const trimValid = $derived(trimEnd - trimStart >= 0.2);

  function formatDate(at: string) {
    return new Date(at).toLocaleString(currentLang(), { dateStyle: 'medium', timeStyle: 'short' });
  }

  function chooseTrack(i: number) {
    track = i;
    const tracks = (video as unknown as { audioTracks?: Tracks } | undefined)?.audioTracks;
    for (let j = 0; tracks && j < tracks.length; j++) tracks[j].enabled = j === i;
  }

  async function handleCopy() {
    try {
      await invoke('copy', { path: item.path });
      copied = true;
      onToast(t('copy-done'), 'success');
    } catch (e) {
      onToast(t('copy-error', { error: String(e) }), 'error');
    }
  }

  async function handleShareLink() {
    sharingLink = true;
    try {
      const url = await invoke<string>('storage_share_link', { clipId: item.id, backendId: null });
      await navigator.clipboard.writeText(url);
      onToast(t('share-link-copied'), 'success');
    } catch (e) {
      onToast(t('share-link-error', { error: String(e) }), 'error');
    } finally {
      sharingLink = false;
    }
  }

  async function handleOpenFolder() {
    try {
      await invoke('open_folder', { path: item.path });
    } catch (e) {
      onToast(String(e), 'error');
    }
  }

  async function handleToggleFavorite() {
    try {
      const updated = await invoke<Item>('toggle_favorite', { path: item.path });
      onItemUpdated(updated);
    } catch (e) {
      onToast(t('favorite-error', { error: String(e) }), 'error');
    }
  }

  async function updateTags(tags: string[]) {
    savingTags = true;
    try {
      const updated = await invoke<Item>('set_tags', { path: item.path, tags });
      onItemUpdated(updated);
    } catch (e) {
      onToast(t('tags-error', { error: String(e) }), 'error');
    } finally {
      savingTags = false;
    }
  }

  // Saved when a field loses focus, only if it changed (LIB-12).
  async function saveDetails() {
    if (title.trim() === (item.title ?? '') && notes.trim() === (item.notes ?? '')) return;
    savingDetails = true;
    try {
      const updated = await invoke<Item>('set_details', { path: item.path, title, notes });
      onItemUpdated(updated);
    } catch (e) {
      onToast(t('details-error', { error: String(e) }), 'error');
    } finally {
      savingDetails = false;
    }
  }

  async function handleAddTag(e: Event) {
    e.preventDefault();
    const cleaned = newTag.trim();
    if (!cleaned) return;
    newTag = '';
    await updateTags([...(item.tags ?? []), cleaned]);
  }

  async function handleRemoveTag(tag: string) {
    await updateTags((item.tags ?? []).filter((existing) => existing !== tag));
  }

  async function handleSaveTrim() {
    if (!trimValid) return;
    trimming = true;
    try {
      const trim = await invoke<Item>('trim', {
        path: item.path,
        startMs: Math.round(trimStart * 1000),
        endMs: Math.round(trimEnd * 1000),
      });
      onToast(t('trim-saved'), 'success');
      onTrimCreated(trim);
    } catch (e) {
      onToast(t('trim-error', { error: String(e) }), 'error');
    } finally {
      trimming = false;
    }
  }

  async function handleExport() {
    exporting = true;
    try {
      const exported = await invoke<Item>('export', { path: item.path, preset: exportPreset });
      onToast(t('export-saved'), 'success');
      onTrimCreated(exported);
    } catch (e) {
      onToast(t('export-error', { error: String(e) }), 'error');
    } finally {
      exporting = false;
    }
  }

  async function handlePostToDiscord() {
    posting = true;
    try {
      await invoke('discord_post', { path: item.path, message: '' });
      onToast(t('discord-posted'), 'success');
    } catch (e) {
      onToast(t('discord-post-error', { error: String(e) }), 'error');
    } finally {
      posting = false;
    }
  }

  async function handleDelete() {
    if (!confirmDelete) {
      confirmDelete = true;
      if (deleteTimer) clearTimeout(deleteTimer);
      deleteTimer = setTimeout(() => {
        confirmDelete = false;
        deleteTimer = null;
      }, 4000);
      return;
    }
    if (deleteTimer) {
      clearTimeout(deleteTimer);
      deleteTimer = null;
    }
    deleting = true;
    try {
      await onItemDeleted(item);
    } finally {
      deleting = false;
      confirmDelete = false;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const target = e.target as HTMLElement | null;
    const tag = target?.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target?.isContentEditable) return;

    if (e.key === 'Escape') {
      onBack();
    } else if (e.key === 'f' || e.key === 'F') {
      e.preventDefault();
      handleToggleFavorite();
    } else if (item.kind !== 'screenshot' && video) {
      if (e.key === ' ') {
        if (tag === 'BUTTON' || tag === 'VIDEO') return;
        e.preventDefault();
        if (video.paused) void video.play();
        else video.pause();
      } else if (e.key === 'ArrowLeft') {
        if (tag === 'VIDEO') return;
        e.preventDefault();
        video.currentTime = Math.max(0, video.currentTime - 5);
      } else if (e.key === 'ArrowRight') {
        if (tag === 'VIDEO') return;
        e.preventDefault();
        video.currentTime = Math.min(maxSec, video.currentTime + 5);
      } else if (e.key === 'i' || e.key === 'I') {
        e.preventDefault();
        trimStart = Math.min(video.currentTime, trimEnd);
      } else if (e.key === 'o' || e.key === 'O') {
        e.preventDefault();
        trimEnd = Math.max(video.currentTime, trimStart);
      }
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<section class="player-shell" aria-label={item.game.name}>
  <header class="player-header">
    <div class="header-left">
      <button class="btn btn-ghost" onclick={onBack}><ArrowLeft aria-hidden="true" />{t('player-back')}</button>
      <div class="title-block">
        <h1 class="clip-title">{item.title ?? item.game.name}</h1>
        <span class="clip-date mono">{formatDate(item.created_at)}</span>
      </div>
    </div>

    <div class="header-actions">
      <button
        class="btn"
        class:fav-active={item.favorite}
        onclick={handleToggleFavorite}
        aria-pressed={item.favorite}
        title={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
      >
        <Star fill={item.favorite ? 'currentColor' : 'none'} aria-hidden="true" />
        {t('library-favorite')}
      </button>
      <button class="btn" onclick={handleOpenFolder}>{t('player-open-folder')}</button>
      <button class="btn" onclick={handleShareLink} disabled={sharingLink} title={t('share-link')}>
        <Link2 size={15} aria-hidden="true" />
        {t('share-link')}
      </button>
      <button
        class="btn"
        class:btn-danger={confirmDelete}
        disabled={deleting}
        onclick={handleDelete}
        onblur={() => (confirmDelete = false)}
      >
        {confirmDelete ? t('clip-delete-confirm') : t('clip-delete')}
      </button>
      <button class="btn btn-primary" onclick={handleCopy}>
        {copied ? t('copy-done') : t('copy')}
      </button>
    </div>
  </header>

  <div class="player-body">
    <div class="stage-col">
      <div class="media-stage">
        {#if mediaError}
          <p class="media-error" role="alert">{t('media-load-error')}</p>
        {:else if item.kind === 'screenshot'}
          <img
            src={convertFileSrc(item.path)}
            alt={t('library-screenshot')}
            onerror={() => (mediaError = true)}
          />
        {:else}
          <!-- svelte-ignore a11y_media_has_caption: game clips have no captions -->
          <video
            bind:this={video}
            bind:playbackRate={speed}
            src={convertFileSrc(item.path)}
            controls
            autoplay
            controlslist="nodownload noplaybackrate noremoteplayback"
            disablepictureinpicture
            onerror={() => (mediaError = true)}
            onloadedmetadata={() => {
              if (video && Number.isFinite(video.duration) && video.duration > 0) {
                durationSec = video.duration;
                trimEnd = video.duration;
              }
            }}
            ontimeupdate={() => {
              if (video) currentSec = video.currentTime;
            }}
          ></video>
        {/if}
      </div>

      {#if item.kind !== 'screenshot'}
        <div class="trim-panel">
          <div class="trim-top">
            <div class="trim-heading">
              <strong>{t('trim-title')}</strong>
              <span class="trim-readout mono">
                {t('trim-range', {
                  start: clock(trimStart * 1000),
                  end: clock(trimEnd * 1000),
                  length: clock(Math.max(0, trimEnd - trimStart) * 1000),
                })}
              </span>
            </div>

            <div class="playback-controls">
              <span class="inline-control">
                <span>{t('player-speed')}</span>
                <Dropdown mono bind:value={speed} options={speedOptions} ariaLabel={t('player-speed')} />
              </span>

              {#if item.audio_tracks.length > 1}
                <span class="inline-control">
                  <span>{t('player-audio')}</span>
                  <Dropdown value={track} options={trackOptions} onchange={chooseTrack} ariaLabel={t('player-audio')} />
                </span>
              {/if}
            </div>
          </div>

          <!-- Visual timeline bar showing the selected trim range + playhead -->
          <div class="timeline-track" aria-hidden="true">
            <div class="timeline-selection" style={`left:${startPct}%;width:${Math.max(0, endPct - startPct)}%`}></div>
            <div class="timeline-playhead" style={`left:${playheadPct}%`}></div>
            {#each item.markers_ms ?? [] as ms, i (i)}
              <div class="timeline-marker" style={`left:${Math.min(100, (ms / 1000 / maxSec) * 100)}%`}></div>
            {/each}
          </div>

          {#if item.markers_ms?.length}
            <div class="marker-list">
              <span>{t('markers-title')}</span>
              {#each item.markers_ms as ms, i (i)}
                <button
                  class="btn btn-sm btn-ghost mono"
                  onclick={() => {
                    if (video) video.currentTime = ms / 1000;
                  }}
                  aria-label={t('markers-seek', { time: clock(ms) })}>{clock(ms)}</button
                >
              {/each}
            </div>
          {/if}

          <div class="range-inputs">
            <label class="range-label">
              <span>{t('trim-start')} <span class="mono">{clock(trimStart * 1000)}</span></span>
              <input
                type="range"
                min="0"
                max={maxSec}
                step="0.1"
                value={trimStart}
                oninput={(e) => {
                  const v = Number(e.currentTarget.value);
                  trimStart = Math.min(v, trimEnd);
                  if (video) video.currentTime = trimStart;
                }}
              />
            </label>
            <label class="range-label">
              <span>{t('trim-end')} <span class="mono">{clock(trimEnd * 1000)}</span></span>
              <input
                type="range"
                min="0"
                max={maxSec}
                step="0.1"
                value={trimEnd}
                oninput={(e) => {
                  const v = Number(e.currentTarget.value);
                  trimEnd = Math.max(v, trimStart);
                  if (video) video.currentTime = trimEnd;
                }}
              />
            </label>
          </div>

          <div class="trim-actions">
            <div class="trim-btns">
              <button
                class="btn btn-sm"
                onclick={() => {
                  trimStart = Math.min(video?.currentTime ?? 0, trimEnd);
                }}
              >
                <kbd class="mono">I</kbd> {t('trim-start')}
              </button>
              <button
                class="btn btn-sm"
                onclick={() => {
                  trimEnd = Math.max(video?.currentTime ?? maxSec, trimStart);
                }}
              >
                <kbd class="mono">O</kbd> {t('trim-end')}
              </button>
              <button
                class="btn btn-sm btn-ghost"
                onclick={() => {
                  trimStart = 0;
                  trimEnd = maxSec;
                }}
              >
                {t('trim-reset')}
              </button>
            </div>

            <button
              class="btn btn-primary"
              disabled={trimming || !trimValid}
              title={t('trim-hint')}
              onclick={handleSaveTrim}
            >
              {trimming ? t('trim-saving') : t('trim-save')}
            </button>
          </div>
          <p class="trim-hint">{t('trim-hint')}</p>
        </div>
      {/if}

      <p class="shortcuts-bar">{t('player-shortcuts')}</p>
    </div>

    <aside class="inspector" aria-label={t('player-details')}>
      <div class="inspector-section">
        <h2>{t('details-title')}</h2>
        <label class="sr-only" for="clip-title">{t('details-name')}</label>
        <input
          id="clip-title"
          class="input details-input"
          type="text"
          bind:value={title}
          placeholder={item.game.name}
          disabled={savingDetails}
          onblur={saveDetails}
          onkeydown={(e) => e.key === 'Enter' && (e.currentTarget as HTMLInputElement).blur()}
        />
        <label class="sr-only" for="clip-notes">{t('details-notes')}</label>
        <textarea
          id="clip-notes"
          class="input details-input details-notes"
          rows="3"
          bind:value={notes}
          placeholder={t('details-notes')}
          disabled={savingDetails}
          onblur={saveDetails}
        ></textarea>
      </div>

      <div class="inspector-section">
        <h2>{t('tags-title')}</h2>
        <form class="tag-form" onsubmit={handleAddTag}>
          <input
            class="input tag-input"
            type="text"
            bind:value={newTag}
            placeholder={t('tags-placeholder')}
            disabled={savingTags}
          />
          <button class="btn btn-sm btn-primary" type="submit" disabled={savingTags || !newTag.trim()}>
            {t('tags-add')}
          </button>
        </form>

        {#if item.tags && item.tags.length > 0}
          <div class="tag-list">
            {#each item.tags as tag (tag)}
              <span class="tag-chip">
                #{tag}
                <button
                  class="tag-remove"
                  disabled={savingTags}
                  onclick={() => handleRemoveTag(tag)}
                  aria-label={t('tags-remove', { tag })}
                >
                  <X size={12} />
                </button>
              </span>
            {/each}
          </div>
        {:else}
          <p class="muted">{t('tags-empty')}</p>
        {/if}
      </div>

      {#if item.kind !== 'screenshot'}
        <div class="inspector-section">
          <h2>{t('export-title')}</h2>
          <div class="export-row">
            <Dropdown
              bind:value={exportPreset}
              options={exportOptions}
              disabled={exporting}
              ariaLabel={t('export-title')}
            />
            <button class="btn btn-sm btn-primary" disabled={exporting} onclick={handleExport}>
              {exporting ? t('export-saving') : t('export-save')}
            </button>
          </div>
          <p class="muted">{t('export-hint')}</p>
          <button class="btn btn-sm" disabled={posting} onclick={handlePostToDiscord} title={t('discord-post-hint')}>
            {posting ? t('discord-posting') : t('discord-post')}
          </button>
        </div>
      {/if}

      <div class="inspector-section">
        <h2>{t('player-details')}</h2>
        <dl class="details-list">
          {#if item.video?.width && item.video?.height}
            <div>
              <dt>{t('player-resolution')}</dt>
              <dd class="mono">{item.video.width} × {item.video.height}</dd>
            </div>
          {/if}
          {#if item.video?.fps && item.kind !== 'screenshot'}
            <div>
              <dt>{t('player-fps')}</dt>
              <dd class="mono">{item.video.fps} fps</dd>
            </div>
          {/if}
          {#if item.video?.codec}
            <div>
              <dt>{t('player-codec')}</dt>
              <dd class="mono">{item.video.codec.toUpperCase()}</dd>
            </div>
          {/if}
          {#if item.kind !== 'screenshot'}
            <div>
              <dt>{t('player-duration')}</dt>
              <dd class="mono">{clock(item.duration_ms)}</dd>
            </div>
          {/if}
          <div>
            <dt>{t('player-date')}</dt>
            <dd class="mono">{formatDate(item.created_at)}</dd>
          </div>
          <div>
            <dt>{t('player-path')}</dt>
            <dd class="path-value mono">{item.path}</dd>
          </div>
        </dl>
      </div>
    </aside>
  </div>
</section>

<style>
  .player-shell {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--bg-canvas);
  }

  .player-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 12px 18px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-surface);
  }

  .header-left {
    display: flex;
    align-items: center;
    gap: 14px;
    min-width: 0;
  }

  .title-block {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .clip-title {
    margin: 0;
    font-size: 15px;
    font-weight: 700;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .clip-date {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .header-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .fav-active {
    border-color: var(--accent);
  }

  .fav-active :global(svg) {
    color: var(--accent);
  }

  .player-body {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .stage-col {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    padding: 14px 18px 10px;
    gap: 12px;
  }

  .media-stage {
    flex: 1;
    min-height: 0;
    border-radius: var(--radius-md);
    overflow: hidden;
    background: var(--bg-media);
    display: flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--border-subtle);
  }

  .media-stage video,
  .media-stage img {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .trim-panel {
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .trim-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
  }

  .trim-heading {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }

  .trim-readout {
    font-size: 12.5px;
    color: var(--text-secondary);
  }

  .playback-controls {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .inline-control {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
    color: var(--text-secondary);
  }

  .timeline-track {
    position: relative;
    height: 10px;
    border-radius: var(--radius-pill);
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    overflow: hidden;
  }

  .timeline-selection {
    position: absolute;
    top: 0;
    bottom: 0;
    background: var(--accent);
    opacity: 0.72;
  }

  .timeline-playhead {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--text-primary);
    transform: translateX(-1px);
  }

  .timeline-marker {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--accent);
    transform: translateX(-1px);
  }

  .marker-list {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    color: var(--text-secondary);
  }

  .range-inputs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }

  .range-label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }

  .range-label input[type='range'] {
    width: 100%;
    accent-color: var(--accent);
  }

  .trim-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .trim-btns {
    display: flex;
    gap: 6px;
  }

  .trim-hint {
    margin: 0;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .shortcuts-bar {
    margin: 0;
    font-size: 11.5px;
    color: var(--text-muted);
    text-align: center;
  }

  .inspector {
    width: 280px;
    flex-shrink: 0;
    border-left: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    padding: 16px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .export-row {
    display: flex;
    gap: 8px;
    margin-bottom: 8px;
  }

  kbd {
    padding: 0 4px;
    border: 1px solid var(--border-subtle);
    border-radius: 3px;
    font-size: 11px;
    color: var(--text-secondary);
  }

  .inspector-section h2 {
    margin: 0 0 10px;
    font-size: 12px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--text-secondary);
  }

  .details-input {
    width: 100%;
    box-sizing: border-box;
    font: inherit;
  }

  .details-notes {
    margin-top: 6px;
    resize: vertical;
  }

  .tag-form {
    display: flex;
    gap: 6px;
    margin-bottom: 10px;
  }

  .tag-input {
    flex: 1;
    min-width: 0;
    padding: 5px 9px;
    font-size: 13px;
  }

  .tag-list {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .tag-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 8px;
    border-radius: var(--radius-pill);
    border: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: 12px;
  }

  .tag-remove {
    border: 0;
    background: transparent;
    color: inherit;
    cursor: pointer;
    padding: 0 2px;
    font-size: 14px;
    line-height: 1;
    opacity: 0.75;
  }

  .tag-remove:hover {
    opacity: 1;
  }

  .muted {
    margin: 0;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .details-list {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .details-list dt {
    font-size: 11.5px;
    color: var(--text-secondary);
  }

  .details-list dd {
    margin: 2px 0 0;
    font-size: 13px;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
  }

  .path-value {
    word-break: break-all;
    font-size: 11.5px !important;
    color: var(--text-secondary) !important;
  }
</style>
