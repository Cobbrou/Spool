<script lang="ts">
  // The library's right-hand panel (UX-17): the selected item, or the newest one,
  // with its details and the same actions as the player.
  import Copy from '@lucide/svelte/icons/copy';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import Link2 from '@lucide/svelte/icons/link-2';
  import Lock from '@lucide/svelte/icons/lock';
  import PanelRightClose from '@lucide/svelte/icons/panel-right-close';
  import Play from '@lucide/svelte/icons/play';
  import Star from '@lucide/svelte/icons/star';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import { convertFileSrc, invoke } from '@tauri-apps/api/core';
  import { clock } from '../format';
  import { currentLang, t } from '../i18n.svelte';
  import { copyItem, openItemFolder } from '../lib/actions';
  import { formatBytes } from '../lib/library';
  import type { ClipDestinationStatus, Item } from '../types';
  import TagInput from './TagInput.svelte';

  let {
    item,
    onOpen,
    onToggleFavorite,
    onDelete,
    onCollapse,
    onToast,
    allTags,
    onTagsChange,
  }: {
    item: Item | null;
    onOpen: (item: Item) => void;
    onToggleFavorite: (item: Item) => void;
    onDelete: (item: Item) => Promise<void>;
    onCollapse: () => void;
    onToast: (text: string, tone?: 'info' | 'success' | 'error') => void;
    /// Every tag of the library, most used first, for suggestions (LIB-13).
    allTags: string[];
    onTagsChange: (item: Item, tags: string[]) => Promise<void>;
  } = $props();

  let confirmDelete = $state(false);
  let deleting = $state(false);
  let sharingLink = $state(false);
  let mediaError = $state(false);
  let destinations = $state<ClipDestinationStatus[]>([]);
  let deleteTimer: ReturnType<typeof setTimeout> | null = null;

  // A pending delete confirmation never carries over to another item.
  $effect(() => {
    const id = item?.id;
    confirmDelete = false;
    mediaError = false;
    destinations = [];
    if (deleteTimer) {
      clearTimeout(deleteTimer);
      deleteTimer = null;
    }
    if (!id) return;
    let cancelled = false;
    invoke<ClipDestinationStatus[]>('storage_clip_sync_status', { clipId: id })
      .then((list) => {
        if (!cancelled) destinations = list;
      })
      .catch(() => {
        if (!cancelled) destinations = [];
      });
    return () => {
      cancelled = true;
    };
  });

  $effect(() => () => {
    if (deleteTimer) {
      clearTimeout(deleteTimer);
      deleteTimer = null;
    }
  });

  const dateFormatter = $derived(new Intl.DateTimeFormat(currentLang(), { dateStyle: 'medium', timeStyle: 'short' }));

  const copy = (target: Item) => copyItem(target, onToast);
  const openFolder = (target: Item) => openItemFolder(target, onToast);

  async function shareLink(target: Item, backendId: string | null = null) {
    sharingLink = true;
    try {
      const url = await invoke<string>('storage_share_link', { clipId: target.id, backendId });
      await navigator.clipboard.writeText(url);
      onToast(t('share-link-copied'), 'success');
    } catch (e) {
      onToast(t('share-link-error', { error: String(e) }), 'error');
    } finally {
      sharingLink = false;
    }
  }

  async function remove(target: Item) {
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
      await onDelete(target);
    } finally {
      deleting = false;
      confirmDelete = false;
    }
  }
</script>

<aside class="inspector" aria-label={t('player-details')}>
  <header class="head">
    <h2 class="title">{item?.title ?? item?.game.name ?? t('player-details')}</h2>
    <button
      class="btn btn-ghost btn-icon"
      onclick={onCollapse}
      aria-label={t('inspector-hide')}
      title={t('inspector-hide')}
    >
      <PanelRightClose />
    </button>
  </header>

  {#if item}
    {@const screenshot = item.kind === 'screenshot'}
    <div class="body">
      <div class="preview">
        {#key item.id}
          {#if mediaError}
            <p class="empty">{t('media-load-error')}</p>
          {:else if screenshot}
            <img
              src={convertFileSrc(item.path)}
              alt={t('library-screenshot')}
              onerror={() => (mediaError = true)}
            />
          {:else}
            <!-- svelte-ignore a11y_media_has_caption: game clips have no captions -->
            <video
              src={convertFileSrc(item.path)}
              poster={item.thumbnail ? convertFileSrc(item.thumbnail) : undefined}
              controls
              preload="metadata"
              controlslist="nodownload noplaybackrate noremoteplayback"
              disablepictureinpicture
              onerror={() => (mediaError = true)}
            ></video>
          {/if}
        {/key}
      </div>

      <div class="actions">
        <button class="btn btn-primary btn-sm" onclick={() => onOpen(item)}>
          <Play size={14} aria-hidden="true" />
          {t('inspector-open')}
        </button>
        <div class="icon-actions">
          <button
            class="btn btn-icon"
            class:on={item.favorite}
            aria-pressed={item.favorite}
            onclick={() => onToggleFavorite(item)}
            aria-label={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
            title={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
          >
            <Star fill={item.favorite ? 'currentColor' : 'none'} />
          </button>
          <button class="btn btn-icon" onclick={() => copy(item)} aria-label={t('copy')} title={t('copy')}>
            <Copy />
          </button>
          <button
            class="btn btn-icon"
            disabled={sharingLink}
            onclick={() => shareLink(item)}
            aria-label={t('share-link')}
            title={t('share-link')}
          >
            <Link2 />
          </button>
          <button
            class="btn btn-icon"
            onclick={() => openFolder(item)}
            aria-label={t('player-open-folder')}
            title={t('player-open-folder')}
          >
            <FolderOpen />
          </button>
          <button
            class="btn"
            class:btn-icon={!confirmDelete}
            class:btn-sm={confirmDelete}
            class:btn-danger={confirmDelete}
            disabled={deleting}
            onclick={() => remove(item)}
            onblur={() => (confirmDelete = false)}
            aria-label={confirmDelete ? t('clip-delete-confirm') : t('clip-delete')}
            title={confirmDelete ? t('clip-delete-confirm') : t('clip-delete')}
          >
            {#if confirmDelete}
              {t('clip-delete-confirm')}
            {:else}
              <Trash2 />
            {/if}
          </button>
        </div>
      </div>

      <dl class="details">
        {#if item.video?.width && item.video?.height}
          <dt>{t('player-resolution')}</dt>
          <dd class="mono">{item.video.width} × {item.video.height}</dd>
        {/if}
        {#if item.video?.fps && !screenshot}
          <dt>{t('player-fps')}</dt>
          <dd class="mono">{item.video.fps}</dd>
        {/if}
        {#if item.video?.codec}
          <dt>{t('player-codec')}</dt>
          <dd class="mono">{item.video.codec.toUpperCase()}{item.video.hdr ? ' · HDR' : ''}</dd>
        {/if}
        {#if !screenshot}
          <dt>{t('player-duration')}</dt>
          <dd class="mono">{clock(item.duration_ms)}</dd>
        {/if}
        <dt>{t('player-date')}</dt>
        <dd class="mono">{dateFormatter.format(new Date(item.created_at))}</dd>
        {#if item.size_bytes}
          <dt>{t('player-size')}</dt>
          <dd class="mono">{formatBytes(item.size_bytes, currentLang())}</dd>
        {/if}
        <dt>{t('tags-title')}</dt>
        <dd class="tags">
          {#each item.tags as tag (tag)}
            <span class="tag">
              #{tag}
              <button
                class="tag-remove"
                onclick={() => onTagsChange(item, item.tags.filter((existing) => existing !== tag))}
                aria-label={t('tags-remove', { tag })}
                title={t('tags-remove', { tag })}
              >
                <X size={12} aria-hidden="true" />
              </button>
            </span>
          {/each}
          <TagInput
            suggestions={allTags}
            exclude={item.tags}
            placeholder={t('tags-placeholder')}
            ariaLabel={t('tags-input-label')}
            onAdd={(tag) => onTagsChange(item, [...item.tags, tag])}
          />
        </dd>
        {#if destinations.length > 0}
          <dt>{t('inspector-destinations')}</dt>
          <dd class="destinations">
            {#each destinations as dest (dest.backend_id)}
              <span class="dest-row" title={dest.last_error ?? undefined}>
                <span class="dest-name">
                  {dest.backend_name}
                  {#if dest.encrypted}
                    <Lock size={11} strokeWidth={1.5} aria-hidden="true" />
                  {/if}
                </span>
                <span class="dest-status" data-status={dest.status}>
                  {t(`sync-state-${dest.status}`)}
                </span>
                {#if dest.status === 'synced' && !dest.encrypted}
                  <button
                    class="dest-link"
                    type="button"
                    disabled={sharingLink}
                    onclick={() => shareLink(item, dest.backend_id)}
                    aria-label={t('inspector-destination-link', { name: dest.backend_name })}
                    title={t('inspector-destination-link', { name: dest.backend_name })}
                  >
                    <Link2 size={12} strokeWidth={1.5} />
                  </button>
                {/if}
              </span>
            {/each}
          </dd>
        {/if}
        <dt>{t('player-path')}</dt>
        <dd class="mono path">{item.path}</dd>
      </dl>
    </div>
  {:else}
    <p class="empty">{t('inspector-empty')}</p>
  {/if}
</aside>

<style>
  .inspector {
    width: 380px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-surface);
    border-left: 1px solid var(--border-subtle);
  }

  .head {
    height: 44px;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 0 8px 0 14px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .title {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .preview {
    aspect-ratio: 16 / 9;
    border-radius: var(--radius-md);
    overflow: hidden;
    background: var(--bg-media);
    border: 1px solid var(--border-subtle);
  }

  .preview video,
  .preview img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .icon-actions {
    display: flex;
    gap: 4px;
  }

  .btn-icon.on {
    color: var(--accent);
  }

  .details {
    margin: 0;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 8px 16px;
    font-size: 12px;
  }

  .details dt {
    color: var(--text-secondary);
  }

  .details dd {
    margin: 0;
    color: var(--text-primary);
    text-align: right;
  }

  .details .path {
    grid-column: 1 / -1;
    text-align: left;
    font-size: 11px;
    color: var(--text-secondary);
    word-break: break-all;
  }

  .tags {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 4px;
  }

  .tag {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 1px 3px 1px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-pill);
    color: var(--text-secondary);
  }

  .tag-remove {
    display: grid;
    place-items: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .tag-remove:hover,
  .tag-remove:focus-visible {
    background: var(--bg-elevated-hover);
    color: var(--text-primary);
  }

  .tags :global(.tag-input) {
    flex-basis: 100%;
  }

  .destinations {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .dest-row {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
  }

  .dest-name {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-primary);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dest-status {
    font-size: 11px;
    padding: 1px 6px;
    border-radius: var(--radius-pill);
    background: var(--bg-elevated);
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .dest-status[data-status='synced'] {
    color: var(--status-live);
  }

  .dest-status[data-status='failed'] {
    color: var(--status-danger);
  }

  .dest-link {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    flex-shrink: 0;
  }

  .dest-link:hover,
  .dest-link:focus-visible {
    background: var(--bg-elevated-hover);
    color: var(--text-primary);
  }

  .empty {
    margin: 0;
    padding: 24px 16px;
    color: var(--text-secondary);
    text-align: center;
  }
</style>
