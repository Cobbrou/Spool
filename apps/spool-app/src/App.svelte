<script lang="ts">
  // The library (LIB-01, LIB-03), its player (LIB-04) and trims (EDT-01).
  // The webview plays the clip itself: hardware decoding, scrubbing on its
  // timeline.
  import { convertFileSrc, invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { clock } from './format';
  import { lang, t, trackName } from './i18n';

  type Item = {
    path: string;
    thumbnail: string | null;
    id: string;
    kind?: 'clip' | 'screenshot';
    created_at: string;
    game: { name: string };
    duration_ms: number;
    audio_tracks: { label: string }[];
    favorite: boolean;
  };
  // Chromium's AudioTrackList, behind --enable-blink-features=AudioVideoTracks.
  type Tracks = { length: number; [i: number]: { enabled: boolean } };

  const SPEEDS = [0.25, 0.5, 1, 1.5, 2];

  let items = $state<Item[]>([]);
  let error = $state<string | null>(null);
  let open = $state<Item | null>(null);
  let video = $state<HTMLVideoElement>();
  let speed = $state(1);
  let track = $state(0);
  let hovered = $state<string | null>(null);
  // The trim's marks, in seconds of the open clip.
  let start = $state(0);
  let end = $state(0);
  let trimming = $state(false);
  let copied = $state(false);
  // What went wrong with the last trim or copy, as the page says it.
  let failure = $state<string | null>(null);

  async function load() {
    try {
      items = await invoke<Item[]>('clips');
      error = null;
    } catch (e) {
      error = String(e);
    }
  }

  // New clips show when the window comes back to the front.
  onMount(() => {
    load();
    addEventListener('focus', load);
    return () => removeEventListener('focus', load);
  });

  function show(item: Item) {
    open = item;
    speed = 1;
    track = 0;
    start = 0;
    end = item.duration_ms / 1000;
    copied = false;
    failure = null;
  }

  // Saves the marked part as a new clip, then plays it.
  async function saveTrim(clip: Item) {
    trimming = true;
    try {
      const trim = await invoke<Item>('trim', {
        path: clip.path,
        startMs: Math.round(start * 1000),
        endMs: Math.round(end * 1000),
      });
      await load();
      show(trim);
    } catch (e) {
      failure = t('trim-error', { error: String(e) });
    } finally {
      trimming = false;
    }
  }

  // Puts the file on the clipboard (SHR-01), to paste into Discord.
  async function copy(item: Item) {
    try {
      await invoke('copy', { path: item.path });
      copied = true;
      failure = null;
    } catch (e) {
      failure = t('copy-error', { error: String(e) });
    }
  }

  // The webview plays one audio track at a time: the first, until another
  // is chosen.
  function chooseTrack(i: number) {
    track = i;
    const tracks = (video as unknown as { audioTracks?: Tracks } | undefined)?.audioTracks;
    for (let j = 0; tracks && j < tracks.length; j++) tracks[j].enabled = j === i;
  }

  const date = (at: string) => new Date(at).toLocaleString(lang, { dateStyle: 'medium', timeStyle: 'short' });
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && (open = null)} />

{#if open}
  <main class="player">
    <header>
      <button onclick={() => (open = null)}>← {t('player-back')}</button>
      <span class="title">{open.game.name} · {date(open.created_at)}</span>
      <button onclick={() => open && copy(open)}>{copied ? t('copy-done') : t('copy')}</button>
      {#if open.kind !== 'screenshot'}
        {@const clip = open}
        <button onclick={() => (start = video?.currentTime ?? 0)}>{t('trim-start')}</button>
        <button onclick={() => (end = video?.currentTime ?? end)}>{t('trim-end')}</button>
        <button disabled={trimming || end <= start} title={t('trim-hint')} onclick={() => saveTrim(clip)}>
          {trimming ? t('trim-saving') : t('trim-save')} ({clock(start * 1000)} – {clock(end * 1000)})
        </button>
        <label>
          {t('player-speed')}
          <select bind:value={speed}>
            {#each SPEEDS as s (s)}<option value={s}>{s}×</option>{/each}
          </select>
        </label>
        {#if open.audio_tracks.length > 1}
          <label>
            {t('player-audio')}
            <select value={track} onchange={(e) => chooseTrack(Number(e.currentTarget.value))}>
              {#each open.audio_tracks as audio, i (i)}<option value={i}>{trackName(audio.label)}</option>{/each}
            </select>
          </label>
        {/if}
      {/if}
    </header>
    {#if failure}<p class="note" role="alert">{failure}</p>{/if}
    {#if open.kind === 'screenshot'}
      <img src={convertFileSrc(open.path)} alt={t('library-screenshot')} />
    {:else}
      <!-- svelte-ignore a11y_media_has_caption: game clips have no captions -->
      <video
        bind:this={video}
        bind:playbackRate={speed}
        src={convertFileSrc(open.path)}
        controls
        autoplay
        controlslist="nodownload noplaybackrate noremoteplayback"
        disablepictureinpicture
      ></video>
    {/if}
  </main>
{:else if error}
  <p class="note">{t('library-error', { error })}</p>
{:else if items.length === 0}
  <p class="note">{t('library-empty')}</p>
{:else}
  <main class="grid">
    {#each items as item (item.id)}
      <button
        class="item"
        onclick={() => show(item)}
        onmouseenter={() => (hovered = item.id)}
        onmouseleave={() => (hovered = null)}
      >
        {#if hovered === item.id && item.kind !== 'screenshot'}
          <!-- The preview on hover (LIB-03): the clip itself, muted. -->
          <video src={convertFileSrc(item.path)} poster={item.thumbnail ? convertFileSrc(item.thumbnail) : undefined} muted autoplay loop></video>
        {:else if item.kind === 'screenshot'}
          <img src={convertFileSrc(item.path)} alt="" loading="lazy" />
        {:else if item.thumbnail}
          <img src={convertFileSrc(item.thumbnail)} alt="" loading="lazy" />
        {:else}
          <span class="blank"></span>
        {/if}
        <span class="meta">
          <span>{item.game.name}{#if item.favorite}<span class="star" title={t('library-favorite')}>★</span>{/if}</span>
          <span>
            {date(item.created_at)} ·
            {item.kind === 'screenshot' ? t('library-screenshot') : clock(item.duration_ms)}
          </span>
        </span>
      </button>
    {/each}
  </main>
{/if}

<style>
  :global(body) {
    margin: 0;
    background: #111;
    color: #eee;
    font: 14px system-ui, sans-serif;
  }
  button,
  select {
    font: inherit;
  }
  .note {
    padding: 2rem;
    color: #aaa;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: 12px;
    padding: 12px;
  }
  .item {
    display: flex;
    flex-direction: column;
    padding: 0;
    border: 0;
    border-radius: 6px;
    overflow: hidden;
    background: #1c1c1c;
    color: inherit;
    text-align: left;
    cursor: pointer;
    /* Thousands of clips: the webview lays out only those on screen. */
    content-visibility: auto;
    contain-intrinsic-size: auto 200px;
  }
  .item:hover,
  .item:focus-visible {
    outline: 2px solid #4a8cff;
  }
  .item img,
  .item video,
  .blank {
    width: 100%;
    aspect-ratio: 16 / 9;
    object-fit: cover;
    background: #000;
  }
  .meta {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 8px;
    color: #aaa;
  }
  .meta > :first-child {
    color: #eee;
  }
  .star {
    margin-left: 0.4em;
    color: #f5c542;
  }
  .player {
    display: flex;
    flex-direction: column;
    height: 100vh;
  }
  .player header {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 8px 12px;
  }
  .player .title {
    flex: 1;
  }
  .player video,
  .player img {
    flex: 1;
    min-height: 0;
    width: 100%;
    object-fit: contain;
    background: #000;
  }
</style>
