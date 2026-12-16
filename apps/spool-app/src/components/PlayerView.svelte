<script lang="ts">
  import ArrowLeft from '@lucide/svelte/icons/arrow-left';
  import ChevronLeft from '@lucide/svelte/icons/chevron-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import Link2 from '@lucide/svelte/icons/link-2';
  import Repeat from '@lucide/svelte/icons/repeat';
  import Star from '@lucide/svelte/icons/star';
  import X from '@lucide/svelte/icons/x';
  import { convertFileSrc, invoke } from '@tauri-apps/api/core';
  import { clock } from '../format';
  import { currentLang, t, trackName } from '../i18n.svelte';
  import { cn } from '../lib/cn';
  import { clampTrim, frameDuration, nextShuttle, parseVolume, pointerToSec, stepFrame, timecode } from '../lib/player';
  import type { Item } from '../types';
  import Dropdown from './Dropdown.svelte';
  import Badge from './ui/Badge.svelte';
  import Button from './ui/Button.svelte';
  import Kbd from './ui/Kbd.svelte';

  type Tracks = { length: number; [i: number]: { enabled: boolean } };

  const SPEEDS = [0.25, 0.5, 1, 1.5, 2, 4];
  const VOLUME_KEY = 'spool.player.volume';
  const MUTED_KEY = 'spool.player.muted';
  const REVERSE_TICK_MS = 50;
  const EXPORT_PRESETS = ['discord', 'discord-nitro-basic', 'discord-nitro'];

  let {
    item,
    onBack,
    onItemUpdated,
    onItemDeleted,
    onTrimCreated,
    onToast,
    onPrev = null,
    onNext = null,
  }: {
    item: Item;
    onBack: () => void;
    onItemUpdated: (updated: Item) => void;
    onItemDeleted: (item: Item) => Promise<void>;
    onTrimCreated: (trim: Item) => void;
    onToast: (text: string, tone?: 'info' | 'success' | 'error') => void;
    onPrev?: (() => void) | null;
    onNext?: (() => void) | null;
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
  let volume = $state(parseVolume(localStorage.getItem(VOLUME_KEY)));
  let muted = $state(localStorage.getItem(MUTED_KEY) === 'true');
  let loop = $state(false);
  let reverseRate = $state(0);
  let reverseTimer: ReturnType<typeof setInterval> | null = null;
  let drag: 'in' | 'out' | 'seek' | null = null;

  $effect(() => {
    localStorage.setItem(VOLUME_KEY, String(volume));
    localStorage.setItem(MUTED_KEY, String(muted));
  });

  const speedOptions = SPEEDS.map((s) => ({ value: s, label: `${s}×` }));
  const trackOptions = $derived(item.audio_tracks.map((audio, i) => ({ value: i, label: trackName(audio.label) })));
  const exportOptions = $derived(EXPORT_PRESETS.map((preset) => ({ value: preset, label: t(`export-preset-${preset}`) })));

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
    stopReverse();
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
    stopReverse();
  });

  $effect(() => {
    const v = video;
    if (!loop || !v) return;
    let raf = requestAnimationFrame(function tick() {
      if (trimValid && (!v.paused || v.ended) && v.currentTime >= trimEnd) {
        v.currentTime = trimStart;
        if (v.paused) void v.play();
      }
      raf = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(raf);
  });

  const maxSec = $derived(Math.max(durationSec, item.duration_ms / 1000, 0.1));
  const startPct = $derived(Math.min(100, Math.max(0, (trimStart / maxSec) * 100)));
  const endPct = $derived(Math.min(100, Math.max(startPct, (trimEnd / maxSec) * 100)));
  const playheadPct = $derived(Math.min(100, Math.max(0, (currentSec / maxSec) * 100)));
  const trimValid = $derived(trimEnd - trimStart >= 0.2);
  const fps = $derived(item.video?.fps);

  function seek(sec: number) {
    stopReverse();
    if (video) video.currentTime = sec;
  }

  function setTrim(which: 'in' | 'out', sec: number) {
    const v = clampTrim(which, sec, trimStart, trimEnd, maxSec);
    if (which === 'in') trimStart = v;
    else trimEnd = v;
    seek(v);
  }

  function stopReverse() {
    if (reverseTimer) clearInterval(reverseTimer);
    reverseTimer = null;
    reverseRate = 0;
  }

  function shuttle(rate: number) {
    const v = video;
    if (!v) return;
    stopReverse();
    if (rate > 0) {
      speed = rate;
      void v.play();
      return;
    }
    v.pause();
    if (rate === 0) return;
    reverseRate = -rate;
    const fromSec = v.currentTime;
    const fromMs = performance.now();
    reverseTimer = setInterval(() => {
      if (v.seeking) return;
      const at = fromSec - ((performance.now() - fromMs) / 1000) * reverseRate;
      v.currentTime = Math.max(0, at);
      if (at <= 0) stopReverse();
    }, REVERSE_TICK_MS);
  }

  function shuttleRate(): number {
    if (reverseRate) return -reverseRate;
    return !video || video.paused ? 0 : video.playbackRate;
  }

  function step(dir: 1 | -1) {
    if (!video) return;
    shuttle(0);
    video.currentTime = stepFrame(video.currentTime, dir, fps, maxSec);
  }

  function timelineSec(e: PointerEvent): number {
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return pointerToSec(e.clientX, rect.left, rect.width, maxSec);
  }

  function dragTo(sec: number) {
    if (drag === 'seek') seek(sec);
    else if (drag) setTrim(drag, sec);
  }

  function handleTimelineDown(e: PointerEvent) {
    if (e.button !== 0) return;
    const handle = (e.target as HTMLElement).dataset.handle;
    drag = handle === 'in' || handle === 'out' ? handle : 'seek';
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragTo(timelineSec(e));
  }

  function handleTrimKey(e: KeyboardEvent, which: 'in' | 'out') {
    const at = which === 'in' ? trimStart : trimEnd;
    const by = e.shiftKey ? 1 : frameDuration(fps);
    let to: number;
    if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') to = at - by;
    else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') to = at + by;
    else if (e.key === 'Home') to = 0;
    else if (e.key === 'End') to = maxSec;
    else return;
    e.preventDefault();
    setTrim(which, to);
  }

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
    if (e.defaultPrevented) return;
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const target = e.target as HTMLElement | null;
    const tag = target?.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target?.isContentEditable) return;
    const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;

    if (key === 'Escape') {
      onBack();
    } else if (key === 'f') {
      e.preventDefault();
      handleToggleFavorite();
    } else if (key === '[' || key === 'PageUp' || key === ']' || key === 'PageDown') {
      e.preventDefault();
      (key === '[' || key === 'PageUp' ? onPrev : onNext)?.();
    } else if (item.kind !== 'screenshot' && video) {
      if (key === ' ') {
        if (tag === 'BUTTON' || tag === 'VIDEO') return;
        e.preventDefault();
        if (reverseRate) stopReverse();
        else if (video.paused) void video.play();
        else video.pause();
      } else if (key === ',' || key === '.') {
        e.preventDefault();
        step(key === '.' ? 1 : -1);
      } else if (key === 'j' || key === 'l') {
        e.preventDefault();
        shuttle(nextShuttle(shuttleRate(), key === 'l' ? 'L' : 'J'));
      } else if (key === 'k') {
        e.preventDefault();
        shuttle(0);
      } else if (key === 'm') {
        e.preventDefault();
        muted = !muted;
      } else if (key === 'r') {
        e.preventDefault();
        loop = !loop;
      } else if (key === 'ArrowLeft') {
        if (tag === 'VIDEO') return;
        e.preventDefault();
        seek(Math.max(0, video.currentTime - 5));
      } else if (key === 'ArrowRight') {
        if (tag === 'VIDEO') return;
        e.preventDefault();
        seek(Math.min(maxSec, video.currentTime + 5));
      } else if (key === 'i') {
        e.preventDefault();
        trimStart = Math.min(video.currentTime, trimEnd);
      } else if (key === 'o') {
        e.preventDefault();
        trimEnd = Math.max(video.currentTime, trimStart);
      }
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<section class="flex h-full min-w-0 flex-1 flex-col bg-canvas" aria-label={item.game.name}>
  <header class="flex shrink-0 items-center justify-between gap-4 border-b border-subtle bg-surface px-4 py-2.5">
    <div class="flex min-w-0 items-center gap-2.5">
      <Button variant="ghost" size="sm" onclick={onBack}>
        <ArrowLeft size={14} aria-hidden="true" />
        {t('player-back')}
      </Button>
      <div class="flex items-center rounded-md border border-subtle bg-canvas p-0.5">
        <Button
          variant="ghost"
          size="icon-sm"
          disabled={!onPrev}
          onclick={() => onPrev?.()}
          aria-label={t('player-prev')}
          title={t('player-prev')}
        >
          <ChevronLeft size={14} aria-hidden="true" />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          disabled={!onNext}
          onclick={() => onNext?.()}
          aria-label={t('player-next')}
          title={t('player-next')}
        >
          <ChevronRight size={14} aria-hidden="true" />
        </Button>
      </div>
      <div class="flex min-w-0 flex-col">
        <h1 class="m-0 truncate text-sm font-semibold text-foreground">{item.title ?? item.game.name}</h1>
        <span class="font-mono text-2xs tabular-nums text-secondary">{formatDate(item.created_at)}</span>
      </div>
    </div>

    <div class="flex shrink-0 items-center gap-1.5">
      <Button
        variant={item.favorite ? 'subtle' : 'default'}
        size="sm"
        onclick={handleToggleFavorite}
        aria-pressed={item.favorite}
        title={item.favorite ? t('library-favorite-remove') : t('library-favorite-add')}
      >
        <Star size={14} class={item.favorite ? 'text-accent' : undefined} fill={item.favorite ? 'currentColor' : 'none'} aria-hidden="true" />
        {t('library-favorite')}
      </Button>
      <Button variant="default" size="sm" onclick={handleOpenFolder}>{t('player-open-folder')}</Button>
      <Button variant="default" size="sm" onclick={handleShareLink} disabled={sharingLink} title={t('share-link')}>
        <Link2 size={14} aria-hidden="true" />
        {t('share-link')}
      </Button>
      <Button
        variant={confirmDelete ? 'danger' : 'default'}
        size="sm"
        disabled={deleting}
        onclick={handleDelete}
        onblur={() => (confirmDelete = false)}
      >
        {confirmDelete ? t('clip-delete-confirm') : t('clip-delete')}
      </Button>
      <Button variant="primary" size="sm" onclick={handleCopy}>
        {copied ? t('copy-done') : t('copy')}
      </Button>
    </div>
  </header>

  <div class="flex min-h-0 flex-1">
    <div class="flex min-h-0 min-w-0 flex-1 flex-col gap-3 p-4">
      <div class="flex min-h-0 flex-1 items-center justify-center overflow-hidden rounded-lg border border-subtle bg-media">
        {#if mediaError}
          <p class="m-0 p-6 text-sm text-secondary" role="alert">{t('media-load-error')}</p>
        {:else if item.kind === 'screenshot'}
          <img
            class="max-h-full max-w-full object-contain"
            src={convertFileSrc(item.path)}
            alt={t('library-screenshot')}
            onerror={() => (mediaError = true)}
          />
        {:else}
          <!-- svelte-ignore a11y_media_has_caption: game clips have no captions -->
          <video
            class="max-h-full max-w-full object-contain"
            bind:this={video}
            bind:playbackRate={speed}
            bind:volume
            bind:muted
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
            onplay={stopReverse}
          ></video>
        {/if}
      </div>

      {#if item.kind !== 'screenshot'}
        <div class="flex shrink-0 flex-col gap-3 rounded-lg border border-subtle bg-surface p-3.5 shadow-surface">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div class="flex items-center gap-2.5">
              <strong class="text-xs font-semibold text-foreground">{t('trim-title')}</strong>
              <Badge mono>
                {t('trim-range', {
                  start: timecode(trimStart),
                  end: timecode(trimEnd),
                  length: timecode(trimEnd - trimStart),
                })}
              </Badge>
            </div>

            <div class="flex flex-wrap items-center gap-2.5">
              {#if reverseRate}
                <Badge variant="accent" mono>{t('player-reverse', { rate: reverseRate })}</Badge>
              {/if}
              <Button
                variant={loop ? 'primary' : 'default'}
                size="sm"
                aria-pressed={loop}
                onclick={() => (loop = !loop)}
                title={t('player-loop')}
              >
                <Repeat size={13} aria-hidden="true" />
                <Kbd>R</Kbd>
                {t('player-loop')}
              </Button>
              <span class="inline-flex items-center gap-1.5 text-xs text-secondary">
                <span>{t('player-speed')}</span>
                <Dropdown mono bind:value={speed} options={speedOptions} ariaLabel={t('player-speed')} />
              </span>

              {#if item.audio_tracks.length > 1}
                <span class="inline-flex items-center gap-1.5 text-xs text-secondary">
                  <span>{t('player-audio')}</span>
                  <Dropdown value={track} options={trackOptions} onchange={chooseTrack} ariaLabel={t('player-audio')} />
                </span>
              {/if}
            </div>
          </div>

          <!-- Timeline: press or drag to seek, drag the In / Out handles to trim (EDT-12). -->
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            class="relative h-7 cursor-pointer rounded-md border border-subtle bg-canvas select-none touch-none"
            onpointerdown={handleTimelineDown}
            onpointermove={(e) => {
              if (drag) dragTo(timelineSec(e));
            }}
            onpointerup={() => (drag = null)}
            onpointercancel={() => (drag = null)}
          >
            <div
              class="pointer-events-none absolute inset-y-0 border-x border-accent bg-accent-soft"
              style:left={`${startPct}%`}
              style:width={`${Math.max(0, endPct - startPct)}%`}
            ></div>
            {#each item.markers_ms ?? [] as ms, i (i)}
              <div
                class="pointer-events-none absolute inset-y-1 w-0.5 rounded-full bg-live"
                style:left={`${Math.min(100, (ms / 1000 / maxSec) * 100)}%`}
              ></div>
            {/each}
            <div
              class="pointer-events-none absolute inset-y-0 w-0.5 bg-foreground"
              style:left={`${playheadPct}%`}
            ></div>
            {@render trimHandle('in', trimStart, startPct, t('trim-handle-start'))}
            {@render trimHandle('out', trimEnd, endPct, t('trim-handle-end'))}
          </div>

          {#snippet trimHandle(which: 'in' | 'out', sec: number, pct: number, label: string)}
            <div
              class="absolute top-0 bottom-0 w-2.5 -translate-x-1/2 cursor-ew-resize rounded-xs bg-accent shadow-surface transition-transform duration-100 hover:scale-y-110"
              data-handle={which}
              style:left={`${pct}%`}
              role="slider"
              tabindex="0"
              aria-label={label}
              aria-valuemin={0}
              aria-valuemax={Math.round(maxSec * 1000) / 1000}
              aria-valuenow={Math.round(sec * 1000) / 1000}
              aria-valuetext={timecode(sec)}
              onkeydown={(e) => handleTrimKey(e, which)}
            ></div>
          {/snippet}

          {#if item.markers_ms?.length}
            <div class="flex flex-wrap items-center gap-1.5 text-xs text-secondary">
              <span>{t('markers-title')}</span>
              {#each item.markers_ms as ms, i (i)}
                <Button
                  variant="ghost"
                  size="xs"
                  onclick={() => {
                    if (video) video.currentTime = ms / 1000;
                  }}
                  aria-label={t('markers-seek', { time: clock(ms) })}
                >
                  <span class="font-mono tabular-nums">{clock(ms)}</span>
                </Button>
              {/each}
            </div>
          {/if}

          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-1.5">
              <Button
                variant="default"
                size="sm"
                onclick={() => {
                  trimStart = Math.min(video?.currentTime ?? 0, trimEnd);
                }}
              >
                <Kbd>I</Kbd>
                {t('trim-start')}
              </Button>
              <Button
                variant="default"
                size="sm"
                onclick={() => {
                  trimEnd = Math.max(video?.currentTime ?? maxSec, trimStart);
                }}
              >
                <Kbd>O</Kbd>
                {t('trim-end')}
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onclick={() => {
                  trimStart = 0;
                  trimEnd = maxSec;
                }}
              >
                {t('trim-reset')}
              </Button>
            </div>

            <Button
              variant="primary"
              size="sm"
              disabled={trimming || !trimValid}
              title={t('trim-hint')}
              onclick={handleSaveTrim}
            >
              {trimming ? t('trim-saving') : t('trim-save')}
            </Button>
          </div>
          <p class="m-0 text-xs text-secondary">{t('trim-hint')}</p>
        </div>
      {/if}

      <p class="m-0 text-center text-2xs text-secondary">{t('player-shortcuts')}</p>
    </div>

    <aside class="flex min-h-0 w-80 shrink-0 flex-col gap-4 overflow-y-auto border-l border-subtle bg-surface p-4" aria-label={t('player-details')}>
      <div class="flex flex-col gap-2">
        <h2 class="label-caps m-0">{t('details-title')}</h2>
        <label class="sr-only" for="clip-title">{t('details-name')}</label>
        <input
          id="clip-title"
          class="h-8 w-full rounded-md border border-subtle bg-elevated px-2.5 text-sm text-foreground placeholder:text-muted transition-colors duration-150 hover:border-strong disabled:opacity-45"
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
          class="w-full resize-y rounded-md border border-subtle bg-elevated px-2.5 py-2 text-sm text-foreground placeholder:text-muted transition-colors duration-150 hover:border-strong disabled:opacity-45"
          rows="3"
          bind:value={notes}
          placeholder={t('details-notes')}
          disabled={savingDetails}
          onblur={saveDetails}
        ></textarea>
      </div>

      <div class="flex flex-col gap-2 border-t border-subtle pt-4">
        <h2 class="label-caps m-0">{t('tags-title')}</h2>
        <form class="flex items-center gap-1.5" onsubmit={handleAddTag}>
          <input
            class="h-8 min-w-0 flex-1 rounded-md border border-subtle bg-elevated px-2.5 text-sm text-foreground placeholder:text-muted transition-colors duration-150 hover:border-strong disabled:opacity-45"
            type="text"
            bind:value={newTag}
            placeholder={t('tags-placeholder')}
            disabled={savingTags}
          />
          <Button variant="primary" size="sm" type="submit" disabled={savingTags || !newTag.trim()}>
            {t('tags-add')}
          </Button>
        </form>

        {#if item.tags && item.tags.length > 0}
          <div class="flex flex-wrap gap-1">
            {#each item.tags as tag (tag)}
              <span class="inline-flex items-center gap-0.5 rounded-full border border-subtle bg-elevated py-0.5 pr-1 pl-2 text-xs text-secondary">
                #{tag}
                <button
                  type="button"
                  class="grid size-4 cursor-pointer place-items-center rounded-full text-secondary transition-colors duration-100 hover:bg-elevated-hover hover:text-foreground disabled:opacity-45"
                  disabled={savingTags}
                  onclick={() => handleRemoveTag(tag)}
                  aria-label={t('tags-remove', { tag })}
                >
                  <X size={11} />
                </button>
              </span>
            {/each}
          </div>
        {:else}
          <p class="m-0 text-xs text-secondary">{t('tags-empty')}</p>
        {/if}
      </div>

      {#if item.kind !== 'screenshot'}
        <div class="flex flex-col gap-2 border-t border-subtle pt-4">
          <h2 class="label-caps m-0">{t('export-title')}</h2>
          <div class="flex items-center gap-1.5">
            <Dropdown
              bind:value={exportPreset}
              options={exportOptions}
              disabled={exporting}
              ariaLabel={t('export-title')}
            />
            <Button variant="primary" size="sm" disabled={exporting} onclick={handleExport}>
              {exporting ? t('export-saving') : t('export-save')}
            </Button>
          </div>
          <p class="m-0 text-xs text-secondary">{item.video?.hdr ? t('export-hdr-tonemap-hint') : t('export-hint')}</p>
          <Button variant="default" size="sm" disabled={posting} onclick={handlePostToDiscord} title={t('discord-post-hint')}>
            {posting ? t('discord-posting') : t('discord-post')}
          </Button>
        </div>
      {/if}

      <div class="flex flex-col gap-2 border-t border-subtle pt-4">
        <h2 class="label-caps m-0">{t('player-details')}</h2>
        <dl class="m-0 flex flex-col gap-2 rounded-lg border border-subtle bg-canvas p-3 text-xs">
          {#if item.video?.width && item.video?.height}
            <div class="flex items-baseline justify-between gap-3">
              <dt class="text-secondary">{t('player-resolution')}</dt>
              <dd class="m-0 font-mono tabular-nums text-foreground">{item.video.width} × {item.video.height}</dd>
            </div>
          {/if}
          {#if item.video?.fps && item.kind !== 'screenshot'}
            <div class="flex items-baseline justify-between gap-3">
              <dt class="text-secondary">{t('player-fps')}</dt>
              <dd class="m-0 font-mono tabular-nums text-foreground">{item.video.fps} fps</dd>
            </div>
          {/if}
          {#if item.video?.codec}
            <div class="flex items-baseline justify-between gap-3">
              <dt class="text-secondary">{t('player-codec')}</dt>
              <dd class="m-0 font-mono tabular-nums text-foreground">
                {item.video.codec.toUpperCase()}{item.video.hdr ? ' · HDR' : ''}
              </dd>
            </div>
          {/if}
          {#if item.kind !== 'screenshot'}
            <div class="flex items-baseline justify-between gap-3">
              <dt class="text-secondary">{t('player-duration')}</dt>
              <dd class="m-0 font-mono tabular-nums text-foreground">{clock(item.duration_ms)}</dd>
            </div>
          {/if}
          <div class="flex items-baseline justify-between gap-3">
            <dt class="text-secondary">{t('player-date')}</dt>
            <dd class="m-0 font-mono tabular-nums text-foreground">{formatDate(item.created_at)}</dd>
          </div>
          <div class="flex flex-col gap-1 border-t border-subtle pt-2">
            <dt class="text-secondary">{t('player-path')}</dt>
            <dd class="m-0 break-all font-mono text-2xs text-secondary">{item.path}</dd>
          </div>
        </dl>
      </div>
    </aside>
  </div>
</section>
