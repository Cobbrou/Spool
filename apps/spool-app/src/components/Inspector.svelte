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
  import { cn } from '../lib/cn';
  import { formatBytes } from '../lib/library';
  import type { ClipDestinationStatus, Item } from '../types';
  import TagInput from './TagInput.svelte';
  import Badge from './ui/Badge.svelte';
  import Button from './ui/Button.svelte';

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

<aside
  class="flex min-h-0 w-96 shrink-0 flex-col border-l border-subtle bg-surface"
  aria-label={t('player-details')}
>
  <header class="flex h-11 shrink-0 items-center justify-between gap-2 border-b border-subtle pr-2 pl-3.5">
    <h2 class="m-0 truncate text-sm font-semibold text-foreground">
      {item?.title ?? item?.game.name ?? t('player-details')}
    </h2>
    <Button
      variant="ghost"
      size="icon"
      onclick={onCollapse}
      aria-label={t('inspector-hide')}
      title={t('inspector-hide')}
    >
      <PanelRightClose size={15} />
    </Button>
  </header>

  {#if item}
    {@const screenshot = item.kind === 'screenshot'}
    <div class="flex min-h-0 flex-1 flex-col gap-3.5 overflow-y-auto p-3.5">
      <div class="aspect-video overflow-hidden rounded-lg border border-subtle bg-media">
        {#key item.id}
          {#if mediaError}
            <p class="grid h-full place-items-center p-4 text-center text-xs text-secondary">{t('media-load-error')}</p>
          {:else if screenshot}
            <img
              class="block size-full object-contain"
              src={convertFileSrc(item.path)}
              alt={t('library-screenshot')}
              onerror={() => (mediaError = true)}
            />
          {:else}
            <!-- svelte-ignore a11y_media_has_caption: game clips have no captions -->
            <video
              class="block size-full object-contain"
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

      <div class="flex items-center justify-between gap-2">
        <Button variant="primary" size="sm" onclick={() => onOpen(item)}>
          <Play size={13} aria-hidden="true" />
          {t('inspector-open')}
        </Button>

        <div class="flex items-center gap-1">
          <Button
            variant={item.favorite ? 'subtle' : 'default'}
            size="icon"
            aria-pressed={item.favorite}
            onclick={() => onToggleFavorite(item)}
            aria-label={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
            title={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
          >
            <Star size={14} class={item.favorite ? 'text-accent' : undefined} fill={item.favorite ? 'currentColor' : 'none'} />
          </Button>
          <Button variant="default" size="icon" onclick={() => copy(item)} aria-label={t('copy')} title={t('copy')}>
            <Copy size={14} />
          </Button>
          <Button
            variant="default"
            size="icon"
            disabled={sharingLink}
            onclick={() => shareLink(item)}
            aria-label={t('share-link')}
            title={t('share-link')}
          >
            <Link2 size={14} />
          </Button>
          <Button
            variant="default"
            size="icon"
            onclick={() => openFolder(item)}
            aria-label={t('player-open-folder')}
            title={t('player-open-folder')}
          >
            <FolderOpen size={14} />
          </Button>
          <Button
            variant={confirmDelete ? 'danger' : 'default'}
            size={confirmDelete ? 'sm' : 'icon'}
            disabled={deleting}
            onclick={() => remove(item)}
            onblur={() => (confirmDelete = false)}
            aria-label={confirmDelete ? t('clip-delete-confirm') : t('clip-delete')}
            title={confirmDelete ? t('clip-delete-confirm') : t('clip-delete')}
          >
            {#if confirmDelete}
              {t('clip-delete-confirm')}
            {:else}
              <Trash2 size={14} />
            {/if}
          </Button>
        </div>
      </div>

      <dl class="m-0 grid grid-cols-2 gap-x-4 gap-y-2 rounded-lg border border-subtle bg-canvas p-3 text-xs">
        {#if item.video?.width && item.video?.height}
          <dt class="text-secondary">{t('player-resolution')}</dt>
          <dd class="m-0 text-right font-mono tabular-nums text-foreground">
            {item.video.width} × {item.video.height}
          </dd>
        {/if}
        {#if item.video?.fps && !screenshot}
          <dt class="text-secondary">{t('player-fps')}</dt>
          <dd class="m-0 text-right font-mono tabular-nums text-foreground">{item.video.fps}</dd>
        {/if}
        {#if item.video?.codec}
          <dt class="text-secondary">{t('player-codec')}</dt>
          <dd class="m-0 text-right font-mono tabular-nums text-foreground">
            {item.video.codec.toUpperCase()}{item.video.hdr ? ' · HDR' : ''}
          </dd>
        {/if}
        {#if !screenshot}
          <dt class="text-secondary">{t('player-duration')}</dt>
          <dd class="m-0 text-right font-mono tabular-nums text-foreground">{clock(item.duration_ms)}</dd>
        {/if}
        <dt class="text-secondary">{t('player-date')}</dt>
        <dd class="m-0 text-right font-mono tabular-nums text-foreground">
          {dateFormatter.format(new Date(item.created_at))}
        </dd>
        {#if item.size_bytes}
          <dt class="text-secondary">{t('player-size')}</dt>
          <dd class="m-0 text-right font-mono tabular-nums text-foreground">
            {formatBytes(item.size_bytes, currentLang())}
          </dd>
        {/if}

        <dt class="col-span-2 pt-1 text-secondary">{t('tags-title')}</dt>
        <dd class="col-span-2 m-0 flex flex-col gap-2">
          {#if item.tags.length > 0}
            <div class="flex flex-wrap gap-1">
              {#each item.tags as tag (tag)}
                <span class="inline-flex items-center gap-0.5 rounded-full border border-subtle bg-elevated py-0.5 pr-1 pl-2 text-xs text-secondary">
                  #{tag}
                  <button
                    type="button"
                    class="grid size-4 cursor-pointer place-items-center rounded-full text-secondary transition-colors duration-100 hover:bg-elevated-hover hover:text-foreground"
                    onclick={() => onTagsChange(item, item.tags.filter((existing) => existing !== tag))}
                    aria-label={t('tags-remove', { tag })}
                    title={t('tags-remove', { tag })}
                  >
                    <X size={11} aria-hidden="true" />
                  </button>
                </span>
              {/each}
            </div>
          {/if}
          <TagInput
            suggestions={allTags}
            exclude={item.tags}
            placeholder={t('tags-placeholder')}
            ariaLabel={t('tags-input-label')}
            onAdd={(tag) => onTagsChange(item, [...item.tags, tag])}
          />
        </dd>

        {#if destinations.length > 0}
          <dt class="col-span-2 pt-1 text-secondary">{t('inspector-destinations')}</dt>
          <dd class="col-span-2 m-0 flex flex-col gap-1.5">
            {#each destinations as dest (dest.backend_id)}
              <div class="flex items-center justify-between gap-2 text-xs" title={dest.last_error ?? undefined}>
                <span class="inline-flex min-w-0 items-center gap-1 truncate text-foreground">
                  <span class="truncate">{dest.backend_name}</span>
                  {#if dest.encrypted}
                    <Lock size={11} strokeWidth={1.5} class="shrink-0 text-secondary" aria-hidden="true" />
                  {/if}
                </span>
                <div class="flex shrink-0 items-center gap-1">
                  <Badge
                    variant={dest.status === 'synced' ? 'live' : dest.status === 'failed' ? 'danger' : 'default'}
                  >
                    {t(`sync-state-${dest.status}`)}
                  </Badge>
                  {#if dest.status === 'synced' && !dest.encrypted}
                    <button
                      type="button"
                      class="grid size-5 cursor-pointer place-items-center rounded-sm text-secondary transition-colors duration-100 hover:bg-elevated-hover hover:text-foreground disabled:opacity-45"
                      disabled={sharingLink}
                      onclick={() => shareLink(item, dest.backend_id)}
                      aria-label={t('inspector-destination-link', { name: dest.backend_name })}
                      title={t('inspector-destination-link', { name: dest.backend_name })}
                    >
                      <Link2 size={12} strokeWidth={1.5} />
                    </button>
                  {/if}
                </div>
              </div>
            {/each}
          </dd>
        {/if}

        <dt class="col-span-2 pt-1 text-secondary">{t('player-path')}</dt>
        <dd class="col-span-2 m-0 break-all font-mono text-2xs text-secondary">{item.path}</dd>
      </dl>
    </div>
  {:else}
    <p class="m-0 px-4 py-8 text-center text-sm text-secondary">{t('inspector-empty')}</p>
  {/if}
</aside>
